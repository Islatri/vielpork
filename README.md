# Vielpork

[中文版本](README.md) | [English Version](README_EN.md)

Vielpork 是一个小型的 Rust HTTP 文件下载库与命令行工具，提供可插拔的资源解析器
和进度/结果报告器的 `Downloader`。项目仍在开发中：下面的支持矩阵描述当前代码
真实支持的能力，也列出尚未实现的部分。

## 支持矩阵

| 领域 | 当前状态 |
| --- | --- |
| 库（`lib` feature） | 支持；不依赖 `clap`、`indicatif` 即可编译。 |
| CLI 二进制 `vielpork-cli`（`cli` feature，默认开启） | 支持。 |
| 并发下载 | 支持资源与分块并发。`DownloadOptions::concurrency` 限制同时处理的资源数量，以及共享的 HTTP 请求并发上限（元数据/正文请求、Range 探测与分块 worker）。 |
| 单文件分块 / 多连接 Range 下载 | 在已知文件大小且服务器支持 Range 时启用：`enable_range = true` 且单字节 Range 探测成功时，按 `chunk_size`（或自动：总大小 ≥ 2 MiB 时 `chunk = clamp(total / (2 × concurrency), 256 KiB..= 8 MiB)`）切块并发请求；`concurrency` 限制同时请求数；各块写到 `<name>.part` 的对应偏移，全部成功后改名。服务器忽略 Range、未知长度、`chunk_size >= total` 或存在待续传的部分文件时回退单流。 |
| 断点续传 | 需要 `enable_range = true` 且 `resume_download = true`。发送 `Range: bytes=N-`，只有服务器返回 `206` 且 `Content-Range` 与请求偏移一致时才追加；若返回 `200`，则从字节 0 重新开始并截断旧文件。 |
| 未知 `Content-Length` | 支持。`total_bytes` 报告为 `0`，最终大小取实际收到的字节数。 |
| 重试 | `max_retries` 只对可重试错误重试整个下载（HTTP 408/425/429/5xx、网络/超时/连接重置类 IO）；延迟为 `retry_base_delay_ms × 2^(attempt-1)`，上限 `retry_max_delay_ms`（默认 100 ms / 5000 ms），不可重试错误立即失败。 |
| 请求超时 | `timeout` 设置 HTTP 客户端的连接超时和读取空闲超时（秒，`0` 表示禁用）。 |
| 限速 | `rate_limit` 限制一次 `download_multi` 内所有任务共享的总字节速率；`per_connection_rate_limit` 限制单个连接。`None` 或 `0` 表示不限速。 |
| 缓冲与进度 | `buffer_size` 是文件写缓冲区字节数（最小 1）；`progress_interval` 是 `update_progress` 上报的最小间隔毫秒数（`0` 表示每个 chunk 都上报）。完成时总会补发一次最终进度。 |
| WASM 绑定 / `wasm32` 目标 | 本仓库不包含。 |
| 测试 | 离线；集成测试使用本地 TCP HTTP 夹具，不访问外部服务。 |

全新的单流下载直接把探测元数据的 `GET` 响应当作正文（只发一次请求）；续传与
Range 回退路径在需要时再发第二次 `GET`。分块下载先发一次单字节 Range 探测
（`Range: bytes=0-0`），然后每块一次 `GET`。没有使用 `HEAD`。

## 已知限制

- 分块 Range 下载不支持中途断点续传：分块传输中断后需要重新开始，失败时会
  删除 `.part` 文件。已存在的部分目标文件仍通过单流 Range 路径续传。
- Range 支持探测会多一次单字节请求。限速在网络 chunk 之间生效，因此单个很大的
  chunk 可能短暂超过 `rate_limit`。
- 暂停在网络 chunk 到来时生效；停止/取消额外每 100 ms 轮询一次。`stop()` 把
  运行中任务留在 `Paused` 以便检查点续传；`cancel_task()` 标记为 `Canceled`，
  下次 `start()` 会跳过。
- `OperationType::ChangeConcurrency`、`SetRateLimit` 是预留的报告类型，内置
  下载器目前不会发出。
- 本仓库不包含 WASM 绑定。

## 安装

```toml
[dependencies]
vielpork = "0.1.3"
```

## 快速开始

```rust,no_run
use vielpork::base::enums::DownloadResource;
use vielpork::base::structs::DownloadOptions;
use vielpork::downloader::Downloader;
use vielpork::error::Result;
use vielpork::reporters::boardcast_mpsc::ReporterBoardcastMpsc;
use vielpork::resolvers::url::UrlResolver;

#[tokio::main]
async fn main() -> Result<()> {
    let options = DownloadOptions::default()
        .with_save_path("fetch")
        .with_concurrency(2);

    let reporter = ReporterBoardcastMpsc::new(128);
    let downloader = Downloader::new(
        options,
        Box::new(UrlResolver::new()),
        Box::new(reporter),
    )?;

    downloader
        .download_multi(vec![
            DownloadResource::Url("https://example.com/".to_string()),
            DownloadResource::Url("https://example.org/".to_string()),
        ])
        .await?;

    Ok(())
}
```

`Downloader::new` 返回 `Result<Self>`：无效的代理、请求头或 TLS 配置会以错误返回，
而不是 panic。`start()` 在后台 spawn 下载任务后立即返回；上面的 `download_multi()`
会等待下载完成。`download_urls()` 与 `quick_download_multi()` 是
`download_multi()` 的便捷封装。

