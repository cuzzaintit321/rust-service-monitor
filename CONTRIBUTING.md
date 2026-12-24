# Contributing

Thank you for helping improve `rust-service-monitor`.

## Development Prerequisites

- Current stable Rust toolchain (`rustc`, `cargo`, `rustfmt`, `clippy`)
- C compiler/linker (`gcc` or `cc`)
- `bash` and `shellcheck` for [`publish.sh`](publish.sh)

## Local Verification

Run the full CI check suite before opening a pull request:

```bash
cargo +stable fmt --all --check
cargo +stable clippy --locked --all-targets -- -D warnings
cargo +stable test --locked
cargo +stable build --release --locked
bash -n publish.sh
shellcheck publish.sh
```

## Guidelines

- Keep changes focused, small, and covered by deterministic tests in [`tests/monitor.rs`](tests/monitor.rs) using local `TcpListener` fixtures (never depend on external internet hosts in tests).
- Maintain `--locked` compatibility with `Cargo.lock` unless an intentional dependency update is part of the change.
- Never commit secrets, local configs (`*.local.json`), or generated reports (`reports/`).
- Do not add `#![allow(...)]` or blanket lint suppressions to silence Clippy warnings without documenting a clear justification.

## Licensing

This repository contains proprietary material; see [`LICENSE`](LICENSE). By submitting contributions, you agree that submissions are governed by the repository's licensing terms unless explicitly agreed otherwise in writing.
