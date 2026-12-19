//! Small offline HTTP fixture and reporters shared by the integration tests.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use vielpork::base::enums::{DownloadResult, OperationType};
use vielpork::base::structs::DownloadProgress;
use vielpork::base::traits::{ProgressReporter, ResultReporter};

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub include_content_length: bool,
    pub stream_chunk_size: Option<usize>,
    pub stream_chunk_delay: Option<Duration>,
}

impl HttpResponse {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
            include_content_length: true,
            stream_chunk_size: None,
            stream_chunk_delay: None,
        }
    }

    pub fn status(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            include_content_length: true,
            stream_chunk_size: None,
            stream_chunk_delay: None,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// Simulate a streamed response that has no `Content-Length` header.
    pub fn without_content_length(mut self) -> Self {
        self.include_content_length = false;
        self
    }

    /// Send the body in `chunk_size` pieces with a delay after each piece.
    pub fn with_stream_delay(mut self, chunk_size: usize, delay: Duration) -> Self {
        self.stream_chunk_size = Some(chunk_size.max(1));
        self.stream_chunk_delay = Some(delay);
        self
    }
}

pub struct TestServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let addr = listener.local_addr().expect("listener address");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        // Handle each connection on its own thread so a slow body
                        // cannot block the metadata/body probes of the same or
                        // another download.
                        let connection_handler = Arc::clone(&handler);
                        thread::spawn(move || {
                            let mut stream = stream;
                            // On Windows accepted sockets can inherit the listener's
                            // non-blocking mode; force blocking reads for this connection.
                            let _ = stream.set_nonblocking(false);
                            if let Some(request) = read_request(&mut stream) {
                                let response = connection_handler(&request);
                                let _ = write_response(&mut stream, &response);
                            }
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    // On Windows a client that reset an idle connection makes
                    // `accept` return ConnectionReset/ConnectionAborted. Keep
                    // serving other connections instead of exiting the thread.
                    Err(_) => thread::sleep(Duration::from_millis(1)),
                }
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..read]);
        if data.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if data.len() > 64 * 1024 {
            return None;
        }
    }

    let head = String::from_utf8_lossy(&data);
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_string();
    let target = request_line.next()?;
    let path = target.split('?').next().unwrap_or(target).to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    Some(HttpRequest {
        method,
        path,
        headers,
    })
}

fn write_response(stream: &mut TcpStream, response: &HttpResponse) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        206 => "Partial Content",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\n",
        response.status, reason
    );
    let has_content_length = response
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    if response.include_content_length && !has_content_length {
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    match (response.stream_chunk_size, response.stream_chunk_delay) {
        (Some(chunk_size), Some(delay)) => {
            for piece in response.body.chunks(chunk_size.max(1)) {
                stream.write_all(piece)?;
                stream.flush()?;
                thread::sleep(delay);
            }
        }
        _ => {
            stream.write_all(&response.body)?;
            stream.flush()?;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
}

/// A unique directory under the system temp directory that is removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "vielpork-test-{}-{}-{}",
            std::process::id(),
            nanos,
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("create temp test directory");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone)]
pub enum RecordedEvent {
    Start {
        task_id: u32,
        total: u64,
    },
    Update {
        task_id: u32,
        bytes: u64,
    },
    Finish {
        task_id: u32,
        result: DownloadResult,
    },
    Operation {
        code: u32,
        message: String,
    },
}

#[derive(Clone, Default)]
pub struct TestReporter {
    events: Arc<Mutex<Vec<RecordedEvent>>>,
}

impl TestReporter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn events(&self) -> Vec<RecordedEvent> {
        self.events.lock().expect("reporter lock").clone()
    }
}

#[async_trait]
impl ProgressReporter for TestReporter {
    async fn start_task(&self, task_id: u32, total: u64) -> vielpork::error::Result<()> {
        self.events
            .lock()
            .expect("reporter lock")
            .push(RecordedEvent::Start { task_id, total });
        Ok(())
    }

    async fn update_progress(
        &self,
        task_id: u32,
        progress: &DownloadProgress,
    ) -> vielpork::error::Result<()> {
        self.events
            .lock()
            .expect("reporter lock")
            .push(RecordedEvent::Update {
                task_id,
                bytes: progress.bytes_downloaded,
            });
        Ok(())
    }

    async fn finish_task(
        &self,
        task_id: u32,
        result: DownloadResult,
    ) -> vielpork::error::Result<()> {
        self.events
            .lock()
            .expect("reporter lock")
            .push(RecordedEvent::Finish { task_id, result });
        Ok(())
    }
}

#[async_trait]
impl ResultReporter for TestReporter {
    async fn operation_result(
        &self,
        _operation: OperationType,
        _task_id: u32,
        code: u32,
        message: String,
    ) -> vielpork::error::Result<()> {
        self.events
            .lock()
            .expect("reporter lock")
            .push(RecordedEvent::Operation { code, message });
        Ok(())
    }
}
