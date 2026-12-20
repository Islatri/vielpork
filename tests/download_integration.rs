mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    HttpResponse, RecordedEvent, TempDir, TestReporter, TestServer, parse_byte_range,
    ranged_response,
};
use vielpork::base::algorithms::generate_task_id;
use vielpork::base::enums::{DownloadResource, DownloadResult, DownloaderState, TaskState};
use vielpork::base::structs::DownloadOptions;
use vielpork::downloader::{Downloader, download_urls};
use vielpork::resolvers::url::UrlResolver;
use vielpork::task::{PersistentState, TaskStateRecord};

fn downloader(options: DownloadOptions, reporter: &TestReporter) -> Downloader {
    Downloader::new(
        options,
        Box::new(UrlResolver::new()),
        Box::new(reporter.clone()),
    )
    .expect("build downloader")
}

fn success(events: &[RecordedEvent]) -> Option<(std::path::PathBuf, u64)> {
    events.iter().find_map(|event| match event {
        RecordedEvent::Finish {
            result: DownloadResult::Success { path, size, .. },
            ..
        } => Some((path.clone(), *size)),
        _ => None,
    })
}

fn options_in(dir: &TempDir) -> DownloadOptions {
    DownloadOptions::default().with_save_path(dir.path().to_string_lossy().to_string())
}

#[tokio::test]
async fn downloads_file_and_reports_success_without_leaving_state() {
    let server = TestServer::start(|request| {
        assert_eq!(request.method, "GET");
        HttpResponse::ok("hello world")
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);

    let url = server.url("/file.txt");
    let expected_task_id = generate_task_id(&url);
    let result = downloader
        .download_multi(vec![DownloadResource::Url(url)])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("file.txt")).unwrap(),
        "hello world"
    );
    assert!(!dir.join("downloading.json").exists());

    let events = reporter.events();
    assert!(events.iter().any(|event| matches!(
        event,
        RecordedEvent::Start { task_id, total }
            if *task_id == expected_task_id && *total == 11
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        RecordedEvent::Update { task_id, bytes }
            if *task_id == expected_task_id && *bytes == 11
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        RecordedEvent::Finish { task_id, .. } if *task_id == expected_task_id
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        RecordedEvent::Operation { code: 200, message } if message.contains("All Tasks Completed")
    )));
    let (path, size) = success(&events).expect("success finish event");
    assert_eq!(size, 11);
    assert_eq!(path, dir.join("file.txt"));
}

#[tokio::test]
async fn streamed_response_without_content_length_is_not_reported_as_empty_success() {
    let server =
        TestServer::start(|_request| HttpResponse::ok("streamed body").without_content_length());
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/stream.txt"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("stream.txt")).unwrap(),
        "streamed body"
    );
    let (_, size) = success(&reporter.events()).expect("success finish event");
    assert_eq!(size, 13);
}

#[tokio::test]
async fn hostile_content_disposition_is_sanitized_into_save_directory() {
    let server = TestServer::start(|request| match request.path.as_str() {
        "/download" => HttpResponse::ok("safe").header(
            "Content-Disposition",
            r#"attachment; filename="../../pwned.txt""#,
        ),
        _ => HttpResponse::status(404, "not found"),
    });
    let dir = TempDir::new();
    let save_dir = dir.join("save");
    let reporter = TestReporter::new();
    let options = DownloadOptions::default().with_save_path(save_dir.to_string_lossy().to_string());
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/download"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(save_dir.join("pwned.txt")).unwrap(),
        "safe"
    );
    assert!(!dir.join("pwned.txt").exists());
    let (path, _) = success(&reporter.events()).expect("success finish event");
    assert!(path.starts_with(&save_dir));
}

#[tokio::test]
async fn url_filename_is_percent_decoded_before_sanitizing() {
    let server = TestServer::start(|_request| HttpResponse::ok("data"));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(
            server.url("/files/hello%20world.txt"),
        )])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("hello world.txt")).unwrap(),
        "data"
    );
}

