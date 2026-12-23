# Releasing vielpork to crates.io

This repository publishes one crate, `vielpork` (which also contains the
`vielpork-cli` binary), to crates.io. It does **not** publish an npm package or
WASM bindings.

The release pipeline is deliberately manual:

1. A human chooses the exact stable version and merges a version PR.
2. A maintainer dispatches `.github/workflows/publish.yml` with that version.
3. `dry_run` defaults to `true`; a live release needs an explicit
   `dry_run=false` dispatch and approval of the protected `release` GitHub
   environment.
4. crates.io authentication uses OIDC Trusted Publishing — there is no
   long-lived `CARGO_REGISTRY_TOKEN` in repository secrets.
5. The tag and GitHub Release are created only after the crate is visible on
   crates.io, and only if the tag (when present) points at the release commit.

## One-time setup (current status: 2026-12-19)

- GitHub environment **`release`** exists with required reviewer `Islatri`
  (id `67158002`), `prevent_self_review=false` (sole maintainer), and a custom
  deployment branch policy that allows only `master`.
- Baseline annotated tag **`v0.1.3`** points at `719014b` (the published
  0.1.3 commit, 2026-04-08), matching crates.io's 0.1.3 publication date.
- **Still required from the maintainer:** add the crates.io Trusted Publisher
  for the existing crate `vielpork`:
  - Provider: GitHub Actions
  - Repository owner: `Islatri`
  - Repository name: `vielpork`
  - Workflow filename: `publish.yml`
  - Environment: `release`
  - After the first successful OIDC publish, optionally enable
    *Trusted Publishing Only* in the crate settings.
  - The local `~/.cargo/credentials.toml` token did not authenticate against
    crates.io's `trusted_publishing` config API (`403 authentication failed`).
    The API also requires a token with the `trusted-publishing` scope, so this
    one-time setting is a maintainer web action (crate → Settings → Trusted
    Publishing), not something this repository can complete for you.

## Version PR

The next version must be chosen by a human. `Cargo.toml` is still `0.1.3`,
which is already published; the maintenance changes are under `Unreleased`.

In the version PR:

1. Set `[package] version = "X.Y.Z"` in `Cargo.toml`. For a single-crate
   repository this is the single version source.
   Because `Downloader::new` became fallible and a few public behaviors
   changed, the next SemVer-appropriate bump is likely `0.2.0`, but the
   maintainer decides.
2. Update both README install snippets (`README.md`, `README_EN.md`) to show
   `vielpork = "X.Y.Z"`. `scripts/verify-release.mjs` checks this.
3. Move the `Unreleased` content in `CHANGELOG.md` under a dated heading
   `## [X.Y.Z] - YYYY-MM-DD` (Keep a Changelog style). `scripts/release-notes.mjs`
   extracts exactly that section for the GitHub Release.
4. Run the local checks (CI also runs them):

   ```bash
   node --test scripts/release-tools.test.mjs
   node scripts/verify-release.mjs X.Y.Z
   cargo fmt --all -- --check
   cargo clippy --all-targets --all-features --locked -- -D warnings
   cargo test --all-features --locked
   cargo test --no-default-features --features lib --locked
   cargo check --all-targets --all-features --locked   # MSRV 1.85.0
   cargo test --all-features --locked                   # MSRV 1.85.0
   ```

5. Open a PR and merge it to `master`; wait for CI to be green.

## Dispatch a release

Use the helper script from a clean, synchronized `master`:

```bash
# 1) Uncommitted or unpushed changes are rejected by the script.
node scripts/trigger-release.mjs X.Y.Z
#    -> dry_run=true (default): validates, tests, packages, and checks state.
#    -> publish and finalize are skipped; no crates.io write, no tag, no Release.

# 2) Only after the dry-run is green and a human has authorized that exact version:
node scripts/trigger-release.mjs X.Y.Z --live
#    -> the publish job waits for approval of the `release` environment.
#    -> this script never approves the environment.

# 3) Follow the run (optional):
node scripts/trigger-release.mjs X.Y.Z --watch
```

Before dispatching, the script verifies the local package/changelog/README
metadata, checks crates.io and the remote tag through
`scripts/release-status.mjs --preflight`, and fails if the version is already
on crates.io without a tag (choose a new version, or deliberately use
`--commit` recovery below).

### Workflow jobs

- **preflight** (no environment approval): checks `github.ref` is
  `refs/heads/master`; validates an optional recovery commit is a full SHA and
  an ancestor of `master`; runs release-tool tests; checks crates.io/tag state;
  verifies package metadata; runs fmt, Clippy `-D warnings`, all-feature tests,
  library-only tests, `cargo publish --dry-run --locked`, and MSRV 1.85.0
  check + test.
- **publish** (`if: !inputs.dry_run`, `environment: release`): permissions are
  `contents: read` + `id-token: write`. It rechecks crates.io, requests the OIDC
  token with `rust-lang/crates-io-auth-action` only when the version is absent,
  and runs `cargo publish --locked` with the short-lived token. An existing
  version is skipped. It never creates tags or releases.
