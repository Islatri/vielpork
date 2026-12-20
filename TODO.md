# TODO

最后更新：2026-12-20

> 状态：`[ ]` 待办 / `[~]` 进行中 / `[x]` 已完成并验证 / `[!]` 阻塞、暂缓或待确认

当前方向：**暂不发布新版本，优先把库的功能补齐、行为做扎实**。发布流水线已经
配置好（PR #18/#19，Issue #17），下一版本与 crates.io Trusted Publisher 等发布
事项暂缓，不作为当前迭代的前置条件。

## 进行中

（当前没有进行中的条目；每轮开始把选中的待办改为 `[~]`，完成后移到“已完成”。）

## 待办

（当前没有未完成的待办条目；发布相关见下方暂缓项。）

## 暂缓 / 待确认

- [!] **发布（Issue #17）**：下一版本号尚未由维护者确认；crates.io Trusted
  Publisher 还需在 crates.io 网页配置。发布工作流与 dry-run smoke test 已就绪
  （`RELEASING.md`、`docs/release-readiness.md`），等决定发版时再继续，不阻塞
  当前功能迭代。
- [!] **WASM / npm 发布**：本仓库没有 WASM/npm 包，不在当前范围。

## 已完成

- [x] **P3-2 测试夹具增强**（GitHub #35）
  - 证据：TestServer 记录全部已解析请求（`requests()`/`request_count()`），新增
    共享 `parse_byte_range`/`ranged_response`（RFC 单 Range 206/416）并替换
    集成/CLI 测试中的重复实现；新增 `max_concurrent_handlers()` 高水位。
    新测试 `chunked_download_records_ranges_and_respects_concurrency` 断言
    Range 探测存在、4 个 chunk range 覆盖完整文件、concurrency=2 时 handler
    并发高水位恰为 2。仍有 `.with_stream_delay` 慢流与多线程连接能力。
    WSL Rust 1.85.0：fmt、Clippy 通过；`cargo test --all-features --locked` 79 passed
    （34 lib + 7 bin + 6 CLI + 30 集成 + 2 doctest）；lib-only feature 测试通过。

- [x] **P3-1 文档、示例与支持矩阵同步**（GitHub #34）
  - 证据：README 中英文支持矩阵把并发改为“资源+分块共享 HTTP 请求上限”，
    新增 Known limitations / 已知限制与 Examples / 示例列表；新增
    `examples/options.rs`（分块/续传/限速/退避）并加入 README；更新
    docs/maintenance-2026-12-revival.md 的 2026-12-20 follow-up 记录与
    docs/release-readiness.md 的发布暂缓状态说明；CHANGELOG 修正过时的探测
    GET 限制并增加 Docs/Tests 条目。WSL：`cargo test --doc --all-features
    --locked` 通过（2 doctests）；`cargo check --examples --all-features` 通过；
    fmt、Clippy、全量测试 79 passed、lib-only 测试通过。

- [x] **P2-4 CLI 使用体验与功能完善**（GitHub #32）
  - 证据：新增 `--resume`、`--no-range`、`--chunk-size`、`--rate-limit`、
    `--per-connection-rate-limit`、`--retry-base-delay-ms`、`--retry-max-delay-ms`
    （顶层与 `download` 子命令均可用）；`DownloadInput`/`DownloadConfig`
    结构合并参数并映射到 `DownloadOptions`；拒绝 `--resume --no-range` 组合；
    `config get` 未知 key 返回非零退出码；修正 docs/CLI.md 与 README 的 timeout
    语义说明；新增 4 个 CLI 子进程测试（帮助列出新选项、--resume 发送 Range
    并追加、未知 config key 非零、互斥参数在联网前报错）。
    WSL Rust 1.85.0：fmt、Clippy 通过；`cargo test --all-features --locked` 78 passed
    （34 lib + 7 bin + 6 CLI + 29 集成 + 2 doctest）。CHANGELOG 同步。

- [x] **P2-3 任务/状态可观测性与 `update_options` 生效时机**（GitHub #30）
  - 证据：提取 `build_http_client`；`Downloader` 持有 `Arc<RwLock<reqwest::Client>>`；
    `update_options` 返回 `Result<Self>`，先重建 client 成功后同时替换 options/client，
    失败保持原状；每个 download_task 启动时快照 client（chunked plan 也使用快照）。
    `DownloadProgress` 字段、`get_tasks`/`get_downloading_tasks` 语义、预留
    `OperationType` 已加文档；新增测试
    `update_options_rebuilds_client_and_applies_new_user_agent`、
    `update_options_rejects_invalid_proxy_and_preserves_previous_options`、
    `task_queries_report_completed_and_downloading_states`。
    WSL Rust 1.85.0：fmt、Clippy 通过；`cargo test --all-features --locked` 74 passed
    （34 lib + 7 bin + 2 CLI + 29 集成 + 2 doctest）。README/CHANGELOG 同步。