#[tokio::test]
async fn resume_uses_range_and_appends_remaining_bytes() {
    let seen_ranges: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let server_ranges = Arc::clone(&seen_ranges);
    let server = TestServer::start(move |request| {
        let range = request.header("range").map(str::to_string);
        server_ranges
            .lock()
            .expect("range log lock")
            .push(range.clone());
        if range.as_deref() == Some("bytes=5-") {
            HttpResponse::status(206, " world").header("Content-Range", "bytes 5-10/11")
        } else {
            HttpResponse::ok("hello world")
        }
    });
    let dir = TempDir::new();
    std::fs::write(dir.join("file.bin"), "hello").unwrap();
    let reporter = TestReporter::new();
    let options = options_in(&dir).with_resume_download(true);
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/file.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("file.bin")).unwrap(),
        "hello world"
    );
    assert!(
        seen_ranges
            .lock()
            .expect("range log lock")
            .iter()
            .any(|range| range.as_deref() == Some("bytes=5-"))
    );
    let (_, size) = success(&reporter.events()).expect("success finish event");
    assert_eq!(size, 11);
}

#[tokio::test]
async fn resume_restarts_when_server_ignores_range() {
    let server = TestServer::start(|_request| HttpResponse::ok("hello world"));
    let dir = TempDir::new();
    std::fs::write(dir.join("file.bin"), "hello").unwrap();
    let reporter = TestReporter::new();
    let options = options_in(&dir).with_resume_download(true);
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/file.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("file.bin")).unwrap(),
        "hello world"
    );
}

#[tokio::test]
async fn resume_disabled_overwrites_existing_file() {
    let server = TestServer::start(|request| {
        assert!(
            request.header("range").is_none(),
            "resume_download=false must not send a Range header"
        );
        HttpResponse::ok("hello world")
    });
    let dir = TempDir::new();
    std::fs::write(dir.join("file.bin"), "XXXXXXXXXXXXXXXXXXXX").unwrap();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/file.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("file.bin")).unwrap(),
        "hello world"
    );
}

#[tokio::test]
async fn retries_transient_server_errors() {
    let request_count = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&request_count);
    let server = TestServer::start(move |_request| {
        let request_number = server_count.fetch_add(1, Ordering::SeqCst) + 1;
        if request_number <= 2 {
            HttpResponse::status(500, "temporary failure")
        } else {
            HttpResponse::ok("recovered")
        }
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.max_retries = 2;
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/flaky.txt"))])
        .await;
    assert!(
        result.is_ok(),
        "download failed: {:?}, requests: {}, events: {:?}",
        result.err(),
        request_count.load(Ordering::SeqCst),
        reporter.events()
    );
    // Two failed probe requests, then one successful probe reused as the body.
    assert_eq!(request_count.load(Ordering::SeqCst), 3);
    assert_eq!(
        std::fs::read_to_string(dir.join("flaky.txt")).unwrap(),
        "recovered"
    );
    assert!(success(&reporter.events()).is_some());
}

#[tokio::test]
async fn download_urls_convenience_does_not_hang_while_state_is_idle() {
    let server = TestServer::start(|_request| HttpResponse::ok("idle state works"));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let options = options_in(&dir);

    let result = tokio::time::timeout(
        Duration::from_secs(5),
        download_urls(
            vec![DownloadResource::Url(server.url("/idle.txt"))],
            options,
            Box::new(UrlResolver::new()),
            Box::new(reporter),
        ),
    )
    .await;
    let result = result.expect("download_urls hung");
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(
        std::fs::read_to_string(dir.join("idle.txt")).unwrap(),
        "idle state works"
    );
}

#[tokio::test]
async fn empty_download_without_existing_state_file_succeeds() {
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);
    assert!(downloader.download_multi(Vec::new()).await.is_ok());
    assert!(!dir.join("downloading.json").exists());
}

#[tokio::test]
async fn zero_concurrency_is_rejected() {
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.concurrency = 0;
    let downloader = downloader(options, &reporter);
    let error = downloader.download_multi(Vec::new()).await.unwrap_err();
    assert!(error.to_string().contains("concurrency"));
}

#[tokio::test]
async fn optimize_resources_skips_only_completed_and_canceled_urls() {
    let reporter = TestReporter::new();
    let downloader = downloader(DownloadOptions::default(), &reporter);
    let record = |id: u32, url: &str, state: TaskState| TaskStateRecord {
        id,
        url: url.to_string(),
        downloaded_bytes: 1,
        total_bytes: 1,
        file_path: std::path::PathBuf::from("file.bin"),
        state,
    };
    let state = PersistentState::new(vec![
        record(1, "https://example.com/done", TaskState::Completed),
        record(2, "https://example.com/canceled", TaskState::Canceled),
        record(3, "https://example.com/pending", TaskState::Pending),
    ]);
    let resources = vec![
        DownloadResource::Url("https://example.com/done".into()),
        DownloadResource::Url("https://example.com/canceled".into()),
        DownloadResource::Url("https://example.com/pending".into()),
        DownloadResource::Url("https://example.com/new".into()),
    ];

    let optimized = downloader.optimize_resources(resources, state).await;
    let urls: Vec<String> = optimized
        .into_iter()
        .map(|resource| match resource {
            DownloadResource::Resolved(resolved) => resolved.url,
            other => panic!("expected resolved resource, got {other:?}"),
        })
        .collect();
    assert_eq!(
        urls,
        vec![
            "https://example.com/pending".to_string(),
            "https://example.com/new".to_string()
        ]
    );
}