- **finalize** (only when not dry-run and publish succeeded; permissions
  `contents: write`): waits up to ~5 minutes for crates.io to show the version,
  then validates/creates an annotated Git tag via the GitHub API (tagger
  `github-actions[bot]`), and creates the GitHub Release from the CHANGELOG
  section. An existing tag pointing at another commit fails; a tag is never
  moved.

## Verification after a real release

```bash
# registry
curl -fsS -H 'User-Agent: vielpork-release-check' \
  https://crates.io/api/v1/crates/vielpork/X.Y.Z
# or: cargo info vielpork@X.Y.Z

# annotated tag and its target commit
git ls-remote --tags origin refs/tags/vX.Y.Z
gh api repos/Islatri/vielpork/git/ref/tags/vX.Y.Z          # object.type == "tag"
gh api repos/Islatri/vielpork/git/tags/<tag-object-sha>    # object.sha == release commit

# GitHub Release and CI
gh release view vX.Y.Z --repo Islatri/vielpork
gh run list --repo Islatri/vielpork --workflow CI --limit 3
```

Also confirm the publish run's jobs are success with zero check-run annotations,
the latest `master` CI run is green, and `git status` is clean. Only claim a
release is published after the registry, tag, Release and workflow have been
verified.

## Recovery (interrupted release)

- Re-run with the same version from the original release commit:

  ```bash
  node scripts/trigger-release.mjs X.Y.Z --live --commit <full-40-char-sha>
  ```

- The failed run may already have published the crate. The `publish` job checks
  crates.io first and skips `cargo publish` when the version exists; it never
  overwrites an immutable crates.io version.
- If the tag already exists, `finalize` compares its (dereferenced) target with
  the release commit. A tag at a different commit blocks the run; do not move
  it — fix the release commit or get the maintainer to create the tag at the
  correct original commit.
- `scripts/trigger-release.mjs` does not approve the `release` environment for
  you. An agent must not approve it unless the user explicitly authorizes that
  exact live release.

### Tag creation permission caveat

The default `GITHUB_TOKEN` is a GitHub App token and has no `workflows`
permission. Creating a tag that points at a historical commit whose workflow
files differ from the current default branch can be rejected
(`Resource not accessible by integration` / `without workflows permission`).
For normal releases from current `master` the workflow files match and the
default token is expected to work. For cross-commit recovery either:

1. add an optional `RELEASE_TAG_TOKEN` secret (fine-grained PAT limited to this
   repository: Contents read/write + Workflows read/write) — only the finalize
   tag step reads it; or
2. have a maintainer create the annotated tag at the original release commit,
   then rerun the workflow; finalize will validate and use it.

Do not put a PAT or registry token in the repository or logs, and do not use
the tag token for crates.io publishing.

## Troubleshooting

| Symptom | Likely cause / action |
| --- | --- |
| `preflight` says version already exists on crates.io but has no Git tag | You picked an already-published version; choose the next version, or pass `release_commit` to resume the original release commit. |
| `Tag refs/tags/vX.Y.Z exists but this version is not on crates.io` | Do not move/delete the tag blindly; inspect the registry/tag state and recover from the original release commit. |
| `crates-auth` step fails / crates.io rejects token | Trusted Publisher fields must exactly match `Islatri/vielpork`, workflow `publish.yml`, environment `release`; ensure the GitHub environment approval happened and the publish job has `id-token: write`. |
| `cargo publish` says version already exists | Re-run the same version; the publish job will skip the crates.io write and proceed to finalize. Never delete/yank to "fix" this. |
| finalize reports crates.io not visible yet | The job retries for up to ~5 minutes. If the run was interrupted, re-dispatch the same version/commit; do not republish. |
| Tag creation 403 / workflow permission error | Default token lacks `workflows`; use an existing tag at the original commit or the optional `RELEASE_TAG_TOKEN` path above. |
| Dry-run passes but nothing was published | Expected: `dry_run=true` skips publish and finalize. A live request needs `--live` (dispatch `dry_run=false`) plus environment approval. |
| `node scripts/trigger-release.mjs` refuses to start | Check clean tree, branch `master`, `git fetch origin master` and HEAD == origin/master; then check the version metadata with `scripts/verify-release.mjs`. |

## Files

- `.github/workflows/publish.yml` — manual dispatch, preflight, OIDC publish, finalize.
- `.github/workflows/ci.yml` — PR/push quality gates, including the release-tooling tests.
- `scripts/release-tools.mjs` + `scripts/release-tools.test.mjs` — pure validation/argument helpers and Node tests.
- `scripts/release-status.mjs` — crates.io version + remote tag state and invariants.
- `scripts/verify-release.mjs` — package version, license, canonical repository URL, README install snippets, dated CHANGELOG section.
- `scripts/release-notes.mjs` — extracts the version's CHANGELOG section.
- `scripts/trigger-release.mjs` — clean-master guard, dry-run default, `--live`, `--watch`, `--commit` recovery; never approves environments.
- `docs/release-readiness.md` — point-in-time gap audit before the first live release.
