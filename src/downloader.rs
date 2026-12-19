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
use crate::error::Result;
use crate::task::{CURRENT_STATE_VERSION, DownloadTask, PersistentState, TaskStateRecord};
use crate::template::{TemplateContext, TemplateRenderer};
use futures::stream::StreamExt;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::sync::RwLock;

const STATE_FILE_NAME: &str = "downloading.json";

#[derive(Clone)]
pub struct Downloader {
    client: reqwest::Client,
    options: Arc<RwLock<DownloadOptions>>,
    pub state: Arc<RwLock<DownloaderState>>,
    pub tasks: Arc<RwLock<Vec<DownloadTask>>>,
    resolver: Arc<Box<dyn ResourceResolver>>,
    reporter: Arc<Box<dyn CombinedReporter>>,
    state_notifier: tokio::sync::broadcast::Sender<DownloaderState>,
    cancel_token: tokio_util::sync::CancellationToken,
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
                reqwest::Proxy::all(proxy)
                    .map_err(|e| format!("Invalid proxy configuration: {e}"))?,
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

        let client = builder
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;
        Ok(Self {
            client,
            options: Arc::new(RwLock::new(options)),
            state: Arc::new(RwLock::new(DownloaderState::default())),
            tasks: Arc::new(RwLock::new(Vec::new())),
            resolver: Arc::new(resolver),
            reporter: Arc::new(reporter),
            state_notifier: tokio::sync::broadcast::channel(128).0,
            cancel_token: tokio_util::sync::CancellationToken::new(),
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
    pub async fn update_options(&self, options: DownloadOptions) -> Self {
        *self.options.write().await = options;
        self.clone()
    }
    pub async fn get_options(&self) -> DownloadOptions {
        self.options.read().await.clone()
    }
    pub async fn get_tasks(&self) -> Vec<DownloadTask> {
        self.tasks.read().await.clone()
    }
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
        self.tasks.write().await.clear();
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
        let global_limiter = Arc::new(RateLimiter::new(options.rate_limit));

        let results = futures::stream::iter(resources)
            .map(|resource| {
                let global_limiter = Arc::clone(&global_limiter);
                async move {
                    let task_id = task_id_for_resource(&resource);
                    let mut attempts = 0u32;
                    loop {
                        attempts += 1;
                        match self
                            .download_task(resource.clone(), Arc::clone(&global_limiter))
                            .await
                        {
                            Ok(()) => return Ok(attempts),
                            Err(error) if attempts >= max_attempts => {
                                self.reporter
                                    .finish_task(
                                        task_id,
                                        DownloadResult::Failed {
                                            error: error.to_string(),
                                            retryable: false,
                                        },
                                    )
                                    .await
                                    .ok();
                                return Err((error, attempts));
                            }
                            Err(_) => {
                                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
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

        let state_path = PathBuf::from(&options.save_path).join(STATE_FILE_NAME);
        if failed == 0 {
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
        } else {
            Err(format!(
                "{failed} of {total_resources} download(s) failed; progress kept in {}",
                state_path.display()
            )
            .into())
        }
    }

    async fn handle_stopped(&self, task_id: u32, task: &DownloadTask) -> Result<()> {
        task.cancel().await?;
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
        self.cancel_token.cancel();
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
        global_limiter: Arc<RateLimiter>,
    ) -> Result<()> {
        if *self.state.read().await == DownloaderState::Stopped {
            return Ok(());
        }

        let save_interval = tokio::time::Duration::from_secs(1);
        let mut last_save = tokio::time::Instant::now();

        let task_id = task_id_for_resource(&resource);
        let resolved = self.resolver.resolve(&resource).await?;

        // First request discovers metadata: size, content type, suggested filename.
        let pre_request = apply_request_auth(self.client.get(resolved.url.as_str()), &resolved);
        let pre_response = pre_request.send().await?;
        if !pre_response.status().is_success() {
            return Err(format!("HTTP error: {}", pre_response.status()).into());
        }
        let meta = DownloadMeta::from_headers(pre_response.headers());
        drop(pre_response);

        let file_path = self.generate_path(&resource, &resolved, &meta).await?;
        let options = self.get_options().await;
        let resume = options.resume_download;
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

        let mut request = self.client.get(resolved.url.as_str());
        if resume && existing_len > 0 {
            request = request.header("Range", format!("bytes={existing_len}-"));
        }
        let request = apply_request_auth(request, &resolved);
        let response = request.send().await?;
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
            return Err(format!("HTTP error: {status}").into());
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

        while let Some(chunk) = stream.next().await {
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
            global_limiter.acquire(chunk.len() as u64).await;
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
                        error: format!(
                            "Downloaded size mismatch: {} != {}",
                            final_size.len(),
                            total
                        ),
                        retryable: true,
                    },
                )
                .await?;
        }

        self.save_state().await?;

        Ok(())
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
}
