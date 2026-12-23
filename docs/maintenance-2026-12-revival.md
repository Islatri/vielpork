# Maintenance record — 2026-12 revival

Maintenance pass started from `master` at `719014b` (vielpork 0.1.3, last
commit 2026-04-08). Tracked on GitHub as issues #1–#8 and merged through pull
requests #9 (core + tests), #10 (CI), and #11 (docs). Final `master` after the
merges: `427a987`. Dependabot alerts were 9 before and 0 after the merge.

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

Before the fixes GitHub Dependabot reported **9 open alerts** on the default
branch (2 high, 1 moderate, 6 low: rustls, rustls-webpki, quinn-proto, rand).
The OSV `querybatch` API was used as an offline-reproducible cross-check and
reported 35 advisory records across 12 crates for the old lock. After the lock
refresh and merge, the GitHub Dependabot open-alert count is **0** and the OSV
re-query reports only `chrono@0.4.46 RUSTSEC-2026-0543` (unmaintained, no fixed
0.4.x release).

## Work packages and resolution

| ID | Theme | Key changes | Verification |
| --- | --- | --- | --- |
| WP-01 | Download lifecycle and state correctness | skip completed/canceled records; missing checkpoint file no longer errors; unknown `Content-Length` downloads instead of immediate fake success; resume only appends on matching `206`; `200` truncates and restarts; `resume_download=false` overwrites; retries implemented; `download_multi` errors and keeps checkpoints on failure; no lock guards held across awaits (Idle deadlock, Paused loop); atomic versioned checkpoint | `tests/download_integration.rs` (12 tests), `src/task.rs` (4 tests) |
| WP-02 | Input robustness / path safety | sanitize `Content-Disposition`/URL/template names to one component; decode before sanitize; reject `..` directories; fix `filename*` charset handling (percent-decode to bytes, windows-1252 for ISO-8859-1); safe char-based truncation; safe progress math; overflow-safe task id; empty `Params` no longer panics | algorithm unit tests + traversal/decoded-name integration tests |
| WP-03 | Offline test baseline | removed 3 network tests; added local TCP HTTP fixture and TestReporter; CLI tests cover success and non-zero exit; doctests are `no_run`/compile-only | `cargo test --all-features --locked` |
| WP-04 | CLI / config correctness | default timeout 300 → 30 (matches docs/tests/`DownloadOptions`); reject zero concurrency/timeout; propagate download failure/timeout to a non-zero exit; URL scheme handling; updated examples | `tests/cli.rs` (2), config unit tests |
| WP-05 | Dependency audit | `Cargo.lock` refreshed offline/online to Rust-1.85-compatible latest: reqwest 0.13.5, tokio 1.54.2, rustls 0.23.49, rustls-webpki 0.103.17, aws-lc-rs 1.20.0, h2 0.4.21, quinn-proto 0.11.19, serde_json 1.0.157, url 2.5.9, webpki-root-certs 1.0.12; `pest` family held at 2.8.6 because pest 2.9 pulls stacker/ar_archive_writer which needs Rust >1.85; unused direct deps (`rand`, `tokio-stream`, `bytes`, `dotenvy`) and unused reqwest features (`json`, `charset`) removed | OSV re-query: **1** advisory — `chrono@0.4.46 RUSTSEC-2026-0543` (unmaintained, no fixed version); all Rust 1.85 gates below |
| WP-06 | CI / supply-chain config | `.github/workflows/ci.yml`: fmt, clippy `-D warnings`, all-feature tests, library-only tests, MSRV 1.85.0 check+test; read-only permissions; concurrency; `workflow_dispatch`; Dependabot config; issue/PR templates | executed on GitHub: PR #11 checks success; final master run success with 0 annotations |
| WP-07 | Truthful docs | rewrote README (zh/en) around a support matrix and limitations; accurate API example; fixed `PathPolicy` doc comments; replaced three stale design docs with `docs/CLI.md`; CHANGELOG with breaking changes and known limitations | README_EN doctest compiled (and compiles via lib docs) |
| WP-08 | Agent/contributor infra | `AGENTS.md` (layout, invariants, commands, forbidden generated/private files), `CONTRIBUTING.md`, rewritten `SECURITY.md`; CHANGELOG | reviewed against actual commands |

GitHub mapping: WP-01→#1, WP-02→#2, WP-03→#3, WP-04→#4, WP-05→#5, WP-06→#6,
WP-07→#7, WP-08→#8. PR #9 closed #1–#5, PR #10 closed #6, PR #11 closed #7–#8.
All eight issues are `CLOSED` with state reason `COMPLETED`. PRs:
<https://github.com/Islatri/vielpork/pull/9>,
<https://github.com/Islatri/vielpork/pull/10>,
<https://github.com/Islatri/vielpork/pull/11>.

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

