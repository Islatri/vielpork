use crate::base::algorithms::rate_remaining_progress;
use crate::base::algorithms::{
    auto_filename, custom_directory, custom_filename, generate_task_id, organize_by_domain,
    organize_by_type,
};
use crate::base::enums::{
    AuthMethod, DownloadResource, DownloadResult, DownloaderState, OperationType, TaskState,
};
use crate::base::structs::{DownloadMeta, DownloadOptions, DownloadProgress, ResolvedResource};
use crate::base::traits::{CombinedReporter, ResourceResolver};
use crate::error::{Error, Result};
use crate::task::{CURRENT_STATE_VERSION, DownloadTask, PersistentState, TaskStateRecord};
use crate::template::{TemplateContext, TemplateRenderer};
use futures::stream::{StreamExt, TryStreamExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::sync::RwLock;

const STATE_FILE_NAME: &str = "downloading.json";

#[derive(Clone)]
pub struct Downloader {
    client: Arc<RwLock<reqwest::Client>>,
    options: Arc<RwLock<DownloadOptions>>,
    pub state: Arc<RwLock<DownloaderState>>,
    pub tasks: Arc<RwLock<Vec<DownloadTask>>>,
    resolver: Arc<Box<dyn ResourceResolver>>,
    reporter: Arc<Box<dyn CombinedReporter>>,
    state_notifier: tokio::sync::broadcast::Sender<DownloaderState>,
}

fn task_id_for_resource(resource: &DownloadResource) -> u32 {
    match resource {
        DownloadResource::Url(url) => generate_task_id(url),
        DownloadResource::Id(id) => id.parse().unwrap_or_else(|_| generate_task_id(id)),
        DownloadResource::Params(params) => params
            .first()
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| generate_task_id(&params.join(""))),
        DownloadResource::HashMap(map) => map
            .get("id")
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| {
                generate_task_id(&map.values().cloned().collect::<Vec<_>>().join(""))
            }),
        DownloadResource::Resolved(resolved) => resolved.id,
    }
}

fn apply_request_auth(
    mut request: reqwest::RequestBuilder,
    resolved: &ResolvedResource,
) -> reqwest::RequestBuilder {
    for (key, value) in &resolved.headers {
        request = request.header(key, value);
    }
    match &resolved.auth {
        Some(AuthMethod::Basic { username, password }) => {
            let value = format!("{username}:{password}");
            let encoded = base64_simd::STANDARD.encode_to_string(value.as_bytes());
            request = request.header("Authorization", format!("Basic {encoded}"));
        }
        Some(AuthMethod::Bearer { token }) => {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        Some(AuthMethod::ApiKey { key, header }) => {
            request = request.header(header, key);
        }
        Some(AuthMethod::None) | None => {}
    }
    request
}

/// Parse a `Content-Range: bytes <start>-<end>/<total|*>` header.
fn parse_content_range(value: Option<&str>) -> Option<(u64, Option<u64>)> {
    let value = value?.trim();
    let rest = value.strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start: u64 = start.trim().parse().ok()?;
    let end: u64 = end.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        other => Some(other.parse().ok()?),
    };
    Some((start, total))
}

const MAX_RATE_LIMIT_WAIT_SECS: f64 = 31_536_000.0; // one year; absurd waits are clamped

/// Schedule the next permitted write for a byte rate limit.
///
/// Returns the time to sleep from `now` and the new `next_available` instant.
/// A zero rate or zero-byte write means unlimited.
fn rate_limit_schedule(
    now: std::time::Instant,
    next_available: std::time::Instant,
    bytes: u64,
    rate: u64,
) -> (std::time::Duration, std::time::Instant) {
    if rate == 0 || bytes == 0 {
        return (std::time::Duration::ZERO, next_available);
    }
    let start = next_available.max(now);
    let seconds = (bytes as f64 / rate as f64).min(MAX_RATE_LIMIT_WAIT_SECS);
    let duration = std::time::Duration::from_secs_f64(seconds);
    let finish = start
        .checked_add(duration)
        .unwrap_or_else(|| now + duration);
    (finish.saturating_duration_since(now), finish)
}

/// A small leaky-bucket limiter shared by tasks that need a common byte rate.
struct RateLimiter {
    rate: Option<u64>,
    next_available: std::sync::Mutex<std::time::Instant>,
}

impl RateLimiter {
    fn new(rate: Option<u64>) -> Self {
        Self {
            rate: rate.filter(|value| *value > 0),
            next_available: std::sync::Mutex::new(std::time::Instant::now()),
        }
    }