- [x] **P2-2 重试策略完善**（GitHub #28）
  - 证据：`Error` 增加 `is_retryable`/`http_status`/`retryable` 分类；5xx 与瞬时
    网络/IO 可重试，404/解析/配置等立即失败；`DownloadOptions` 新增
    `retry_base_delay_ms`/`retry_max_delay_ms` 与 `with_retry_backoff`；退避
    纯函数 `retry_delay` 有指数/上限单测；集成测试
    `non_retryable_http_status_fails_without_retrying`（404 只请求 1 次，Finish
    retryable=false）与 `retry_backoff_is_exponential_and_capped`（60→80ms 上限、
    3 次请求后成功）；大小不匹配返回可重试 Err。WSL Rust 1.85.0：fmt、Clippy 通过；
    `cargo test --all-features --locked` 71 passed（34 lib + 7 bin + 2 CLI + 26 集成 + 2 doctest）。
    README/CHANGELOG 同步。

- [x] **P2-1 消除每个资源的重复探测 GET**（GitHub #26）
  - 证据：普通单流新下载复用探测响应当正文，`fresh_single_stream_download_reuses_metadata_response`
    断言请求计数为 1；重试测试改为 2 次失败 + 1 次成功；续传/分块/未知长度/
    限速/生命周期测试全部通过。WSL Rust 1.85.0：fmt、Clippy 通过；
    `cargo test --all-features --locked` 68 passed（33 lib + 7 bin + 2 CLI +
    24 集成 + 2 doctest）。README/CHANGELOG 已同步。

- [x] **P1-3 暂停、取消、停止与检查点生命周期**（GitHub #24）
  - 证据：`stop()` 不再清空 tasks；全局 stop 把任务留在可恢复 `Paused`，
    `cancel_task` 保持 `Canceled`；`download_multi` 在 stopped/canceled 时保留
    checkpoint、返回 `Err`、不再报告 All Tasks Completed；单流/分块等待
    `stream.next()` 时以 100 ms tick 检查停止/取消；移除未使用的
    `cancel_token`/`handle`。
  - 测试：`stop_is_responsive_during_slow_stream_and_keeps_resumable_checkpoint`、
    `cancel_task_is_responsive_during_slow_stream_and_keeps_checkpoint`、
    `pause_task_and_resume_task_complete_a_slow_download`（配合多线程
    TestServer 与慢速分块 body 夹具）。
  - WSL Rust 1.85.0：fmt、Clippy `-D warnings` 通过；`cargo test
    --all-features --locked` 67 passed（33 lib + 7 bin + 2 CLI + 23 集成 + 2 doctest）。

- [x] **P1-2 实现基于 HTTP Range 的并行分块下载**（GitHub #22）
  - 证据：WSL Rust 1.85.0 下 fmt、Clippy `-D warnings` 通过；`cargo test
    --all-features --locked` 通过（lib 33 + bin 7 + CLI 2 + 集成 20 + doctest 2）。
    新测试：`chunk_size_auto_rule_and_explicit_values`、`chunk_ranges_cover_the_whole_file_without_gaps`、
    `chunked_download_uses_multiple_range_requests_and_matches_body`、
    `chunked_download_falls_back_to_single_stream_when_range_is_ignored`、
    `disabling_range_skips_all_range_requests_and_ignores_resume`、
    `failed_chunked_download_removes_partial_part_file`。README/CHANGELOG/字段
    文档已同步。非目标：分块中间进度断点续传（见已知限制）。

- [x] **P1-1 让已声明但未生效的流量 / IO 选项真正工作**（GitHub #20）
  - 证据：共享 leaky-bucket 限速器（纯函数单测 `rate_limit_schedule_*`）；
    集成测试 `rate_limit_throttles_download_but_keeps_content`、
    `per_connection_rate_limit_throttles_download_but_keeps_content`、
    `tiny_buffer_size_still_writes_the_complete_file`、
    `large_progress_interval_throttles_updates_and_still_emits_final_progress`
    均通过。WSL Rust 1.85.0：fmt、Clippy `-D warnings` 通过；`cargo test
    --all-features --locked` 58 passed（31 lib + 7 bin + 2 CLI + 16 集成 + 2 doctest）。
    README 支持矩阵、`DownloadOptions` 字段注释与 CHANGELOG 已同步。

- [x] 2026-12-19 维护基线、正确性/安全修复、离线测试、CI/MSRV、文档与 Agent
  基础设施、依赖告警清理、发布自动化与首次 dry-run。证据见
  `docs/maintenance-2026-12-revival.md`、`docs/release-readiness.md`，
  GitHub Issue #1–#8（全部关闭）、PR #9/#10/#11/#16/#18/#19。
