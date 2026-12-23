# Release readiness audit — 2026-12-19

> Status note (2026-12-20): the maintainer deferred the next release while
> feature work continues (see `TODO.md`). This page remains the 2026-12-19
> audit snapshot; the blockers below (next version choice, crates.io Trusted
> Publisher settings, a fresh dry-run for the chosen version) are still open,
> and no new version/tag/release has been created by the later feature pass.

Scope: a **crates.io-only** release of `vielpork` (library + `vielpork-cli`
binary). There is no npm package or WASM target, so no npm Trusted Publishing,
provenance, wasm-pack, or npm tarball work applies.

## Already verified

| Item | Evidence (2026-12-19) |
| --- | --- |
| crates.io package | `vielpork` exists; latest and newest is `0.1.3`, published 2026-04-08, not yanked; versions 0.1.0–0.1.3 are present; owner `Islatri`; `trustpub_only=false`. |
| Baseline tag | Annotated `v0.1.3` created at `719014b` (the 0.1.3 release commit) and pushed; crates.io's 0.1.3 publication date matches that commit's date. `node scripts/release-status.mjs 0.1.3 --preflight` reports `{crate_exists:true, tag_exists:true}`. |
| GitHub environment | `release` exists with required reviewer `Islatri`, `prevent_self_review=false` (sole maintainer), and a custom deployment branch policy allowing only `master`. |
| CI | Latest `master` run after merging the release pipeline, [50480394694](https://github.com/Islatri/vielpork/actions/runs/50480394694) at `40392bc`: success; both jobs success; annotations 0. The earlier run [50345780684](https://github.com/Islatri/vielpork/actions/runs/50345780684) at `3494a03` was also green. |
| Dependency alerts | Dependabot open alerts on the default branch: 0. OSV: only the unmaintained `chrono` advisory `RUSTSEC-2026-0543` (no fixed 0.4.x release). |
| Release tooling | PR [#18](https://github.com/Islatri/vielpork/pull/18) merged as `40392bc`; its checks passed with 0 annotations. `node --test scripts/release-tools.test.mjs`: 9/9 pass. `node scripts/verify-release.mjs 0.1.3`: pass with the canonical repository URL and README install snippets. `scripts/release-status.mjs` correctly reports 0.1.3 present/tagged and 0.1.4 absent/untagged. |
| Workflow dry-run | Dispatched `Publish crate` with `version=0.1.3`, `dry_run=true` (the already-released baseline version; safe smoke test): [run 50480416912](https://github.com/Islatri/vielpork/actions/runs/50480416912) — preflight **success** (including release-tool tests, metadata checks, fmt, Clippy, all tests, `cargo publish --dry-run`, MSRV 1.85.0 check+test), publish **skipped**, finalize **skipped**, 3 jobs, **0 annotations**. Afterward `release-status 0.1.3` was unchanged `{crate_exists:true, tag_exists:true}` and `git ls-remote --tags origin` still showed only `v0.1.3` → `719014b`. |
| Packaging | `cargo publish --dry-run --locked --allow-dirty` in WSL with Rust 1.85.0 packaged and verified `vielpork 0.1.3` (only an expected "already exists on crates.io" warning; no upload). The clean-checkout dry-run is part of the new preflight, to be exercised for the next version. |

## Blockers to resolve before the first live release

- [ ] **Choose the next version (human decision).** `Cargo.toml` still says
  `0.1.3`, which is already on crates.io. `CHANGELOG.md` has only `Unreleased`
  (no dated heading) and both README install snippets still show `0.1.3`.
  Because `Downloader::new` became fallible and public behavior/state format
  changed, **0.2.0 is the SemVer-appropriate recommendation**, but the
  maintainer must confirm it. The version PR must update Cargo.toml, both
  README snippets, and the dated CHANGELOG heading (see `RELEASING.md`).
- [ ] **Configure crates.io Trusted Publishing (maintainer action).** In the
  crates.io crate settings, add the GitHub Actions publisher:
  owner `Islatri`, repository `vielpork`, workflow filename `publish.yml`,
  environment `release`. The local `~/.cargo/credentials.toml` token returned
  `403 authentication failed` from the trusted-publishing config API, and the
  API requires a token with the `trusted-publishing` scope; this cannot be
  verified or configured from the repository with the current credentials.
  (The crate already exists, so the initial manual crates.io publication that a
  brand-new crate needs is not a blocker here.)
- [ ] **Run and inspect the real dry-run for the chosen next version.** The
  pipeline itself has been smoke-tested with dry-run `0.1.3` (see above), but
  after the version PR is merged run `node scripts/trigger-release.mjs X.Y.Z`
  (default dry-run) for the new version and confirm: preflight success;
  publish and finalize skipped; annotations 0; crates.io still has no X.Y.Z; no
  `vX.Y.Z` tag was created.

## Non-blocking follow-ups / notes

- After the first successful OIDC publish, consider enabling **Trusted
  Publishing Only** in the crates.io crate settings.
- `master` has no branch protection; the release environment's custom branch
  policy still requires `master`. Adding a conventional branch protection rule
  is optional hardening.
- Dependabot version-update PRs #12 (actions/checkout 5→7), #14 (dirs 5→7) and
  #15 (toml 0.8→1.2) were merged on 2026-12-23 after branch updates and green
  CI including MSRV 1.85.0; `dirs` is now 7.0.0, `toml` 1.2.3 and CI uses
  checkout v7. PR #13 (rust-toolchain 1.85.0→1.120.0) was closed: `@1.85.0`
  is the MSRV pin, not an outdated action version.
- `chrono 0.4.x` remains flagged unmaintained by RustSec; replacing it changes
  public API types and is a follow-up breaking change, not a release blocker
  for this maintenance release.
- Windows native full-feature builds are limited by this machine's MSVC
  `c1.dll` D8050 error on `aws-lc-sys 0.48.0`; Linux CI and the crate
  packaging path are the release evidence.
- No live `dry_run=false` dispatch is part of this audit. No version was
  published, no new tag was created, and no GitHub Release was created by this
  pass (only the historical `v0.1.3` baseline tag was backfilled).