    async fn acquire(&self, bytes: u64) {
        let Some(rate) = self.rate else {
            return;
        };
        if bytes == 0 {
            return;
        }
        let wait = {
            let mut next = self
                .next_available
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let (wait, new_next) =
                rate_limit_schedule(std::time::Instant::now(), *next, bytes, rate);
            *next = new_next;
            wait
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

fn retry_delay(
    attempt: u32,
    base: std::time::Duration,
    max: std::time::Duration,
) -> std::time::Duration {
    let shift = attempt.saturating_sub(1).min(31);
    let factor = 1u32 << shift;
    base.saturating_mul(factor).min(max)
}

#[derive(Clone)]
struct DownloadSession {
    global_limiter: Arc<RateLimiter>,
    connection_limit: Arc<tokio::sync::Semaphore>,
}

enum ChunkFailure {
    Canceled,
    Other(Error),
}

struct ChunkedPlan<'a> {
    client: &'a reqwest::Client,
    resolved: &'a ResolvedResource,
    options: &'a DownloadOptions,
    session: &'a DownloadSession,
    task_id: u32,
    file_path: &'a Path,
    total: u64,
    chunk_size: u64,
}

impl From<Error> for ChunkFailure {
    fn from(error: Error) -> Self {
        Self::Other(error)
    }
}

impl From<reqwest::Error> for ChunkFailure {
    fn from(error: reqwest::Error) -> Self {
        Self::Other(error.into())
    }
}

impl From<std::io::Error> for ChunkFailure {
    fn from(error: std::io::Error) -> Self {
        Self::Other(error.into())
    }
}

enum ChunkedOutcome {
    Finished,
    UnsupportedRange,
}

const AUTO_CHUNK_MIN_TOTAL: u64 = 2 * 1024 * 1024;
const AUTO_CHUNK_MIN_SIZE: u64 = 256 * 1024;
const AUTO_CHUNK_MAX_SIZE: u64 = 8 * 1024 * 1024;

/// Decide whether a known-length response can be split into multiple Range
/// requests. `None` means "use the single-stream path".
fn chunk_size_for(total: u64, requested: Option<u64>, concurrency: u32) -> Option<u64> {
    if total == 0 {
        return None;
    }
    let size = match requested {
        Some(size) if size > 0 => size,
        _ => {
            if total < AUTO_CHUNK_MIN_TOTAL {
                return None;
            }
            let connections = u64::from(concurrency.max(1));
            (total / connections.saturating_mul(2)).clamp(AUTO_CHUNK_MIN_SIZE, AUTO_CHUNK_MAX_SIZE)
        }
    };
    if size >= total { None } else { Some(size) }
}

fn chunk_ranges(total: u64, chunk_size: u64) -> Vec<(u64, u64)> {
    let mut ranges = Vec::new();
    let mut start = 0u64;
    while start < total {
        let end = start
            .saturating_add(chunk_size.saturating_sub(1))
            .min(total - 1);
        ranges.push((start, end));
        start = end + 1;
    }
    ranges
}

fn part_path_for(file_path: &Path) -> PathBuf {
    let mut name = file_path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    file_path.with_file_name(name)
}

#[cfg(unix)]
fn write_at_once(file: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.write_at(buf, offset)
}

#[cfg(windows)]
fn write_at_once(file: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_write(buf, offset)
}

#[cfg(not(any(unix, windows)))]
fn write_at_once(file: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<usize> {
    use std::io::{Seek, SeekFrom, Write};
    let mut handle = file.try_clone()?;
    handle.seek(SeekFrom::Start(offset))?;
    handle.write(buf)
}

fn write_all_at(file: &std::fs::File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let written = write_at_once(file, buf, offset)?;
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write the whole range chunk",
            ));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

fn build_http_client(options: &DownloadOptions) -> Result<reqwest::Client> {
    let mut builder = reqwest::ClientBuilder::new()
        .user_agent(
            options
                .user_agent
                .clone()
                .unwrap_or_else(|| "vielpork".to_string()),
        )
        .redirect(reqwest::redirect::Policy::limited(
            options.max_redirects as usize,
        ))
        .danger_accept_invalid_certs(!options.tls_verify);

    if options.timeout > 0 {
        let timeout = std::time::Duration::from_secs(options.timeout);
        builder = builder.connect_timeout(timeout).read_timeout(timeout);
    }
    if let Some(proxy) = options.proxy.as_deref() {
        builder = builder.proxy(
            reqwest::Proxy::all(proxy).map_err(|e| format!("Invalid proxy configuration: {e}"))?,
        );
    }

    let mut headers = reqwest::header::HeaderMap::new();
    for (key, value) in &options.headers {
        let name = reqwest::header::HeaderName::from_bytes(key.as_bytes())
            .map_err(|e| format!("Invalid header name {key:?}: {e}"))?;
        let value = reqwest::header::HeaderValue::from_str(value)
            .map_err(|e| format!("Invalid header value for {key:?}: {e}"))?;
        headers.append(name, value);
    }
    builder = builder.default_headers(headers);

    builder
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}").into())
}

impl Downloader {
    /// Build a downloader and its HTTP client from `options`.
    ///
    /// Returns an error instead of panicking when the proxy, TLS settings,
    /// headers or client configuration are invalid.
    pub fn new(
        options: DownloadOptions,
        resolver: Box<dyn ResourceResolver>,
        reporter: Box<dyn CombinedReporter>,
    ) -> Result<Self> {
        let client = build_http_client(&options)?;
        Ok(Self {
            client: Arc::new(RwLock::new(client)),
            options: Arc::new(RwLock::new(options)),
            state: Arc::new(RwLock::new(DownloaderState::default())),
            tasks: Arc::new(RwLock::new(Vec::new())),
            resolver: Arc::new(resolver),
            reporter: Arc::new(reporter),
            state_notifier: tokio::sync::broadcast::channel(128).0,
        })
    }

