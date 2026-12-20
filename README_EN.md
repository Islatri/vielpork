# Vielpork

[中文版本](README.md) | [English Version](README_EN.md)

Vielpork is a small Rust HTTP file downloader library and CLI. It exposes a
`Downloader` with pluggable resource resolvers and progress/result reporters.
It is work in progress: the support matrix below describes what the current
code actually does, including the parts that are not implemented yet.

## Support matrix

| Area | Current status |
| --- | --- |
| Library (`lib` feature) | Supported. Compiles without `clap` or `indicatif`. |
| CLI binary `vielpork-cli` (`cli` feature, enabled by default) | Supported. |
| Concurrent downloads | Supported across resources and chunks. `DownloadOptions::concurrency` bounds simultaneous resources and the shared HTTP request limit (metadata/body requests, Range probes and chunk workers). |
| Chunked / range-parallel download of one file | Supported when `enable_range = true` (default), the size is known, and the server honours a one-byte Range probe: the file is split into Range chunks using `chunk_size` (or auto: total ≥ 2 MiB, chunk = clamp(total / (2 × concurrency), 256 KiB..= 8 MiB)). `concurrency` bounds simultaneous requests; chunks are written at offsets of `<name>.part` and renamed on success. Servers that ignore Range, unknown lengths, `chunk_size >= total`, or partial-file resume fall back to the single-stream path. |
| Resume | Requires `enable_range = true` and `resume_download = true`. Sends `Range: bytes=N-`, appends only when the server returns `206` with a matching `Content-Range`; a `200` reply restarts from byte zero and truncates the old file. |
| Unknown `Content-Length` | Supported. `total_bytes` is reported as `0` and the final size is the number of bytes actually received. |
| Retries | `max_retries` retries a failed resource only for retryable errors (HTTP 408/425/429/5xx, network/timeout/reset IO). Delays are `retry_base_delay_ms × 2^(attempt-1)` capped at `retry_max_delay_ms` (defaults 100 ms / 5000 ms); non-retryable errors fail immediately. |
| Request timeouts | `timeout` sets the HTTP client's connect and read-idle timeout in seconds (`0` disables it). |
| Rate limits | `rate_limit` caps the total byte rate shared by one `download_multi` call; `per_connection_rate_limit` caps each stream. `None` or `0` means unlimited. |
| Buffer and progress tuning | `buffer_size` is the write-buffer capacity in bytes (minimum 1); `progress_interval` throttles `update_progress` calls in milliseconds (`0` = every chunk). A final progress update is always emitted. |
| WASM bindings / `wasm32` target | Not present in this repository. |
| Tests | Offline; the integration tests use a local TCP HTTP fixture and do not call external services. |

Fresh single-stream downloads use the metadata `GET` response itself as the
body (one request). Resume and Range-fallback paths issue a second `GET` when
needed. Range-parallel downloads make a one-byte Range probe
(`Range: bytes=0-0`) and then one `GET` per chunk. `HEAD` is not used.

## Known limitations

- Range-parallel downloads are not resumable mid-file: an interrupted chunked
  transfer restarts from scratch and its `.part` file is removed on failure.
  A partially existing target file still resumes through the single-stream
  Range path.
- Range support costs an extra one-byte probe request. A very large network
  chunk can briefly exceed `rate_limit` because pacing happens between chunks.
- Pause handling is checked when a chunk arrives; stop/cancel are additionally
  polled every 100 ms. `stop()` leaves active tasks `Paused` so a checkpoint
  can resume; `cancel_task()` marks a task `Canceled`, which `start()` skips.
- `OperationType::ChangeConcurrency` and `SetRateLimit` are reserved report
  variants and are not emitted by the built-in downloader.
- WASM bindings are not present in this repository.

## Installation

```toml
[dependencies]
vielpork = "0.1.3"
```

## Quick Start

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

`Downloader::new` returns `Result<Self>` because invalid proxy, header or TLS
configuration is reported as an error instead of panicking. `start()` spawns
the download work in the background and returns immediately;
`download_multi()` (used above) awaits completion. `download_urls()` and
`quick_download_multi()` are convenience wrappers around `download_multi()`.

## What `DownloadOptions` controls

The following fields are wired into the HTTP client or download loop:

- `save_path`, `create_dirs`
- `path_policy` (`naming`: `auto` / `custom`; `organization`: `flat` /
  `by_type` / `by_domain` / `custom`; `conflict`: `overwrite` / `rename` /
  `error`)
