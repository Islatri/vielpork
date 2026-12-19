use super::algorithms::parse_content_disposition;
use super::enums::{AuthMethod, FileChecksum};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    /// 已写入（或续传/分块已完成）的字节总数。
    pub bytes_downloaded: u64,
    /// 预期总字节数；未知长度为 0（此时 `progress_percentage` 恒为 0）。
    pub total_bytes: u64,
    /// 本次尝试开始以来的平均速率（字节/秒）；无法计算时为 0。
    pub rate: f64,
    /// 预计剩余时间；已完成或无法估算时为 0。
    pub remaining_time: std::time::Duration,
    /// 0..=100 的进度百分比；未知总量时为 0。
    pub progress_percentage: f64,
}

// pub struct DownloadProgress {
//     /// 已下载字节数
//     pub bytes_downloaded: u64,
//     /// 总字节数（可能未知）
//     pub total_bytes: Option<u64>,
//     /// 实时下载速率（字节/秒）
//     pub current_rate: f64,
//     /// 平均下载速率（字节/秒）
//     pub average_rate: f64,
//     /// 已用时间
//     pub elapsed_time: std::time::Duration,
//     /// 预估剩余时间（当总大小未知时为None）
//     pub remaining_time: Option<std::time::Duration>,
//     /// 下载进度百分比（0.0-100.0）
//     pub progress_percentage: Option<f64>,
// }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadOptions {
    // 基础配置
    /// 保存路径（目录或完整文件路径）
    pub save_path: String,
    /// 是否自动创建目录
    pub create_dirs: bool,
    /// 文件名策略
    pub path_policy: PathPolicy,

    // 网络配置
    /// 自定义HTTP头
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// 用户代理
    pub user_agent: Option<String>,
    /// 连接超时与读取空闲超时（秒；0 表示禁用）
    pub timeout: u64,
    /// 最大重定向次数
    pub max_redirects: u32,
    /// 是否验证TLS证书
    pub tls_verify: bool,

    // 并发控制
    /// 最大并发连接数
    pub concurrency: u32,
    /// 分块并行下载的每块字节数。`None` 或 `0` 使用自动规则：已知大小不足
    /// 2 MiB 时不分块；否则按并发数估算并限制在 256 KiB..=8 MiB。
    /// 显式值不小于文件总大小时回退单流。
    pub chunk_size: Option<u64>,
    /// 是否允许 Range 请求（并行分块与断点续传都需要）。`false` 时不发送任何
    /// Range 请求，`resume_download` 也随之失效。
    pub enable_range: bool,

    // 流量控制
    /// 全局速率限制（字节/秒）。同一次 `download_multi` 的所有任务共享；
    /// `None` 或 `0` 表示不限速。
    pub rate_limit: Option<u64>,
    /// 每个连接的速率限制（字节/秒）。`None` 或 `0` 表示不限速。
    pub per_connection_rate_limit: Option<u64>,

    // 高级功能
    /// 失败后重试整个下载流程的最大次数
    pub max_retries: u32,
    /// 重试退避的起始间隔（毫秒）；第 n 次重试等待 base × 2^(n-1)
    pub retry_base_delay_ms: u64,
    /// 单次重试退避的最大间隔（毫秒）
    pub retry_max_delay_ms: u64,
    /// 代理设置（支持http/https/socks5）
    pub proxy: Option<String>,
    /// 是否启用断点续传
    pub resume_download: bool,
    /// 下载写入的缓冲区大小（字节），最小按 1 处理。
    pub buffer_size: usize,
    /// 进度上报的最小间隔（毫秒）。`0` 表示每个 chunk 都上报；
    /// 下载完成时总会补发一次最终进度。
    pub progress_interval: u64,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            save_path: "downloads".to_string(),
            create_dirs: true,
            path_policy: PathPolicy::default(),
            headers: Vec::new(),
            user_agent: Some("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.0.0 Safari/537.36".into()),
            timeout: 30,
            max_redirects: 5,
            tls_verify: true,
            concurrency: 4,
            chunk_size: None,
            enable_range: true,
            rate_limit: None,
            per_connection_rate_limit: None,
            max_retries: 3,
            retry_base_delay_ms: 100,
            retry_max_delay_ms: 5_000,
            proxy: None,
            resume_download: false,
            buffer_size: 8192,  // 8KB
            progress_interval: 500,
        }
    }
}