    pub async fn transition_state(&self, new_state: DownloaderState) -> Result<()> {
        let mut current = self.state.write().await;

        let valid = matches!(
            (*current, new_state),
            (DownloaderState::Idle, DownloaderState::Idle)
                | (DownloaderState::Idle, DownloaderState::Running)
                | (DownloaderState::Running, DownloaderState::Suspended)
                | (DownloaderState::Suspended, DownloaderState::Running)
                | (DownloaderState::Stopped, DownloaderState::Idle)
                | (_, DownloaderState::Stopped)
        );

        if valid {
            *current = new_state;
            self.state_notifier.send(new_state).ok();
            Ok(())
        } else {
            Err(format!("Cannot transition from {:?} to {:?}", *current, new_state).into())
        }
    }
    /// Replace the stored options and rebuild the HTTP client from them.
    ///
    /// The new configuration applies to subsequent `download_multi` calls (each
    /// download task snapshots the client when it starts); in-flight tasks keep
    /// their snapshot. Invalid client configuration returns an error and leaves
    /// both the previous options and client untouched.
    pub async fn update_options(&self, options: DownloadOptions) -> Result<Self> {
        let client = build_http_client(&options)?;
        *self.options.write().await = options;
        *self.client.write().await = client;
        Ok(self.clone())
    }
    pub async fn get_options(&self) -> DownloadOptions {
        self.options.read().await.clone()
    }
    /// Snapshot of every known task, including Completed, Canceled, Paused and
    /// Failed tasks. Tasks remain here until a retry replaces the same id or a
    /// new `start()`/`init()` clears the list.
    pub async fn get_tasks(&self) -> Vec<DownloadTask> {
        self.tasks.read().await.clone()
    }
    /// Snapshot of tasks whose state is currently `TaskState::Downloading`.
    /// Pending, Paused, Completed, Canceled and Failed tasks are excluded.
    pub async fn get_downloading_tasks(&self) -> Vec<DownloadTask> {
        let tasks = self.tasks.read().await;
        futures::stream::iter(tasks.iter())
            .filter_map(|t| async move {
                let state = t.state.read().await;
                if *state == TaskState::Downloading {
                    Some(t.clone())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .await
    }
    //
    pub async fn optimize_resources(
        &self,
        resources: Vec<DownloadResource>,
        state: PersistentState,
    ) -> Vec<DownloadResource> {
        let mut optimized = Vec::new();
        let resolver = self.resolver.clone();
        // 先解析所有的资源，然后对比resolved_resources的url是否在state中且已完成或取消
        let resolved_resources = futures::future::join_all(
            resources
                .into_iter()
                .map(async |resource| resolver.resolve(&resource).await),
        )
        .await;

        for resolved in resolved_resources.into_iter().flatten() {
            // Skip only URLs whose previous task already reached a terminal
            // state. (The old `!= Completed || != Canceled` check was always
            // true, so completed/canceled downloads were retried forever.)
            let already_finished = state.tasks.iter().any(|record| {
                record.url == resolved.url
                    && matches!(record.state, TaskState::Completed | TaskState::Canceled)
            });
            if !already_finished {
                optimized.push(DownloadResource::Resolved(resolved));
            }
        }

        optimized
    }
    pub async fn start(&self, resources: Vec<DownloadResource>) -> Result<()> {
        self.init().await?;

        let options = self.get_options().await;
        let save_path = &options.save_path;
        let state_path = PathBuf::from(save_path).join(STATE_FILE_NAME);
        let optimized_resources = if state_path.exists() {
            let contents = tokio::fs::read_to_string(&state_path).await?;
            let state = PersistentState::from_json(&contents)?;
            self.optimize_resources(resources, state).await
        } else {
            resources
        };

        self.transition_state(DownloaderState::Running).await?;

        let downloader = self.clone();

        let reporter = self.reporter.clone();
        tokio::spawn(async move {
            if let Err(e) = downloader.download_multi(optimized_resources).await {
                reporter
                    .operation_result(
                        OperationType::Download,
                        0,
                        500,
                        format!("Download failed: {}", e),
                    )
                    .await
                    .ok();
            }
        });

        Ok(())
    }

    pub async fn pause(&self) -> Result<()> {
        self.transition_state(DownloaderState::Suspended).await
    }
    pub async fn resume(&self) -> Result<()> {
        self.transition_state(DownloaderState::Running).await
    }
    pub async fn stop(&self) -> Result<()> {
        self.transition_state(DownloaderState::Stopped).await
    }
    pub async fn init(&self) -> Result<()> {
        self.tasks.write().await.clear();
        self.transition_state(DownloaderState::Idle).await
    }

    async fn generate_path(
        &self,
        resource: &DownloadResource,
        resolved: &ResolvedResource,
        meta: &DownloadMeta,
    ) -> Result<PathBuf> {
        let options = self.get_options().await;
        // 获取基础保存目录
        let base_dir = PathBuf::from(&options.save_path);

        // println!("options.path_policy {:?}", options.path_policy);

        let template = options.path_policy.template.as_deref().unwrap_or("");
        let dir_template = options.path_policy.dir_template.as_deref().unwrap_or("");
        let max_length = options.path_policy.max_length.unwrap_or(255);

        // 步骤1：确定文件名
        let filename = match options.path_policy.naming.as_str() {
            "auto" => auto_filename(resolved, meta).await?,
            "custom" => {
                custom_filename(
                    resource,
                    resolved,
                    &TemplateRenderer::new(),
                    meta,
                    template,
                    max_length,
                )
                .await?
            }
            _ => {
                return Err("Invalid naming policy".into());
            }
        };

        // 步骤2：确定目录结构
        let subdir = match options.path_policy.organization.as_str() {
            "flat" => PathBuf::new(),
            "by_type" => organize_by_type(meta).await?,
            "by_domain" => organize_by_domain(resolved).await?,
            "custom" => {
                let path_buf = PathBuf::from(&filename);
                let extension = path_buf.extension().map(|e| e.to_str().unwrap_or_default());

                let context = TemplateContext {
                    url: &resolved.url,
                    domain: None,
                    filename: &filename,
                    extension,
                    meta,
                    download_time: chrono::Utc::now(),
                    custom_data: None,
                };
                custom_directory(dir_template, &context, &TemplateRenderer::new()).await?
            }
            _ => {
                return Err("Invalid organization policy".into());
            }
        };

        // 步骤3：构建完整路径
        let mut full_path = base_dir.join(subdir).join(filename);

        // 步骤4：处理路径冲突
        full_path = self.handle_conflict(full_path).await?;

        Ok(full_path)
    }

    async fn handle_conflict(&self, mut path: PathBuf) -> Result<PathBuf> {
        let mut counter = 1;
        let original_path = path.clone();
        let options = self.get_options().await;

        while path.exists() {
            match options.path_policy.conflict.as_str() {
                "overwrite" => {
                    break;
                }
                "rename" => {
                    let stem = original_path
                        .file_stem()
                        .unwrap_or_default()
                        .to_str()
                        .unwrap_or_default();
                    let ext = original_path
                        .extension()
                        .map(|e| format!(".{}", e.to_str().unwrap_or_default()))
                        .unwrap_or_default();

                    path.set_file_name(format!("{}_{}{}", stem, counter, ext));
                    counter += 1;
                }
                "error" => {
                    return Err("File already exists".into());
                }
                _ => {
                    return Err("Invalid conflict policy".into());
                }
            }
        }
        Ok(path)
    }
    pub async fn download_multi(&self, resources: Vec<DownloadResource>) -> Result<()> {
        let options = self.get_options().await;
        if options.concurrency == 0 {
            return Err("concurrency must be at least 1".into());
        }
        if options.create_dirs {
            tokio::fs::create_dir_all(&options.save_path).await?;
        }
        let concurrency_limit = options.concurrency as usize;
        let total_resources = resources.len();
        let max_attempts = options.max_retries.saturating_add(1);
        let retry_base = std::time::Duration::from_millis(options.retry_base_delay_ms);
        let retry_max = std::time::Duration::from_millis(options.retry_max_delay_ms);
        let session = DownloadSession {
            global_limiter: Arc::new(RateLimiter::new(options.rate_limit)),
            connection_limit: Arc::new(tokio::sync::Semaphore::new(concurrency_limit)),
        };

        let results = futures::stream::iter(resources)
            .map(|resource| {
                let session = session.clone();
                async move {
                    let task_id = task_id_for_resource(&resource);
                    let mut attempts = 0u32;
                    loop {
                        attempts += 1;
                        match self.download_task(resource.clone(), session.clone()).await {
                            Ok(()) => return Ok(attempts),
                            Err(error) if attempts >= max_attempts || !error.is_retryable() => {
                                let retryable = error.is_retryable();
                                self.reporter
                                    .finish_task(
                                        task_id,
                                        DownloadResult::Failed {
                                            error: error.to_string(),
                                            retryable,
                                        },
                                    )
                                    .await
                                    .ok();
                                return Err((error, attempts));
                            }
                            Err(_) => {
                                tokio::time::sleep(retry_delay(attempts, retry_base, retry_max))
                                    .await;
                            }
                        }
                    }
                }
            })
            .buffer_unordered(concurrency_limit)
            .collect::<Vec<_>>()
            .await;

        let mut failed = 0usize;
        for result in results {
            if let Err((error, attempts)) = result {
                failed += 1;
                self.reporter
                    .operation_result(
                        OperationType::Download,
                        0,
                        500,
                        format!("Failed to download resource after {attempts} attempt(s): {error}"),
                    )
                    .await
                    .ok();
            }
        }

        let interrupted = if *self.state.read().await == DownloaderState::Stopped {
            true
        } else {
            let tasks = self.tasks.read().await;
            let mut canceled = false;
            for task in tasks.iter() {
                if *task.state.read().await == TaskState::Canceled {
                    canceled = true;
                    break;
                }
            }
            canceled
        };

        let state_path = PathBuf::from(&options.save_path).join(STATE_FILE_NAME);
        if failed == 0 && !interrupted {
            // A missing state file is the normal case for a fresh download.
            match tokio::fs::remove_file(&state_path).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            self.reporter
                .operation_result(
                    OperationType::Download,
                    0,
                    200,
                    "All Tasks Completed".to_string(),
                )
                .await?;
            Ok(())
        } else if failed == 0 {
            Err(format!(
                "download interrupted; progress kept in {}",
                state_path.display()
            )
            .into())
        } else {
            Err(format!(
                "{failed} of {total_resources} download(s) failed; progress kept in {}",
                state_path.display()
            )
            .into())
        }
    }

    async fn handle_stopped(&self, task_id: u32, task: &DownloadTask) -> Result<()> {
        // Keep the task in a resumable state so the saved checkpoint is not
        // skipped as Canceled on the next `start()`.
        task.pause().await?;
        self.reporter
            .operation_result(
                OperationType::Download,
                task_id,
                200,
                "Download stopped".to_string(),
            )
            .await
            .ok();
        self.reporter
            .finish_task(task_id, DownloadResult::Canceled)
            .await?;
        self.save_state().await?;
        Ok(())
    }

    async fn handle_canceled(&self, task_id: u32) -> Result<()> {
        self.reporter
            .finish_task(task_id, DownloadResult::Canceled)
            .await?;
        self.reporter
            .operation_result(
                OperationType::Download,
                task_id,
                200,
                "Download canceled".to_string(),
            )
            .await
            .ok();
        self.save_state().await?;
        Ok(())
    }

    async fn download_task(
        &self,
        resource: DownloadResource,
        session: DownloadSession,
    ) -> Result<()> {
        if *self.state.read().await == DownloaderState::Stopped {
            return Ok(());
        }

        let save_interval = tokio::time::Duration::from_secs(1);
        let mut last_save = tokio::time::Instant::now();
        let client = self.client.read().await.clone();

        let task_id = task_id_for_resource(&resource);
        let resolved = self.resolver.resolve(&resource).await?;

        // First request discovers metadata: size, content type, suggested filename.
        let probe_permit = session
            .connection_limit
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "download connection limiter was closed")?;
        let pre_request = apply_request_auth(client.get(resolved.url.as_str()), &resolved);
        let pre_response = pre_request.send().await?;
        if !pre_response.status().is_success() {
            return Err(Error::http_status(pre_response.status()));
        }
        let meta = DownloadMeta::from_headers(pre_response.headers());
        let mut pre_response = Some(pre_response);
        let mut probe_permit = Some(probe_permit);

        let file_path = self.generate_path(&resource, &resolved, &meta).await?;
        let options = self.get_options().await;
        // Resume is itself a Range request; disable both when Range is off.
        let resume = options.resume_download && options.enable_range;
        let connection_limiter = RateLimiter::new(options.per_connection_rate_limit);
        let progress_interval = std::time::Duration::from_millis(options.progress_interval);
        let mut last_progress = tokio::time::Instant::now();

        let expected_from_headers = meta.expected_size;
        let mut expected_total = expected_from_headers;
        let mut existing_len = 0u64;
        if resume && file_path.exists() {
            existing_len = tokio::fs::metadata(&file_path).await?.len();
        }
        if let Some(total) = expected_from_headers {
            if existing_len > total {
                // A file longer than the expected body cannot be resumed safely.
                existing_len = 0;
            }
        }

        if resume && existing_len > 0 && expected_from_headers == Some(existing_len) {
            self.reporter.start_task(task_id, existing_len).await?;
            self.reporter
                .finish_task(
                    task_id,
                    DownloadResult::Success {
                        path: file_path.clone(),
                        size: existing_len,
                        duration: std::time::Duration::ZERO,
                    },
                )
                .await?;
            return Ok(());
        }

        if options.enable_range && existing_len == 0 {
            if let Some(total) = expected_from_headers {
                if let Some(chunk_size) =
                    chunk_size_for(total, options.chunk_size, options.concurrency)
                {
                    let plan = ChunkedPlan {
                        client: &client,
                        resolved: &resolved,
                        options: &options,
                        session: &session,
                        task_id,
                        file_path: &file_path,
                        total,
                        chunk_size,
                    };
                    drop(pre_response.take());
                    drop(probe_permit.take());
                    if let ChunkedOutcome::Finished = self.download_chunked(&plan).await? {
                        return Ok(());
                    }
                }
            }
        }

        // For a fresh single-stream download the metadata response is already a
        // regular GET; reuse it as the body response instead of downloading the
        // resource twice.
        let reuse_probe_response = !(resume && existing_len > 0)
            && pre_response
                .as_ref()
                .is_some_and(|response| response.status() == reqwest::StatusCode::OK);
        let (response, _body_permit) = if reuse_probe_response {
            (
                pre_response.take().expect("status checked above"),
                probe_permit
                    .take()
                    .expect("probe permit kept together with the response"),
            )
        } else {
            drop(pre_response.take());
            drop(probe_permit.take());
            let mut request = client.get(resolved.url.as_str());
            if resume && existing_len > 0 {
                request = request.header("Range", format!("bytes={existing_len}-"));
            }
            let request = apply_request_auth(request, &resolved);
            let permit = session
                .connection_limit
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| "download connection limiter was closed")?;
            let response = request.send().await?;
            (response, permit)
        };
        let status = response.status();

        let mut append = false;
        let mut downloaded: u64;
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            let range = response
                .headers()
                .get("Content-Range")
                .and_then(|value| value.to_str().ok());
            match parse_content_range(range) {
                Some((start, total)) if resume && existing_len > 0 && start == existing_len => {
                    append = true;
                    downloaded = existing_len;
                    if let Some(total) = total {
                        expected_total = Some(total);
                    }
                }
                _ => {
                    return Err(
                        "server returned an invalid Content-Range for the requested resume offset"
                            .into(),
                    );
                }
            }
        } else if status.is_success() {
            // Either a fresh download or the server ignored our Range header and
            // sent the whole body. In both cases we must start from byte zero and
            // truncate anything that was already on disk.
            downloaded = 0;
            expected_total = response.content_length().or(expected_from_headers);
        } else {
            return Err(Error::http_status(status));
        }

        let total_for_reporter = expected_total.unwrap_or(0);
        let task = DownloadTask::new(
            task_id,
            resolved.url.clone(),
            file_path.clone(),
            total_for_reporter,
        );
        {
            let mut tasks = self.tasks.write().await;
            tasks.retain(|existing| existing.id != task_id);
            tasks.push(task.clone());
        }
        self.reporter
            .start_task(task_id, total_for_reporter)
            .await?;

        let file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&file_path)
            .await?;