## Remote verification (GitHub)

- Issues #1–#8: all `CLOSED` / `COMPLETED`.
- PR #11 checks: both `fmt, clippy, tests` and `MSRV 1.85.0` succeeded before merge.
- Final `master` CI run after all merges: run
  [50344658549](https://github.com/Islatri/vielpork/actions/runs/50344658549),
  head `427a987`, concluded `success`; both jobs succeeded and the check-run
  annotations total is **0**.
- Dependabot open alerts on the default branch after merge: **9 → 0**.
- Bootstrap note: the default branch had no workflow before PR #10, so PR #9
  and #10 had no `pull_request` checks. The first master run (`47dead9`) failed
  on the old README doctest because its fix landed in the docs commit of #11;
  after #11 merged, the final master run above is green.
- Dependabot then opened four version-update PRs (#12 checkout 5→7, #13
  rust-toolchain 1.85.0→1.120.0, #14 dirs 5→7, #15 toml 0.8→1.2). #13 was
  closed as invalid: `dtolnay/rust-toolchain@1.85.0` is the MSRV pin, not an
  outdated action version, and its MSRV job failed at setup. #12/#14/#15 were
  initially left open for maintainer review; on 2026-12-23 they were updated
  onto current master, passed CI including MSRV 1.85.0, and were merged
  (#12 → `11c532e`, #14 → `1dcb9b3`, #15 → `93cb82d`). `actions/checkout` is
  now v7 in CI, `dirs` 7.0.0 and `toml` 1.2.3.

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

> Status note (2026-12-20): the list below is the original 2026-12-19
> maintenance snapshot. Item 3's implementation gaps were addressed by the
> later feature pass summarized at the end of this document; see `TODO.md` and
> `CHANGELOG.md` for the current state.

1. **Version-update PRs resolved (2026-12-23)** — #12/#14/#15 were merged
   after updating their branches and green CI including MSRV; #13 was closed
   as invalid. They were dependency version bumps, not security alerts.
2. OSV still reports the unmaintained `chrono` advisory
   (`RUSTSEC-2026-0543`, no fixed 0.4.x release); replacing chrono in the public
   API is a follow-up.
3. `chunk_size`, `enable_range`, `rate_limit`, `per_connection_rate_limit`,
   `buffer_size`, `progress_interval` remain reserved/unimplemented and are
   documented as such. A single resource is still a sequential stream with a
   metadata probe GET.
4. No WASM bindings/target exist. (A crates.io-only release pipeline was added
   after this maintenance pass on 2026-12-19; see `RELEASING.md`.)
5. Windows native full-feature builds are blocked in this environment by the
   MSVC `c1.dll` D8050 error on `aws-lc-sys 0.48.0`; Linux/MSRV verification
   passed. CI uses `ubuntu-latest`.

## Follow-up feature pass (2026-12-20)

The maintainer deferred the next release and prioritized completing library
and CLI behavior. Completed, tested batches (all merged with green CI and
issues closed):

- **#20** — `rate_limit`, `per_connection_rate_limit`, `buffer_size` and
  `progress_interval` now take effect (PR #21).
- **#22** — Range-parallel chunked downloads using `enable_range` /
  `chunk_size`, with `.part` files and single-stream fallback (PR #23).
- **#24** — responsive stop/cancel, resumable global-stop checkpoints and
  lifecycle cleanup (PR #25).
- **#26** — fresh single-stream downloads reuse the metadata GET response;
  resume/Range-fallback paths still request a Range body when needed (PR #27).
- **#28** — retry classification plus configurable exponential backoff
  (PR #29).
- **#30** — `update_options` rebuilds the HTTP client; task/progress semantics
  documented (PR #31).
- **#32** — CLI flags for resume/Range/chunk/rate/backoff, `config get` error
  exit code, timeout documentation correction (PR #33).
- **#34 / #35** — documentation/example/known-limitations sync and shared
  offline fixture helpers (request recording, byte-range responses,
  handler-concurrency high-water mark).

At the end of this pass, the option fields previously described as reserved are
implemented. Known remaining limitations (chunked transfers are not resumable
mid-file, pause is checked on the next chunk, reserved `OperationType`
variants, no WASM target) are listed in the README support matrix. Publishing
remains deferred at `docs/release-readiness.md`.