- `headers`, `user_agent`, `timeout`, `max_redirects`, `tls_verify`, `proxy`
- `concurrency`, `chunk_size`, `enable_range`, `max_retries`, `resume_download`
- `retry_base_delay_ms`, `retry_max_delay_ms` (`with_retry_backoff(base_ms, max_ms)`)
- `rate_limit`, `per_connection_rate_limit`, `buffer_size`, `progress_interval`

`Downloader::update_options(options)` returns `Result<Self>`: it rebuilds the
HTTP client and replaces stored options for subsequent `download_multi` calls
(each task snapshots the client when it starts). Invalid configuration returns
an error and leaves the previous options and client unchanged.

## Filenames and templates

For `naming = "auto"`, the filename is chosen from the response
`Content-Disposition` filename when present, otherwise from the last URL path
segment (percent-decoded), otherwise from a random UUID. Every candidate is
reduced to a single safe path component before use; separators and characters
that are invalid on Windows are replaced or stripped.

For `naming = "custom"`, `path_policy.template` is a Handlebars template.
Available values are `{{url}}`, `{{domain}}`, `{{filename}}`, `{{ext}}`,
`{{size}}`, `{{content_type}}`, `{{date}}`, `{{time}}`, and `{{resource_id}}`
(for `DownloadResource::Id`). Built-in helpers include `date_format`,
`file_extension`, `format_size`, `url_decode`, `uppercase`, `lowercase`, and
`filename_stem`. `PathPolicy::max_length` limits the filename length in
characters.

`organization = "custom"` renders `path_policy.dir_template`; parent-directory
components are rejected.

## Reporters and resolvers

- `reporters::boardcast_mpsc::ReporterBoardcastMpsc`: broadcasts `ProgressEvent`
  values to any number of subscribers. It is available in both feature sets.
- `reporters::tui::TuiReporter`: `indicatif` progress bars, available with the
  `cli` feature.

Implement `ProgressReporter`, `ResultReporter`, and `ResourceResolver` from
`vielpork::base::traits` for custom behaviour. The built-in `UrlResolver`
supports `DownloadResource::Url` and `DownloadResource::Resolved`.

## Examples

- `examples/boardcast_mpsc.rs` — subscribe to `ProgressEvent`s and pause/resume/stop.
- `examples/tui.rs` — `TuiReporter` progress bars (requires the `cli` feature).
- `examples/options.rs` — chunked Range downloads, resume, rate limits and retry
  backoff configuration.

Run one with `cargo run --example options` (replace the placeholder URL with
the resource you want to download).

## Persistent state and resume

`start()` reads `downloading.json` from `save_path` when it exists and skips
URLs whose recorded state is `Completed` or `Canceled`. Checkpoints are written
to `downloading.json` (format version `1`; files without a `version` field are
accepted as legacy version `0`, newer versions are rejected). Checkpoints are
written atomically (temporary file plus rename) and removed after a fully
successful `download_multi()` run. When any resource fails after its retries,
or the run is interrupted by a global stop / canceled task, the checkpoint file
is kept and `download_multi()` returns an error.

Pause/resume (`Downloader::pause`, `resume`, and the per-task `pause_task`,
`resume_task`, `cancel_task`) is checked between streamed chunks, and
stop/cancel are also observed while waiting for the next chunk (100 ms polling).
A global stop leaves active tasks `Paused` so the checkpoint stays resumable;
an explicit `cancel_task` records `Canceled` and is skipped by the next `start()`.

## CLI

```text
vielpork-cli <URL> [OPTIONS]
vielpork-cli download <URL> [OPTIONS]
vielpork-cli config show|get <KEY>|set <KEY> <VALUE>|reset
```

A URL without a scheme gets `https://` prepended. Options override the config
file `vielpork/config.toml` (location from `dirs::config_dir()`), whose keys are
`download_dir`, `concurrency`, `timeout`, `max_retries`, and `user_agent`.
The CLI `--timeout` (default 30 seconds) bounds the whole download operation;
the same value is also used as the library's per-request connect/read-idle
timeout. Download flags also include `--resume`, `--no-range`, `--chunk-size`,
`--rate-limit`, `--per-connection-rate-limit`, `--retry-base-delay-ms` and
`--retry-max-delay-ms` (see `docs/CLI.md`). The process exits with a non-zero
status when a download fails or times out.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked
cargo check --no-default-features --features lib --locked
```

The declared minimum supported Rust version is `1.85.0` and is checked by CI.
CI runs format, Clippy with `-D warnings`, tests, the library-only feature set,
and the MSRV job on pushes and pull requests. Publishing to crates.io is a
manual, dry-run-first workflow (`workflow_dispatch` only); see
[RELEASING.md](RELEASING.md) and `docs/release-readiness.md`.

## License

MIT. See [LICENSE](LICENSE).