        let mut stream = response.bytes_stream();
        let start_time = tokio::time::Instant::now();
        let mut file = BufWriter::with_capacity(options.buffer_size.max(1), file);

        loop {
            let next_chunk = tokio::select! {
                chunk = stream.next() => chunk,
                _ = tokio::time::sleep(tokio::time::Duration::from_millis(100)) => {
                    // React to stop/cancel even while the server sends nothing.
                    if *self.state.read().await == DownloaderState::Stopped {
                        return self.handle_stopped(task_id, &task).await;
                    }
                    if *task.state.read().await == TaskState::Canceled {
                        return self.handle_canceled(task_id).await;
                    }
                    if *self.state.read().await == DownloaderState::Idle {
                        self.transition_state(DownloaderState::Running).await?;
                    }
                    continue;
                }
            };
            let Some(chunk) = next_chunk else {
                break;
            };
            // Copy the state out of the lock instead of holding a read guard
            // across awaits (which could deadlock against `transition_state`).
            let global_state = *self.state.read().await;
            match global_state {
                DownloaderState::Stopped => {
                    return self.handle_stopped(task_id, &task).await;
                }
                DownloaderState::Idle => {
                    self.transition_state(DownloaderState::Running).await?;
                }
                DownloaderState::Suspended => {
                    task.pause().await?;
                    while *self.state.read().await == DownloaderState::Suspended {
                        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                    }
                    if *self.state.read().await == DownloaderState::Stopped {
                        return self.handle_stopped(task_id, &task).await;
                    }
                    // Paused -> Downloading is allowed. This avoids the old path
                    // where a resumed task stayed Paused for every later chunk.
                    task.start().await?;
                }
                DownloaderState::Running => {}
            }

            let task_state = *task.state.read().await;
            match task_state {
                TaskState::Canceled => return self.handle_canceled(task_id).await,
                TaskState::Failed | TaskState::Completed => break,
                TaskState::Pending => task.start().await?,
                TaskState::Downloading => {}
                TaskState::Paused => {
                    while *task.state.read().await == TaskState::Paused {
                        if *self.state.read().await == DownloaderState::Stopped {
                            return self.handle_stopped(task_id, &task).await;
                        }
                        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                    }
                    let resumed_task_state = *task.state.read().await;
                    match resumed_task_state {
                        TaskState::Pending => task.start().await?,
                        TaskState::Downloading => {}
                        TaskState::Canceled => return self.handle_canceled(task_id).await,
                        TaskState::Failed | TaskState::Completed => break,
                        TaskState::Paused => {}
                    }
                }
            }

            let chunk = chunk?;
            connection_limiter.acquire(chunk.len() as u64).await;
            session.global_limiter.acquire(chunk.len() as u64).await;
            downloaded += chunk.len() as u64;
            let progress = self.calculate_progress(downloaded, total_for_reporter, start_time);
            *task.progress.lock().await = progress.clone();
            if progress_interval.is_zero() || last_progress.elapsed() >= progress_interval {
                self.reporter.update_progress(task_id, &progress).await?;
                last_progress = tokio::time::Instant::now();
            }

            if last_save.elapsed() >= save_interval {
                self.save_state().await?;
                last_save = tokio::time::Instant::now();
            }
            file.write_all(&chunk).await?;
        }