fn pattern_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

#[tokio::test]
async fn rate_limit_throttles_download_but_keeps_content() {
    let body = pattern_bytes(64 * 1024);
    let server_body = body.clone();
    let server = TestServer::start(move |_request| HttpResponse::ok(server_body.clone()));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let options = options_in(&dir).with_rate_limit(128 * 1024);
    let downloader = downloader(options, &reporter);

    let started = std::time::Instant::now();
    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/limited.bin"))])
        .await;
    let elapsed = started.elapsed();
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("limited.bin")).unwrap(), body);
    assert!(
        elapsed >= Duration::from_millis(300),
        "global rate limit was not applied (finished in {elapsed:?})"
    );
}

#[tokio::test]
async fn per_connection_rate_limit_throttles_download_but_keeps_content() {
    let body = pattern_bytes(64 * 1024);
    let server_body = body.clone();
    let server = TestServer::start(move |_request| HttpResponse::ok(server_body.clone()));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let options = options_in(&dir).with_per_connection_rate_limit(128 * 1024);
    let downloader = downloader(options, &reporter);

    let started = std::time::Instant::now();
    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/limited-conn.bin"))])
        .await;
    let elapsed = started.elapsed();
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("limited-conn.bin")).unwrap(), body);
    assert!(
        elapsed >= Duration::from_millis(300),
        "per-connection rate limit was not applied (finished in {elapsed:?})"
    );
}

#[tokio::test]
async fn tiny_buffer_size_still_writes_the_complete_file() {
    let body = pattern_bytes(20 * 1024);
    let server_body = body.clone();
    let server = TestServer::start(move |_request| HttpResponse::ok(server_body.clone()));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.buffer_size = 1;
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/buffered.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("buffered.bin")).unwrap(), body);
}

#[tokio::test]
async fn large_progress_interval_throttles_updates_and_still_emits_final_progress() {
    let body = pattern_bytes(64 * 1024);
    let server_body = body.clone();
    let server = TestServer::start(move |_request| HttpResponse::ok(server_body.clone()));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.progress_interval = 60_000;
    let downloader = downloader(options, &reporter);
    let url = server.url("/progress.bin");
    let expected_task_id = generate_task_id(&url);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(url)])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());

    let updates: Vec<(u32, u64)> = reporter
        .events()
        .into_iter()
        .filter_map(|event| match event {
            RecordedEvent::Update { task_id, bytes } => Some((task_id, bytes)),
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 1, "expected only the final throttled update");
    assert_eq!(updates[0], (expected_task_id, body.len() as u64));
}

#[tokio::test]
async fn chunked_download_uses_multiple_range_requests_and_matches_body() {
    let body = pattern_bytes(300 * 1024);
    let server_body = body.clone();
    let seen_ranges = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&seen_ranges);
    let server = TestServer::start(move |request| match request.header("range") {
        Some(range) => {
            seen.lock().unwrap().push(range.to_string());
            ranged_response(&server_body, range)
        }
        None => HttpResponse::ok(server_body.clone()),
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.chunk_size = Some(64 * 1024);
    options.concurrency = 3;
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/big.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("big.bin")).unwrap(), body);
    assert!(!dir.join("big.bin.part").exists());
    assert!(success(&reporter.events()).is_some());

    let mut chunks: Vec<String> = seen_ranges
        .lock()
        .unwrap()
        .iter()
        .filter(|range| range.as_str() != "bytes=0-0")
        .cloned()
        .collect();
    chunks.sort();
    assert_eq!(
        chunks,
        vec![
            "bytes=0-65535".to_string(),
            "bytes=131072-196607".to_string(),
            "bytes=196608-262143".to_string(),
            "bytes=262144-307199".to_string(),
            "bytes=65536-131071".to_string(),
        ]
    );
}

