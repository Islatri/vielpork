# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project aims to
follow [Semantic Versioning](https://semver.org/). No new version is released by
the maintenance changes below; they are `Unreleased` until a maintainer tags one.

## [Unreleased]

### Added

- CLI download flags aligned with the library: `--resume`, `--no-range`,
  `--chunk-size`, `--rate-limit`, `--per-connection-rate-limit`,
  `--retry-base-delay-ms` and `--retry-max-delay-ms`, available on both the
  shorthand and `download` subcommand. `--resume` with `--no-range` is rejected.

### Changed

- `Downloader::new` now returns `Result<Self>` instead of panicking, and builds
  the HTTP client from `DownloadOptions` (User-Agent, connect/read-idle timeout,
  redirect limit, TLS verification, proxy, default headers).
- `DownloadOptions::max_retries` is honoured: a failed resource is retried up to
  that many times after the first attempt. `download_multi` returns an error
  when any resource still fails and keeps the checkpoint for a later resume.
- Downloaded filenames from `Content-Disposition`, URL paths and templates are
  sanitized to a single safe path component. Percent-decoding now happens
  before sanitizing, so encoded separators cannot escape `save_path`.
- The CLI default timeout is now 30 seconds (matching the README and
  `DownloadOptions::default`); `config set` rejects a zero concurrency/timeout.
- The CLI returns a non-zero exit code when a download fails or times out.
- Fresh single-stream downloads now reuse the initial metadata `GET` response as
  the body instead of issuing a second `GET`; resume/Range-fallback paths still
  request the body again when they need a Range offset.
- Retries now distinguish retryable errors (transient HTTP 408/425/429/5xx,
  network/timeout/reset I/O) from permanent ones (e.g. 404, config or parse
  errors) and use configurable exponential backoff
  (`retry_base_delay_ms`, `retry_max_delay_ms`, `with_retry_backoff`; default
  100 ms → 5000 ms cap). A downloaded-size mismatch now returns a retryable
  error so `max_retries` actually applies.
- `Downloader::update_options` now returns `Result<Self>` and rebuilds the HTTP
  client, so changes to `user_agent`, `timeout`, proxy, headers or TLS settings
  apply to later downloads; an invalid configuration leaves the old options and
  client intact.
- Merged the Dependabot version updates: `actions/checkout` v7 in CI, `dirs`
  7.0.0 and `toml` 1.2.3; the full test suite and MSRV 1.85.0 job remain green.
- `downloading.json` now carries `"version": 1`. Files without a `version` field
  are treated as legacy version `0`; newer versions are rejected.
- `DownloadOptions::rate_limit` (shared by all tasks in one `download_multi`)
  and `per_connection_rate_limit` now pace reads; `buffer_size` controls the
  file write buffer (minimum 1); `progress_interval` throttles progress
  updates (0 = every chunk) and a final update is always emitted.
- `enable_range` and `chunk_size` now drive Range-parallel downloads. A
  known-length file whose server honours a one-byte `Range: bytes=0-0` probe is
  split into concurrent Range requests (`chunk_size`, or auto for totals ≥ 2
  MiB: `clamp(total / (2 × concurrency), 256 KiB..= 8 MiB)`), written at
  offsets of `<name>.part`, validated, and atomically renamed on success.
  `enable_range = false` sends no Range requests (and disables `resume_download`);
  servers ignoring Range, unknown lengths, `chunk_size >= total`, and partial
  file resumes fall back to the single-stream path. `concurrency` now bounds
  simultaneous HTTP requests shared by resources and chunks.
- Refreshed `Cargo.lock` to the highest crate versions the declared Rust 1.85
  MSRV accepts: `reqwest 0.13.5`, `tokio 1.54.2`, `rustls 0.23.49`,
  `rustls-webpki 0.103.17`, `aws-lc-rs 1.20.0`, `aws-lc-sys 0.48.0`,
  `h2 0.4.21`, `quinn-proto 0.11.19`, `quinn-udp 0.5.16`, `serde_json 1.0.157`,
  `url 2.5.9`, `webpki-root-certs 1.0.12` and others. This clears the OSV
  advisories that matched the April 2026 lock. The `pest` family is kept at
  `2.8.6`: `pest 2.9.x` pulls `stacker`/`ar_archive_writer`, which does not
  compile on Rust 1.85 (let-chains are used before they were stable). The
  MSRV CI job guards this.
- `Downloader::new` failing on invalid headers/proxy/TLS is a compatibility
  change for callers: add `?` (or handle the error). The checkpoint version
  field and safer filename rules are also visible behaviour changes.

### Fixed

- `vielpork-cli config get <unknown>` now exits with a non-zero status instead
  of printing a notice and succeeding. CLI docs now state that `--timeout` also
  sets the library connect/read-idle timeout.
- Stop/cancel are now observed within about 100 ms even while the server is not
  sending chunks (single-stream and chunked workers); `stop()` no longer clears
  the task list, so its checkpoint remains and tasks are left `Paused` for
  resumption. An interrupted run keeps the checkpoint, returns an error and no
  longer reports "All Tasks Completed". Unused cancellation-token/handle fields
  were removed.
- A streamed response without `Content-Length` was treated as a zero-byte file
  and reported as an immediate success; unknown lengths now download the body
  and report the actual received size.
- `download_multi` failed at the end with "file not found" whenever no
  `downloading.json` existed, and reported "All Tasks Completed" even when a
  resource had failed.
- Completed/canceled URLs were never skipped when loading a checkpoint because
  the condition was always true.
- Resume could duplicate a whole body when the server ignored `Range`, and the
  `resume_download` option was ignored. Resume now appends only on a matching
  `206`/`Content-Range` and truncates/restarts on `200`.
- Downloading via `download_urls`/`download_multi` could deadlock in the `Idle`
  state (a read lock was held while transitioning state); checkpoints written
  while paused left the task stuck in `Paused` for every later chunk. State
  guards are no longer held across awaits.
- Progress math produced `NaN`/infinite values for zero elapsed time or zero
  total size and could panic in `Duration::from_secs_f64`; results are now safe
  and bounded.
- `truncate_filename` could underflow or slice inside a multi-byte character;
  it now truncates by character and preserves short extensions.
- `filename*=ISO-8859-1''...` was decoded with `ISO-8859-10` and UTF-8 decoding
  ran before percent-decoding for other encodings; extended values are now
  percent-decoded to bytes and decoded with the declared charset.
- `generate_task_id` could overflow on long URLs.
- `DownloadResource::Params(vec![])` panicked when deriving the task id.
- `ReporterBoardcastMpsc::new(0)` panicked; `send` now treats "no subscribers"
  as a no-op and closed channels terminate the forwarding task instead of
  sleeping forever.
- Checkpoints are written atomically via a temporary file and rename.
- `examples/tui.rs` and README no longer contain dead commented experiment code;
  the README quick start is a `no_run` doctest and no longer hangs for 60+
  seconds during `cargo test`.

### Removed

- Unused direct dependencies (`rand`, `tokio-stream`, `bytes`, `dotenvy`) and
  unused `reqwest` features (`json`, `charset`); `Cargo.lock` was refreshed.
- Stale design-summary documents (`docs/IMPROVEMENTS.md`,
  `docs/CLI_DEVELOPMENT.md`, `docs/CONFIG_FEATURES.md`) that made unverified
  claims; `docs/CLI.md` is the concise accurate replacement.
- Network-dependent "tests" that hit google/bing/baidu and asserted nothing;
  replaced by offline local-TCP integration tests.

### Added

- Offline integration suite for plain downloads, unknown length, content
  disposition sanitizing, URL percent decoding, resume/Range/`200` fallback,
  overwrite when resume is disabled, retries, the `Idle`-state regression,
  empty downloads, zero concurrency and checkpoint filtering.
- Unit tests for progress edge cases, Content-Disposition variants, filename
  sanitizing/truncation, state format versioning, mpsc reporter lifecycle and
  task id shapes.
- CI workflow (fmt, Clippy `-D warnings`, tests, library-only feature set, MSRV
  1.85.0), Dependabot config, issue/PR templates, `AGENTS.md`, `CONTRIBUTING.md`
  and a rewritten `SECURITY.md`.
- Manual crates.io release automation: `workflow_dispatch`-only
  `.github/workflows/publish.yml` (dry-run default, protected `release`
  environment, OIDC Trusted Publishing, idempotent publish/finalize),
  `scripts/release-*.mjs` / `scripts/trigger-release.mjs`, `RELEASING.md`, and
  `docs/release-readiness.md`.

### Docs

- Refreshed the README support matrix (shared concurrency limit, probe-response
  reuse), added explicit known-limitations sections and example listings, and
  added `examples/options.rs`. Recorded the 2026-12-20 follow-up status in the
  maintenance and release-readiness snapshots without changing the deferred
  release state.

### Tests

- Extended the shared offline TCP fixture with request recording, byte-range
  response helpers and a concurrent-handler high-water mark; added a chunked
  download test that asserts recorded Range coverage and `concurrency = 2`.

### Known limitations

- Range-parallel downloads are not resumable mid-file: an interrupted chunked
  download restarts from scratch, and Range support costs one extra one-byte
  probe request. A partially existing file resumes through the single-stream
  path.
- `rate_limit` / `per_connection_rate_limit` are checked between network
  chunks, so a very large chunk can exceed the configured rate briefly.
- Fresh single-stream downloads reuse the metadata response; resume,
  Range-fallback and chunked paths may issue additional requests (chunked
  downloads add a one-byte Range probe plus one GET per chunk).
- There are no WASM bindings and no npm package; only crates.io is published.
- `chrono 0.4.x` is reported as unmaintained by RustSec advisory
  `RUSTSEC-2026-0543`; there is no fixed release in the 0.4 line. Replacing
  `chrono::DateTime<Utc>` in the public API is a follow-up breaking change.
- The GitHub Actions workflow has run on GitHub (PR checks and the final master
  run succeeded with zero annotations); see the maintenance record.

## [0.1.3] - 2026-04-08

- Previous release: CLI, docs and configuration (repository state before this
  maintenance pass).