        file.flush().await?;
        let file = file.into_inner();
        file.sync_all().await?;
        drop(file);

        let final_progress = self.calculate_progress(downloaded, total_for_reporter, start_time);
        *task.progress.lock().await = final_progress.clone();
        self.reporter
            .update_progress(task_id, &final_progress)
            .await?;

        let final_size = tokio::fs::metadata(&file_path).await?;
        let completed = match expected_total {
            Some(total) => final_size.len() == total,
            None => true,
        };
        if completed {
            task.transition_state(TaskState::Completed).await?;
            self.reporter
                .operation_result(
                    OperationType::Download,
                    task_id,
                    200,
                    "Download task success".to_string(),
                )
                .await
                .ok();
            self.reporter
                .finish_task(
                    task_id,
                    DownloadResult::Success {
                        path: file_path.clone(),
                        size: final_size.len(),
                        duration: start_time.elapsed(),
                    },
                )
                .await?;
        } else {
            let total = expected_total.unwrap_or(0);
            let mismatch = format!(
                "Downloaded size mismatch: {} != {}",
                final_size.len(),
                total
            );
            tokio::fs::remove_file(&file_path).await?;
            task.transition_state(TaskState::Failed).await?;
            self.reporter
                .operation_result(
                    OperationType::Download,
                    task_id,
                    500,
                    "Downloaded size mismatch".to_string(),
                )
                .await
                .ok();
            self.reporter
                .finish_task(
                    task_id,
                    DownloadResult::Failed {
                        error: mismatch.clone(),
                        retryable: true,
                    },
                )
                .await?;
            self.save_state().await?;
            return Err(Error::retryable(mismatch));
        }