#[tokio::test]
async fn chunked_download_falls_back_to_single_stream_when_range_is_ignored() {
    let body = pattern_bytes(128 * 1024);
    let server_body = body.clone();
    let seen_ranges = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&seen_ranges);
    let server = TestServer::start(move |request| {
        if let Some(range) = request.header("range") {
            seen.lock().unwrap().push(range.to_string());
        }
        HttpResponse::ok(server_body.clone())
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.chunk_size = Some(16 * 1024);
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/norange.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("norange.bin")).unwrap(), body);
    assert_eq!(
        seen_ranges.lock().unwrap().as_slice(),
        ["bytes=0-0".to_string()]
    );
}

#[tokio::test]
async fn disabling_range_skips_all_range_requests_and_ignores_resume() {
    let body = b"hello world".to_vec();
    let server_body = body.clone();
    let seen_ranges = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&seen_ranges);
    let server = TestServer::start(move |request| {
        if let Some(range) = request.header("range") {
            seen.lock().unwrap().push(range.to_string());
        }
        HttpResponse::ok(server_body.clone())
    });
    let dir = TempDir::new();
    std::fs::write(dir.join("file.bin"), "hello").unwrap();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.enable_range = false;
    options.resume_download = true;
    options.chunk_size = Some(3);
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/file.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("file.bin")).unwrap(), body);
    assert!(seen_ranges.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failed_chunked_download_removes_partial_part_file() {
    let body = pattern_bytes(128 * 1024);
    let server_body = body.clone();
    let server = TestServer::start(move |request| match request.header("range") {
        None => HttpResponse::ok(server_body.clone()),
        Some("bytes=0-0") => ranged_response(&server_body, "bytes=0-0"),
        Some(range) => match parse_byte_range(range, server_body.len()) {
            Some((start, _)) if start < 32 * 1024 => ranged_response(&server_body, range),
            _ => HttpResponse::status(500, "chunk failed"),
        },
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.chunk_size = Some(32 * 1024);
    options.max_retries = 0;
    options.concurrency = 1;
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/broken.bin"))])
        .await;
    assert!(result.is_err(), "download unexpectedly succeeded");
    assert!(!dir.join("broken.bin").exists());
    assert!(!dir.join("broken.bin.part").exists());
    assert!(success(&reporter.events()).is_none());
}

async fn wait_for_task_progress(downloader: &Downloader, timeout: Duration) -> u32 {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(task) = downloader.get_tasks().await.into_iter().next() {
            if task.progress.lock().await.bytes_downloaded > 0 {
                return task.id;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("download did not start writing within {timeout:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn slow_body_server(body: Vec<u8>) -> TestServer {
    TestServer::start(move |_request| {
        HttpResponse::ok(body.clone()).with_stream_delay(8 * 1024, Duration::from_millis(25))
    })
}

#[tokio::test]
async fn stop_is_responsive_during_slow_stream_and_keeps_resumable_checkpoint() {
    let body = pattern_bytes(128 * 1024);
    let server = slow_body_server(body.clone());
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);
    let url = server.url("/slow-stop.bin");
    let dl = downloader.clone();
    let url_for_task = url.clone();
    let handle = tokio::spawn(async move {
        dl.download_multi(vec![DownloadResource::Url(url_for_task)])
            .await
    });

    let _task_id = wait_for_task_progress(&downloader, Duration::from_secs(5)).await;
    let stop_started = std::time::Instant::now();
    downloader.stop().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("download did not react to stop within 2s")
        .expect("download join failed");
    assert!(result.is_err(), "stopped download must not return success");
    assert!(stop_started.elapsed() < Duration::from_secs(2));
    assert_eq!(*downloader.state.read().await, DownloaderState::Stopped);

    let saved = std::fs::read_to_string(dir.join("downloading.json"))
        .expect("stopped download should keep its checkpoint");
    let saved = PersistentState::from_json(&saved).unwrap();
    let record = saved
        .tasks
        .iter()
        .find(|record| record.url == url)
        .expect("stopped task should be present in checkpoint");
    assert_eq!(
        record.state,
        TaskState::Paused,
        "stopped task must stay resumable rather than becoming skipped Canceled"
    );
    assert!(!reporter.events().iter().any(|event| matches!(
        event,
        RecordedEvent::Operation { code: 200, message } if message.contains("All Tasks Completed")
    )));
}

#[tokio::test]
async fn cancel_task_is_responsive_during_slow_stream_and_keeps_checkpoint() {
    let body = pattern_bytes(128 * 1024);
    let server = slow_body_server(body.clone());
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);
    let url = server.url("/slow-cancel.bin");
    let dl = downloader.clone();
    let url_for_task = url.clone();
    let handle = tokio::spawn(async move {
        dl.download_multi(vec![DownloadResource::Url(url_for_task)])
            .await
    });

    let task_id = wait_for_task_progress(&downloader, Duration::from_secs(5)).await;
    let cancel_started = std::time::Instant::now();
    downloader.cancel_task(task_id).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("download did not react to cancel_task within 2s")
        .expect("download join failed");
    assert!(result.is_err(), "canceled download must not return success");
    assert!(cancel_started.elapsed() < Duration::from_secs(2));

    let tasks = downloader.get_tasks().await;
    let task = tasks.iter().find(|task| task.id == task_id).unwrap();
    assert_eq!(*task.state.read().await, TaskState::Canceled);
    let saved = std::fs::read_to_string(dir.join("downloading.json"))
        .expect("canceled task should keep its checkpoint");
    let saved = PersistentState::from_json(&saved).unwrap();
    assert_eq!(
        saved
            .tasks
            .iter()
            .find(|record| record.url == url)
            .unwrap()
            .state,
        TaskState::Canceled
    );
    assert!(!reporter.events().iter().any(|event| matches!(
        event,
        RecordedEvent::Operation { code: 200, message } if message.contains("All Tasks Completed")
    )));
}

#[tokio::test]
async fn pause_task_and_resume_task_complete_a_slow_download() {
    let body = pattern_bytes(128 * 1024);
    let server = slow_body_server(body.clone());
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);
    let url = server.url("/slow-pause.bin");
    let dl = downloader.clone();
    let handle =
        tokio::spawn(async move { dl.download_multi(vec![DownloadResource::Url(url)]).await });

    let task_id = wait_for_task_progress(&downloader, Duration::from_secs(5)).await;
    downloader.pause_task(task_id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    {
        let tasks = downloader.get_tasks().await;
        let task = tasks.iter().find(|task| task.id == task_id).unwrap();
        assert_eq!(*task.state.read().await, TaskState::Paused);
    }
    downloader.resume_task(task_id).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("resumed download did not finish within 5s")
        .expect("download join failed");
    assert!(
        result.is_ok(),
        "resumed download failed: {:?}",
        result.err()
    );
    assert_eq!(std::fs::read(dir.join("slow-pause.bin")).unwrap(), body);
    assert!(!dir.join("downloading.json").exists());
}

#[tokio::test]
async fn fresh_single_stream_download_reuses_metadata_response() {
    let request_count = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&request_count);
    let server = TestServer::start(move |_request| {
        server_count.fetch_add(1, Ordering::SeqCst);
        HttpResponse::ok("reused body")
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/reuse.txt"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(request_count.load(Ordering::SeqCst), 1);
    assert_eq!(
        std::fs::read_to_string(dir.join("reuse.txt")).unwrap(),
        "reused body"
    );
    assert!(success(&reporter.events()).is_some());
}

#[tokio::test]
async fn non_retryable_http_status_fails_without_retrying() {
    let request_count = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&request_count);
    let server = TestServer::start(move |_request| {
        server_count.fetch_add(1, Ordering::SeqCst);
        HttpResponse::status(404, "not found")
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.max_retries = 3;
    options.retry_base_delay_ms = 1_000;
    options.retry_max_delay_ms = 1_000;
    let downloader = downloader(options, &reporter);

    let started = std::time::Instant::now();
    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/missing.txt"))])
        .await;
    assert!(result.is_err(), "404 must fail the download");
    assert_eq!(request_count.load(Ordering::SeqCst), 1);
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "non-retryable failure waited for retry backoff: {:?}",
        started.elapsed()
    );
    let retryable = reporter.events().into_iter().find_map(|event| match event {
        RecordedEvent::Finish {
            result: DownloadResult::Failed { retryable, .. },
            ..
        } => Some(retryable),
        _ => None,
    });
    assert_eq!(retryable, Some(false));
}

#[tokio::test]
async fn retry_backoff_is_exponential_and_capped() {
    let request_count = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&request_count);
    let server = TestServer::start(move |_request| {
        let request_number = server_count.fetch_add(1, Ordering::SeqCst) + 1;
        if request_number <= 2 {
            HttpResponse::status(503, "temporary outage")
        } else {
            HttpResponse::ok("recovered after backoff")
        }
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.max_retries = 2;
    options.retry_base_delay_ms = 60;
    options.retry_max_delay_ms = 80;
    let downloader = downloader(options, &reporter);

    let started = std::time::Instant::now();
    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/backoff.txt"))])
        .await;
    let elapsed = started.elapsed();
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(request_count.load(Ordering::SeqCst), 3);
    // First retry waits 60ms, second is capped at 80ms (instead of 120ms).
    assert!(
        elapsed >= Duration::from_millis(120),
        "backoff did not wait as scheduled: {elapsed:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("backoff.txt")).unwrap(),
        "recovered after backoff"
    );
}

#[tokio::test]
async fn update_options_rebuilds_client_and_applies_new_user_agent() {
    let user_agents = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&user_agents);
    let server = TestServer::start(move |request| {
        if let Some(agent) = request.header("user-agent") {
            seen.lock().unwrap().push(agent.to_string());
        }
        HttpResponse::ok("ok")
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.user_agent = Some("old-agent".to_string());
    let downloader = downloader(options, &reporter);

    let first = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/first.txt"))])
        .await;
    assert!(first.is_ok(), "first download failed: {:?}", first.err());
    let mut updated = downloader.get_options().await;
    updated.user_agent = Some("new-agent".to_string());
    let returned = downloader.update_options(updated).await.unwrap();
    assert_eq!(
        returned.get_options().await.user_agent.as_deref(),
        Some("new-agent")
    );
    let second = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/second.txt"))])
        .await;
    assert!(second.is_ok(), "second download failed: {:?}", second.err());

    let agents = user_agents.lock().unwrap().clone();
    assert_eq!(
        agents,
        vec!["old-agent".to_string(), "new-agent".to_string()]
    );
}

#[tokio::test]
async fn update_options_rejects_invalid_proxy_and_preserves_previous_options() {
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);
    let before = downloader.get_options().await;
    let mut invalid = before.clone();
    invalid.proxy = Some("://bad-proxy".to_string());

    let error = downloader.update_options(invalid).await.err();
    assert!(error.is_some(), "invalid proxy must be rejected");
    let after = downloader.get_options().await;
    assert_eq!(after.proxy, before.proxy);
    assert_eq!(after.user_agent, before.user_agent);
}

#[tokio::test]
async fn task_queries_report_completed_and_downloading_states() {
    let server = TestServer::start(|_request| HttpResponse::ok("state body"));
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let downloader = downloader(options_in(&dir), &reporter);
    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/state.txt"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    let tasks = downloader.get_tasks().await;
    assert_eq!(tasks.len(), 1);
    assert_eq!(*tasks[0].state.read().await, TaskState::Completed);
    assert!(downloader.get_downloading_tasks().await.is_empty());
}

#[tokio::test]
async fn chunked_download_records_ranges_and_respects_concurrency() {
    let body = pattern_bytes(128 * 1024);
    let server_body = body.clone();
    let server = TestServer::start(move |request| match request.header("range") {
        None => HttpResponse::ok(server_body.clone()),
        Some("bytes=0-0") => ranged_response(&server_body, "bytes=0-0"),
        Some(range) => {
            std::thread::sleep(Duration::from_millis(30));
            ranged_response(&server_body, range)
        }
    });
    let dir = TempDir::new();
    let reporter = TestReporter::new();
    let mut options = options_in(&dir);
    options.chunk_size = Some(32 * 1024);
    options.concurrency = 2;
    let downloader = downloader(options, &reporter);

    let result = downloader
        .download_multi(vec![DownloadResource::Url(server.url("/concurrency.bin"))])
        .await;
    assert!(result.is_ok(), "download failed: {:?}", result.err());
    assert_eq!(std::fs::read(dir.join("concurrency.bin")).unwrap(), body);

    let requests = server.requests();
    assert_eq!(server.request_count(), requests.len());
    let ranges: Vec<&str> = requests
        .iter()
        .filter_map(|request| request.header("range"))
        .collect();
    assert!(ranges.contains(&"bytes=0-0"));
    let mut chunk_ranges: Vec<(usize, usize)> = ranges
        .iter()
        .filter(|range| **range != "bytes=0-0")
        .map(|range| parse_byte_range(range, body.len()).expect("valid chunk range"))
        .collect();
    chunk_ranges.sort_unstable();
    assert_eq!(
        chunk_ranges,
        vec![
            (0, 32_767),
            (32_768, 65_535),
            (65_536, 98_303),
            (98_304, 131_071)
        ]
    );
    assert_eq!(
        server.max_concurrent_handlers(),
        2,
        "chunk requests should run two at a time under concurrency=2"
    );
}