## `DownloadOptions` 实际生效的字段

以下字段已经接入 HTTP 客户端或下载循环：

- `save_path`、`create_dirs`
- `path_policy`（`naming`：`auto` / `custom`；`organization`：`flat` /
  `by_type` / `by_domain` / `custom`；`conflict`：`overwrite` / `rename` /
  `error`）
- `headers`、`user_agent`、`timeout`、`max_redirects`、`tls_verify`、`proxy`
- `concurrency`、`chunk_size`、`enable_range`、`max_retries`、`resume_download`
- `retry_base_delay_ms`、`retry_max_delay_ms`（`with_retry_backoff(base_ms, max_ms)`）
- `rate_limit`、`per_connection_rate_limit`、`buffer_size`、`progress_interval`

`Downloader::update_options(options)` 返回 `Result<Self>`：会重建 HTTP client
并替换后续 `download_multi` 使用的 options（任务启动时对 client 做快照，飞行中的
任务不被强制改变）；无效配置返回错误且保留原 options/client。

## 文件名与模板

`naming = "auto"` 时，文件名优先取响应 `Content-Disposition` 中的文件名，其次取
URL 路径最后一段（percent-decode 后），最后回退到随机 UUID。所有候选名都会先缩减为
单个安全的路径组件；路径分隔符以及 Windows 非法字符会被替换或去除。

`naming = "custom"` 时，`path_policy.template` 是 Handlebars 模板。可用值包括
`{{url}}`、`{{domain}}`、`{{filename}}`、`{{ext}}`、`{{size}}`、
`{{content_type}}`、`{{date}}`、`{{time}}`，以及 `{{resource_id}}`（仅
`DownloadResource::Id` 资源）。内置 helper 包括 `date_format`、`file_extension`、
`format_size`、`url_decode`、`uppercase`、`lowercase`、`filename_stem`。
`PathPolicy::max_length` 按字符数限制文件名长度。

`organization = "custom"` 会渲染 `path_policy.dir_template`；父目录跳转
（`..`）会被拒绝。

## 报告器与解析器

- `reporters::boardcast_mpsc::ReporterBoardcastMpsc`：向任意数量的订阅者广播
  `ProgressEvent`，两种 feature 组合都可用。
- `reporters::tui::TuiReporter`：基于 `indicatif` 的进度条，需要 `cli` feature。

自定义行为请实现 `vielpork::base::traits` 中的 `ProgressReporter`、
`ResultReporter` 与 `ResourceResolver`。内置 `UrlResolver` 支持
`DownloadResource::Url` 和 `DownloadResource::Resolved`。

## 示例

- `examples/boardcast_mpsc.rs` — 订阅 `ProgressEvent`，演示暂停/恢复/停止。
- `examples/tui.rs` — `TuiReporter` 进度条（需要 `cli` feature）。
- `examples/options.rs` — 分块 Range 下载、续传、限速与重试退避配置。

运行例如 `cargo run --example options`（请把占位 URL 换成实际资源）。

## 持久化状态与续传

存在时，`start()` 会读取 `save_path` 下的 `downloading.json`，并跳过记录状态为
`Completed` 或 `Canceled` 的 URL。检查点写入 `downloading.json`（格式版本 `1`；
没有 `version` 字段的旧文件按版本 `0` 接受，更高版本会被拒绝）。写入采用
「临时文件 + rename」的原子方式；`download_multi()` 全部成功后删除检查点。若某个
资源在重试后仍失败，或被全局停止 / 单任务取消中断，检查点会保留，
`download_multi()` 返回错误。

暂停/恢复（`Downloader::pause`、`resume` 以及单任务的 `pause_task`、
`resume_task`、`cancel_task`）在流式读取的数据块之间检查；等待下一个数据块时
也会通过 100ms 轮询观察停止/取消状态。全局停止把运行中任务留在可恢复的
`Paused`，检查点保留；显式 `cancel_task` 记录 `Canceled`，下次 `start()` 会跳过。

## CLI

```text
vielpork-cli <URL> [OPTIONS]
vielpork-cli download <URL> [OPTIONS]
vielpork-cli config show|get <KEY>|set <KEY> <VALUE>|reset
```

没有 scheme 的 URL 会自动补上 `https://`。命令行选项覆盖配置文件
`vielpork/config.toml`（位置由 `dirs::config_dir()` 决定），可配置键为
`download_dir`、`concurrency`、`timeout`、`max_retries`、`user_agent`。
CLI 的 `--timeout`（默认 30 秒）限制整个下载操作，同一个值也用作库内单次请求的
连接/读取超时。下载参数还包括 `--resume`、`--no-range`、`--chunk-size`、
`--rate-limit`、`--per-connection-rate-limit`、`--retry-base-delay-ms` 与
`--retry-max-delay-ms`（详见 `docs/CLI.md`）。下载失败或超时时退出码非零。

## 开发

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked
cargo check --no-default-features --features lib --locked
```

声明的最低支持 Rust 版本（MSRV）为 `1.85.0`，由 CI 验证。CI 在 push 与
pull request 上执行格式检查、带 `-D warnings` 的 Clippy、测试、仅库 feature
组合以及 MSRV job。发布到 crates.io 使用仅 `workflow_dispatch`、默认 dry-run
的手动工作流，见 [RELEASING.md](RELEASING.md) 与 `docs/release-readiness.md`。

## 许可证

MIT，详见 [LICENSE](LICENSE)。