        self.save_state().await?;

        Ok(())
    }

    async fn chunk_wait_until_active(&self, task: &DownloadTask) -> bool {
        loop {
            if *self.state.read().await == DownloaderState::Stopped {
                return false;
            }
            if *task.state.read().await == TaskState::Canceled {
                return false;
            }
            if *self.state.read().await == DownloaderState::Suspended
                || *task.state.read().await == TaskState::Paused
            {
                tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                continue;
            }
            return true;
        }
    }

    async fn cleanup_incomplete_chunked(
        &self,
        task_id: u32,
        task: &DownloadTask,
        part_path: &Path,
    ) -> Result<()> {
        let _ = tokio::fs::remove_file(part_path).await;
        if *self.state.read().await == DownloaderState::Stopped {
            self.handle_stopped(task_id, task).await?;
        } else {
            self.handle_canceled(task_id).await?;
        }
        Ok(())
    }

    async fn download_chunked(&self, plan: &ChunkedPlan<'_>) -> Result<ChunkedOutcome> {
        let ChunkedPlan {
            client,
            resolved,
            options,
            session,
            task_id,
            file_path,
            total,
            chunk_size,
        } = *plan;

        // A one-byte Range probe verifies that the server really honours Range
        // requests before any partial file or task state is created.
        let probe_permit = session
            .connection_limit
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "download connection limiter was closed")?;
        let probe_request = client
            .get(resolved.url.as_str())
            .header("Range", "bytes=0-0");
        let probe_request = apply_request_auth(probe_request, resolved);
        let probe_response = probe_request.send().await?;
        let probe_range = probe_response
            .headers()
            .get("Content-Range")
            .and_then(|value| value.to_str().ok());
        let probe_ok = probe_response.status() == reqwest::StatusCode::PARTIAL_CONTENT
            && parse_content_range(probe_range)
                .is_some_and(|(start, range_total)| start == 0 && range_total == Some(total));
        drop(probe_response);
        drop(probe_permit);
        if !probe_ok {
            return Ok(ChunkedOutcome::UnsupportedRange);
        }