// Builder实现（示例部分方法）
impl DownloadOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_path_policy(mut self, policy: PathPolicy) -> Self {
        self.path_policy = policy;
        self
    }

    pub fn with_save_path(mut self, path: impl Into<String>) -> Self {
        self.save_path = path.into();
        self
    }

    pub fn with_concurrency(mut self, n: u32) -> Self {
        self.concurrency = n;
        self
    }

    pub fn with_header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((key.into(), value.into()));
        self
    }

    pub fn with_proxy(mut self, proxy: impl Into<String>) -> Self {
        self.proxy = Some(proxy.into());
        self
    }

    pub fn with_rate_limit(mut self, limit: u64) -> Self {
        self.rate_limit = Some(limit);
        self
    }

    pub fn with_per_connection_rate_limit(mut self, limit: u64) -> Self {
        self.per_connection_rate_limit = Some(limit);
        self
    }

    pub fn with_resume_download(mut self, resume: bool) -> Self {
        self.resume_download = resume;
        self
    }

    pub fn with_retry_backoff(mut self, base_ms: u64, max_ms: u64) -> Self {
        self.retry_base_delay_ms = base_ms;
        self.retry_max_delay_ms = max_ms;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadMeta {
    /// 从Content-Type头获取的MIME类型
    pub content_type: Option<String>,

    /// 服务器返回的ETag（用于缓存验证）
    pub etag: Option<String>,

    /// 最后修改时间（Last-Modified头）
    pub last_modified: Option<String>,

    /// 通过Content-Length获取的预期大小
    pub expected_size: Option<u64>,

    /// 从Content-Disposition解析的文件名
    pub suggested_filename: Option<String>,

    /// 下载开始时间戳
    pub download_start: Option<DateTime<Utc>>,

    /// 文件校验信息（可后续填充）
    pub checksum: Option<FileChecksum>,
}
impl DownloadMeta {
    /// 从HTTP响应头生成元数据
    pub fn from_headers(headers: &reqwest::header::HeaderMap) -> Self {
        let content_type = headers
            .get("Content-Type")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let etag = headers
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let last_modified = headers
            .get("Last-Modified")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let content_length = headers
            .get("Content-Length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse().ok());

        let suggested_filename = headers
            .get("Content-Disposition")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_disposition);

        Self {
            content_type,
            etag,
            last_modified,
            expected_size: content_length,
            suggested_filename,
            download_start: Some(Utc::now()),
            checksum: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedResource {
    pub id: u32,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub auth: Option<AuthMethod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathPolicy {
    /// 命名策略：auto | custom
    pub naming: String,

    /// 自定义命名模板（Handlebars 语法，例如 `{{date}}/{{filename}}`）
    /// 可用变量：`{{url}}`、`{{domain}}`、`{{filename}}`、`{{ext}}`、
    /// `{{size}}`、`{{content_type}}`、`{{date}}`、`{{time}}`、`{{resource_id}}`
    pub template: Option<String>,

    /// 目录组织结构：flat | by_type | by_domain | custom
    pub organization: String,

    /// 自定义目录结构模板
    pub dir_template: Option<String>,

    /// 冲突解决策略：overwrite | rename | error
    pub conflict: String,

    /// 自动清理非法字符
    pub sanitize: bool,

    /// 最大文件名长度
    pub max_length: Option<usize>,
}

impl Default for PathPolicy {
    fn default() -> Self {
        Self {
            naming: "auto".to_string(),
            template: None,
            organization: "flat".to_string(),
            dir_template: None,
            conflict: "overwrite".to_string(),
            sanitize: true,
            max_length: None,
        }
    }
}

impl PathPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_naming(mut self, naming: impl Into<String>) -> Self {
        self.naming = naming.into();
        self
    }

    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = Some(template.into());
        self
    }

    pub fn with_organization(mut self, organization: impl Into<String>) -> Self {
        self.organization = organization.into();
        self
    }

    pub fn with_dir_template(mut self, dir_template: impl Into<String>) -> Self {
        self.dir_template = Some(dir_template.into());
        self
    }

    pub fn with_conflict(mut self, conflict: impl Into<String>) -> Self {
        self.conflict = conflict.into();
        self
    }

    pub fn with_sanitize(mut self, sanitize: bool) -> Self {
        self.sanitize = sanitize;
        self
    }
}
