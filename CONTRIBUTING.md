# Contributing

Thanks for helping improve vielpork. Small, focused changes with tests and
honest documentation are the most useful contributions.

## Environment

- Rust `1.85.0` or newer (edition 2024). CI checks the declared MSRV.
- No external services are needed for the test suite.

## Before opening a pull request

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked
cargo test --no-default-features --features lib --locked
```

CI runs the same commands plus an MSRV job. Please do not weaken a check to
make a change pass; fix the cause instead.

## Tests

- Integration tests live in `tests/` and use the local TCP HTTP fixture in
  `tests/common/mod.rs`. Do not add tests that call real internet hosts.
- Use synthetic data only. Do not commit downloaded files, real API responses,
  checkpoint files, tokens, `.env` files or local paths.
- Relevant areas have focused coverage: filename sanitizing and
  Content-Disposition parsing in `src/base/algorithms.rs`, state format round
  trips/versions in `src/task.rs`, and download lifecycle/resume/retry/path
  traversal in `tests/download_integration.rs`.

## Documentation

The README support matrix, `docs/CLI.md` and the code must agree. Mark reserved
options as unimplemented instead of advertising them. Record behaviour or
compatibility changes in `CHANGELOG.md`.

## Issues and pull requests

Use the issue templates (bug report / feature request) when the repository has
GitHub access. Describe the observed behaviour, the steps or a minimal
reproduction, and the expected result. Keep pull requests focused: one theme
per pull request, a short description of the change and the commands you ran.
Link related issues when they exist.

No release is published automatically from a pull request. Do not include
version bumps or registry credentials unless a maintainer explicitly asks.