        let part_path = part_path_for(file_path);
        let part_file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&part_path)?;
        part_file.set_len(total)?;
        let shared_file = Arc::new(part_file);

        if *self.state.read().await == DownloaderState::Idle {
            self.transition_state(DownloaderState::Running).await?;
        }
        let task = DownloadTask::new(
            task_id,
            resolved.url.clone(),
            file_path.to_path_buf(),
            total,
        );
        {
            let mut tasks = self.tasks.write().await;
            tasks.retain(|existing| existing.id != task_id);
            tasks.push(task.clone());
        }
        task.start().await?;
        self.reporter.start_task(task_id, total).await?;

        let downloaded = Arc::new(AtomicU64::new(0));
        let start_time = tokio::time::Instant::now();
        let progress_interval = std::time::Duration::from_millis(options.progress_interval);
        let last_progress = std::sync::Mutex::new(tokio::time::Instant::now());
        let ranges = chunk_ranges(total, chunk_size);
        let chunk_concurrency = (options.concurrency.max(1) as usize).min(ranges.len());

        let workers = futures::stream::iter(ranges)
            .map(|(start, end)| {
                let shared_file = Arc::clone(&shared_file);
                let downloaded = Arc::clone(&downloaded);
                let last_progress = &last_progress;
                let task = &task;
                let session = session.clone();
                async move {
                    let permit = session
                        .connection_limit
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| {
                            ChunkFailure::Other("download connection limiter was closed".into())
                        })?;
                    if !self.chunk_wait_until_active(task).await {
                        return Err(ChunkFailure::Canceled);
                    }
                    let request = client
                        .get(resolved.url.as_str())
                        .header("Range", format!("bytes={start}-{end}"));
                    let request = apply_request_auth(request, resolved);
                    let response = request.send().await.map_err(ChunkFailure::from)?;
                    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                        return Err(ChunkFailure::Other(Error::http_status(response.status())));
                    }
                    let range = response
                        .headers()
                        .get("Content-Range")
                        .and_then(|value| value.to_str().ok());
                    if !matches!(
                        parse_content_range(range),
                        Some((range_start, Some(range_total)))
                            if range_start == start && range_total == total
                    ) {
                        return Err(ChunkFailure::Other(Error::retryable(format!(
                            "invalid Content-Range for chunk bytes={start}-{end}"
                        ))));
                    }

                    let connection_limiter = RateLimiter::new(options.per_connection_rate_limit);
                    let mut stream = response.bytes_stream();
                    let mut offset = start;
                    loop {
                        let next_chunk = tokio::select! {
                            chunk = stream.next() => chunk,
                            _ = tokio::time::sleep(tokio::time::Duration::from_millis(100)) => {
                                if !self.chunk_wait_until_active(task).await {
                                    return Err(ChunkFailure::Canceled);
                                }
                                continue;
                            }
                        };
                        let Some(chunk) = next_chunk else {
                            break;
                        };
                        if !self.chunk_wait_until_active(task).await {
                            return Err(ChunkFailure::Canceled);
                        }
                        let chunk = chunk.map_err(ChunkFailure::from)?;
                        connection_limiter.acquire(chunk.len() as u64).await;
                        session.global_limiter.acquire(chunk.len() as u64).await;
                        let len = chunk.len() as u64;
                        if offset.checked_add(len).is_none_or(|next| next > end + 1) {
                            return Err(ChunkFailure::Other(Error::retryable(format!(
                                "server sent too many bytes for chunk bytes={start}-{end}"
                            ))));
                        }
                        write_all_at(&shared_file, &chunk, offset)?;
                        offset += len;
                        let total_downloaded = downloaded.fetch_add(len, Ordering::SeqCst) + len;
                        let report = if progress_interval.is_zero() {
                            true
                        } else {
                            let mut last = last_progress
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            if last.elapsed() >= progress_interval {
                                *last = tokio::time::Instant::now();
                                true
                            } else {
                                false
                            }
                        };
                        if report {
                            let progress =
                                self.calculate_progress(total_downloaded, total, start_time);
                            *task.progress.lock().await = progress.clone();
                            self.reporter
                                .update_progress(task_id, &progress)
                                .await
                                .map_err(ChunkFailure::from)?;
                        }
                    }
                    if offset != end + 1 {
                        return Err(ChunkFailure::Other(Error::retryable(format!(
                            "short range chunk bytes={start}-{end}: got {} bytes",
                            offset - start
                        ))));
                    }
                    drop(permit);
                    Ok::<(), ChunkFailure>(())
                }
            })
            .buffer_unordered(chunk_concurrency.max(1))
            .try_collect::<Vec<()>>();

        let result = workers.await;
        drop(shared_file);
        match result {
            Ok(_) => {}
            Err(ChunkFailure::Canceled) => {
                self.cleanup_incomplete_chunked(task_id, &task, &part_path)
                    .await?;
                return Ok(ChunkedOutcome::Finished);
            }
            Err(ChunkFailure::Other(error)) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(error);
            }
        }

        if !self.chunk_wait_until_active(&task).await {
            self.cleanup_incomplete_chunked(task_id, &task, &part_path)
                .await?;
            return Ok(ChunkedOutcome::Finished);
        }
        match *task.state.read().await {
            TaskState::Pending => task.start().await?,
            TaskState::Downloading => {}
            TaskState::Canceled => {
                self.cleanup_incomplete_chunked(task_id, &task, &part_path)
                    .await?;
                return Ok(ChunkedOutcome::Finished);
            }
            TaskState::Paused | TaskState::Failed | TaskState::Completed => {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err("download task is not in a runnable state".into());
            }
        }

        tokio::fs::rename(&part_path, file_path).await?;
        task.transition_state(TaskState::Completed).await?;
        let final_progress = self.calculate_progress(total, total, start_time);
        *task.progress.lock().await = final_progress.clone();
        self.reporter
            .update_progress(task_id, &final_progress)
            .await?;
        self.reporter
            .operation_result(
                OperationType::Download,
                task_id,
                200,
                "Download task success".to_string(),
            )
            .await
            .ok();
        self.reporter
            .finish_task(
                task_id,
                DownloadResult::Success {
                    path: file_path.to_path_buf(),
                    size: total,
                    duration: start_time.elapsed(),
                },
            )
            .await?;
        self.save_state().await?;
        Ok(ChunkedOutcome::Finished)
    }

    pub async fn pause_task(&self, task_id: u32) -> Result<()> {
        let tasks = self.tasks.write().await;
        if let Some(task) = tasks.iter().find(|t| t.id == task_id) {
            task.pause().await?;
            Ok(())
        } else {
            Err(format!("Task {} not found", task_id).into())
        }
    }

    pub async fn resume_task(&self, task_id: u32) -> Result<()> {
        let tasks = self.tasks.write().await;
        if let Some(task) = tasks.iter().find(|t| t.id == task_id) {
            task.resume().await?;
            Ok(())
        } else {
            Err(format!("Task {} not found", task_id).into())
        }
    }

    pub async fn cancel_task(&self, task_id: u32) -> Result<()> {
        let tasks = self.tasks.write().await;
        if let Some(task) = tasks.iter().find(|t| t.id == task_id) {
            task.cancel().await?;
            Ok(())
        } else {
            Err(format!("Task {} not found", task_id).into())
        }
    }

    pub async fn save_state(&self) -> Result<()> {
        let tasks = self.tasks.write().await;
        let mut task_states = Vec::new();
        for task in tasks.iter() {
            let progress = task.progress.lock().await;
            let task_state = TaskStateRecord {
                id: task.id,
                url: task.url.clone(),
                downloaded_bytes: progress.bytes_downloaded,
                total_bytes: progress.total_bytes,
                file_path: task.file_path.clone(),
                state: *task.state.read().await,
            };
            task_states.push(task_state);
        }
        let state = PersistentState::new(task_states);
        let contents = state.to_json()?;

        let options = self.get_options().await;

        let downloading_path = PathBuf::from(&options.save_path).join(STATE_FILE_NAME);
        let temporary_path = PathBuf::from(&options.save_path).join("downloading.json.tmp");

        // Write-then-rename so an interrupted save cannot leave a half-written
        // checkpoint that breaks the next `start()`.
        tokio::fs::write(&temporary_path, contents).await?;
        tokio::fs::rename(&temporary_path, &downloading_path).await?;

        Ok(())
    }

    pub async fn load_state(&self, state: PersistentState) -> Result<()> {
        if state.version > CURRENT_STATE_VERSION {
            return Err(format!(
                "Unsupported download state version {} (maximum supported: {})",
                state.version, CURRENT_STATE_VERSION
            )
            .into());
        }
        let mut tasks = self.tasks.write().await;
        for task_state in state.tasks {
            let task = DownloadTask::new(
                task_state.id,
                task_state.url,
                task_state.file_path,
                task_state.total_bytes,
            );

            let start_time = tokio::time::Instant::now();
            let progress = self.calculate_progress(
                task_state.downloaded_bytes,
                task_state.total_bytes,
                start_time,
            );

            *task.progress.lock().await = progress;

            *task.state.write().await = task_state.state;

            tasks.push(task);
        }
        Ok(())
    }

    pub async fn load_state_from_file(&mut self, state_path: String) -> Result<()> {
        let contents = tokio::fs::read_to_string(state_path).await?;
        let state = PersistentState::from_json(&contents)?;
        self.load_state(state).await
    }
    fn calculate_progress(
        &self,
        downloaded: u64,
        total: u64,
        start_time: tokio::time::Instant,
    ) -> DownloadProgress {
        let elapsed = start_time.elapsed();
        let (rate, remaining_time, progress) = rate_remaining_progress(downloaded, total, elapsed);

        DownloadProgress {
            bytes_downloaded: downloaded,
            total_bytes: total,
            rate,
            remaining_time,
            progress_percentage: progress * 100.0,
        }
    }
}

