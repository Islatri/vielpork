# AGENTS.md

Guidance for agents and contributors working on vielpork.

## Layout

- `src/downloader.rs` — `Downloader`, per-resource download loop, retries, checkpointing.
- `src/task.rs` — `DownloadTask` state and the versioned `PersistentState` format.
- `src/base/algorithms.rs` — pure helpers: progress math, filename sanitizing, Content-Disposition parsing, task IDs.
- `src/base/{structs,enums,traits}.rs` — public data types and extension traits.
- `src/reporters/` — `TuiReporter` (`cli` feature) and `ReporterBoardcastMpsc`.
- `src/resolvers/url.rs` — URL resolver.
- `src/template.rs` — Handlebars rendering for custom filenames/directories.
- `src/config.rs`, `src/main.rs` — CLI config and commands (CLI binary requires the `cli` feature).
- `tests/` — offline integration tests; `tests/common/mod.rs` is a local TCP HTTP fixture.

## Invariants to preserve

- Never turn untrusted data (URL path segments, `Content-Disposition`, templates)
  into a path without reducing it to one safe component. `..` must never escape
  `save_path`; percent-decoding happens before sanitizing. Keep the traversal
  tests in `tests/download_integration.rs` and `src/base/algorithms.rs`.
- `downloading.json` is a versioned format. Writers set `version = 1`
  (`CURRENT_STATE_VERSION`); readers accept missing `version` as legacy `0` and
  reject newer versions. Keep the round-trip, legacy and future-version tests in
  `src/task.rs`. Checkpoints are written via temp file + rename.
- A response without `Content-Length` is not a zero-byte file. Do not report
  success before reading the body; accept the actual received size for unknown
  lengths.
- Resume must append only after a `206` whose `Content-Range` starts at the
  requested offset. A `200` reply means "start over": truncate and write from
  byte 0. `resume_download = false` must never send `Range` and must overwrite.
- `Downloader::new` returns `Result<Self>`; keep fallible configuration as an
  error rather than adding `unwrap`/`expect` on user input. Public helpers must
  not panic on empty vectors, long URLs, zero totals or multi-byte filenames.
- Do not hold a `RwLock` read guard across an `.await` that later takes the same
  lock's write guard. Copy `DownloaderState`/`TaskState` (they are `Copy`) out of
  the lock before matching; the lifecycle tests catch the old deadlocks.
- `download_multi` returns `Err` if any resource fails after retries, keeps the
  checkpoint in that case, and removes it only after full success (ignoring
  `NotFound`). Tests must stay offline: use the local fixture, never external
  URLs or real credentials.

## Commands

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked
cargo test --no-default-features --features lib --locked
```

CI runs these plus an MSRV (`1.85.0`) job. Do not weaken the commands, add
global `-A` lint allows, or skip tests. The CLI binary and the `tui` example
require the `cli` feature; they are declared with `required-features`.
Keep the `pest` family on 2.8.x while the MSRV is 1.85: pest 2.9 pulls
`stacker`/`ar_archive_writer`, which needs newer let-chain support.

## Generated and private files

Do not commit `target/`, `fetch/`, downloaded files, `downloading.json`,
tokens, `.env`, or local snapshots. Tests create unique temp directories and
clean them up. Checkpoint fixtures are synthetic.

## Docs and delivery

README support matrix, `docs/CLI.md`, and the code must agree. If a field is
reserved but not implemented, say so. Use conventional commits and keep
behaviour changes documented in `CHANGELOG.md`. When GitHub access is available,
use the issue/PR templates; without it, report what was and was not verified.
