# Maintenance record — 2026-12 revival

Local maintenance pass on `master` at `719014b` (vielpork 0.1.3, last commit
2026-04-08). GitHub CLI was installed but unauthenticated (`gh auth status`:
not logged into any host; `git credential fill` returned no credential), so no
remote Issue/PR was created, nothing was pushed and no remote CI ran. The work
packages below are the local tracking substitute; they are not GitHub issues.

## Baseline evidence (before changes)

| Check | Result |
| --- | --- |
| `git status --short --branch` | clean `master...origin/master` |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --all-targets --all-features --locked -- -D warnings` | fail: `clippy::needless_late_init` in `src/downloader.rs` |
| `cargo test --lib --bins --all-features --locked` | 15 lib tests: 14 passed, 1 failed — `config::tests::test_default_config` expected timeout 30, default was 300 |
| `cargo test --doc` | ran >90 s; `README_EN.md` doctest started real downloads and never exited (infinite loop) |
| network tests | `test_download_single/multi/control` fetched google/bing/baidu, asserted nothing, used `fetch/` |
| CI / community | no `.github/`, no workflows, no AGENTS/CONTRIBUTING, SECURITY was untouched template text |
| docs | README claimed chunked multi-connection "high performance", API examples did not match; three design-summary docs made unverified claims |
| dependency audit (OSV, 2026-12-19) | 35 advisories across 12 locked crates (anyhow, chrono, h2, quinn-proto, quinn-udp, rand, rustls, rustls-webpki, serde_json, tokio, url, webpki-root-certs) |

Dependabot alerts could not be queried without GitHub authentication; the OSV
`querybatch` API was used as the offline-reproducible substitute
(`251` crates after the update, see below).

## Work packages and resolution

| ID | Theme | Key changes | Verification |
| --- | --- | --- | --- |
| WP-01 | Download lifecycle and state correctness | skip completed/canceled records; missing checkpoint file no longer errors; unknown `Content-Length` downloads instead of immediate fake success; resume only appends on matching `206`; `200` truncates and restarts; `resume_download=false` overwrites; retries implemented; `download_multi` errors and keeps checkpoints on failure; no lock guards held across awaits (Idle deadlock, Paused loop); atomic versioned checkpoint | `tests/download_integration.rs` (12 tests), `src/task.rs` (4 tests) |
| WP-02 | Input robustness / path safety | sanitize `Content-Disposition`/URL/template names to one component; decode before sanitize; reject `..` directories; fix `filename*` charset handling (percent-decode to bytes, windows-1252 for ISO-8859-1); safe char-based truncation; safe progress math; overflow-safe task id; empty `Params` no longer panics | algorithm unit tests + traversal/decoded-name integration tests |
| WP-03 | Offline test baseline | removed 3 network tests; added local TCP HTTP fixture and TestReporter; CLI tests cover success and non-zero exit; doctests are `no_run`/compile-only | `cargo test --all-features --locked` |
| WP-04 | CLI / config correctness | default timeout 300 → 30 (matches docs/tests/`DownloadOptions`); reject zero concurrency/timeout; propagate download failure/timeout to a non-zero exit; URL scheme handling; updated examples | `tests/cli.rs` (2), config unit tests |
| WP-05 | Dependency audit | `Cargo.lock` refreshed offline/online to Rust-1.85-compatible latest: reqwest 0.13.5, tokio 1.54.2, rustls 0.23.49, rustls-webpki 0.103.17, aws-lc-rs 1.20.0, h2 0.4.21, quinn-proto 0.11.19, serde_json 1.0.157, url 2.5.9, webpki-root-certs 1.0.12; `pest` family held at 2.8.6 because pest 2.9 pulls stacker/ar_archive_writer which needs Rust >1.85; unused direct deps (`rand`, `tokio-stream`, `bytes`, `dotenvy`) and unused reqwest features (`json`, `charset`) removed | OSV re-query: **1** advisory — `chrono@0.4.46 RUSTSEC-2026-0543` (unmaintained, no fixed version); all Rust 1.85 gates below |
| WP-06 | CI / supply-chain config | `.github/workflows/ci.yml`: fmt, clippy `-D warnings`, all-feature tests, library-only tests, MSRV 1.85.0 check+test; read-only permissions; concurrency; `workflow_dispatch`; Dependabot config; issue/PR templates | YAML added and reviewed; **not executed on GitHub** |
| WP-07 | Truthful docs | rewrote README (zh/en) around a support matrix and limitations; accurate API example; fixed `PathPolicy` doc comments; replaced three stale design docs with `docs/CLI.md`; CHANGELOG with breaking changes and known limitations | README_EN doctest compiled (and compiles via lib docs) |
| WP-08 | Agent/contributor infra | `AGENTS.md` (layout, invariants, commands, forbidden generated/private files), `CONTRIBUTING.md`, rewritten `SECURITY.md`; CHANGELOG | reviewed against actual commands |

## Final local verification

Final lockfile, run on **WSL Linux, Rust 1.85.0** (the declared MSRV) with
`CARGO_TARGET_DIR=/tmp/vielpork-target`:

- `cargo fetch --locked` — pass.
- `cargo fmt --all -- --check` — pass.
- `cargo clippy --all-targets --all-features --locked -- -D warnings` — pass.
- `cargo test --all-features --locked` — 30 lib + 7 bin + 2 CLI + 12 integration + 2 doctests = **53 passed, 0 failed, 0 ignored**.
- `cargo test --no-default-features --features lib --locked` — 30 lib + 12 integration + 2 doctests = **44 passed, 0 failed, 0 ignored** (CLI tests compile out).

Earlier, on Windows with the nightly toolchain before the final dependency
refresh, `cargo fmt`, Clippy and all 51 unit/bin/integration tests plus 2
doctests passed. On Windows **after** the lock refresh, `aws-lc-sys 0.48.0`'s
C build fails in this machine's MSVC toolchain with
`cl.exe ... D8050 ... cannot execute c1.dll` (the environment limitation noted
by the revival playbook, not a Rust source error). The final lock was therefore
verified in WSL/Linux, including the 1.85 MSRV.

## Compatibility changes

- `Downloader::new` now returns `Result<Self>`.
- `downloading.json` writes `"version": 1`; legacy files without the field are
  accepted, newer versions rejected.
- `download_multi`/`download_urls` now return `Err` when a resource fails after
  retries and keep the checkpoint; the CLI exits non-zero in that case.
- Filenames are sanitized to one safe component; percent-decoding is before
  sanitizing.
- CLI default timeout is 30 s (was inconsistently 300 in code).
- `DownloadOptions` client fields (User-Agent, connect/read-idle timeout,
  redirect limit, TLS verification, proxy, headers) are now actually applied.

## Open items / follow-ups

1. **Remote tracking is missing**: create GitHub issues from the WP table, push
   a branch/PR, wait for CI on GitHub, then close issues. This requires `gh`
   authentication (or a token with repo access).
2. **Dependabot alerts** still need a post-merge check on the default branch.
   OSV currently reports only the unmaintained `chrono` advisory
   (`RUSTSEC-2026-0543`, no fixed 0.4.x release); replacing chrono in the public
   API is a follow-up.
3. `chunk_size`, `enable_range`, `rate_limit`, `per_connection_rate_limit`,
   `buffer_size`, `progress_interval` remain reserved/unimplemented and are
   documented as such. A single resource is still a sequential stream with a
   metadata probe GET.
4. No WASM bindings/target and no release automation exist; none were added.
5. Windows native full-feature builds are blocked in this environment by the
   MSVC `c1.dll` D8050 error on `aws-lc-sys 0.48.0`; Linux/MSRV verification
   passed. CI uses `ubuntu-latest`.