// Convenience function for multi-download
pub async fn download_urls(
    resources: Vec<DownloadResource>,
    options: DownloadOptions,
    resolver: Box<dyn ResourceResolver>,
    reporter: Box<dyn CombinedReporter>,
) -> Result<()> {
    let downloader = Downloader::new(options, resolver, reporter)?;
    downloader.download_multi(resources).await
}

// Quick multi-download with default settings
pub async fn quick_download_multi(
    resources: Vec<DownloadResource>,
    resolver: Box<dyn ResourceResolver>,
    reporter: Box<dyn CombinedReporter>,
) -> Result<()> {
    let config = DownloadOptions::default().with_save_path("fetch".to_string());

    download_urls(resources, config, resolver, reporter).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_parser_accepts_valid_ranges() {
        assert_eq!(
            parse_content_range(Some("bytes 5-10/11")),
            Some((5, Some(11)))
        );
        assert_eq!(parse_content_range(Some("bytes 0-0/*")), Some((0, None)));
        assert_eq!(parse_content_range(Some("bytes 10-5/11")), None);
        assert_eq!(parse_content_range(Some("items 0-1/2")), None);
        assert_eq!(parse_content_range(None), None);
    }

    #[test]
    fn task_ids_handle_all_resource_shapes_without_panicking() {
        assert_eq!(
            task_id_for_resource(&DownloadResource::Params(Vec::new())),
            generate_task_id("")
        );
        assert_eq!(
            task_id_for_resource(&DownloadResource::Params(vec!["42".into()])),
            42
        );
        assert_eq!(task_id_for_resource(&DownloadResource::Id("7".into())), 7);
        let mut map = std::collections::HashMap::new();
        map.insert("id".to_string(), "9".to_string());
        assert_eq!(task_id_for_resource(&DownloadResource::HashMap(map)), 9);
    }

    #[test]
    fn rate_limit_schedule_paces_bytes_and_handles_unlimited() {
        let now = std::time::Instant::now();
        let (wait, next) = rate_limit_schedule(now, now, 0, 1000);
        assert_eq!(wait, std::time::Duration::ZERO);
        assert_eq!(next, now);

        let (wait, next) = rate_limit_schedule(now, now, 500, 1000);
        assert!((wait.as_secs_f64() - 0.5).abs() < 1e-6);
        assert!((next.duration_since(now).as_secs_f64() - 0.5).abs() < 1e-6);

        let (wait, next2) = rate_limit_schedule(now, next, 500, 1000);
        assert!((wait.as_secs_f64() - 1.0).abs() < 1e-6);
        assert!((next2.duration_since(now).as_secs_f64() - 1.0).abs() < 1e-6);

        let (wait, next) = rate_limit_schedule(now, now, 500, 0);
        assert_eq!(wait, std::time::Duration::ZERO);
        assert_eq!(next, now);

        let future = now + std::time::Duration::from_secs(5);
        let (wait, next) = rate_limit_schedule(now, future, 0, 1000);
        assert_eq!(wait, std::time::Duration::ZERO);
        assert_eq!(next, future);
    }

    #[test]
    fn chunk_size_auto_rule_and_explicit_values() {
        assert_eq!(chunk_size_for(1024, None, 4), None);
        assert_eq!(
            chunk_size_for(AUTO_CHUNK_MIN_TOTAL, None, 4),
            Some(AUTO_CHUNK_MIN_SIZE)
        );
        assert_eq!(
            chunk_size_for(100 * 1024 * 1024, None, 4),
            Some(AUTO_CHUNK_MAX_SIZE)
        );
        assert_eq!(chunk_size_for(1024, Some(256), 4), Some(256));
        assert_eq!(chunk_size_for(1024, Some(1024), 4), None);
        assert_eq!(chunk_size_for(1024, Some(0), 4), None);
        assert_eq!(chunk_size_for(0, Some(256), 4), None);
    }

    #[test]
    fn chunk_ranges_cover_the_whole_file_without_gaps() {
        assert_eq!(chunk_ranges(10, 3), vec![(0, 2), (3, 5), (6, 8), (9, 9)]);
        assert_eq!(chunk_ranges(8, 4), vec![(0, 3), (4, 7)]);
        assert_eq!(chunk_ranges(1, 10), vec![(0, 0)]);
        assert_eq!(
            part_path_for(Path::new("a/b.bin")),
            PathBuf::from("a/b.bin.part")
        );
    }

    #[test]
    fn retry_delay_is_exponential_and_capped() {
        let base = std::time::Duration::from_millis(50);
        let max = std::time::Duration::from_millis(180);
        assert_eq!(
            retry_delay(1, base, max),
            std::time::Duration::from_millis(50)
        );
        assert_eq!(
            retry_delay(2, base, max),
            std::time::Duration::from_millis(100)
        );
        assert_eq!(
            retry_delay(3, base, max),
            std::time::Duration::from_millis(180)
        );
        assert_eq!(
            retry_delay(20, base, max),
            std::time::Duration::from_millis(180)
        );
        assert_eq!(
            retry_delay(1, std::time::Duration::ZERO, max),
            std::time::Duration::ZERO
        );
    }
}
