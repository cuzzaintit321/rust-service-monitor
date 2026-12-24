# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### Security
- Check `fs::symlink_metadata` before `File::open` in `load_config` to prevent FIFO/named-pipe open blocking and symlink traversal.
- Reject leading, trailing, or embedded whitespace and control characters in endpoint URLs before `Url::parse` (preventing silent WHATWG URL whitespace stripping).
- Validate endpoint names to disallow leading/trailing whitespace as well as empty strings, control characters, and lengths > 80 characters.
- Validate non-empty report paths, parent directories, and `symlink_metadata` (including dangling symlinks) in `write_report` before `create_new(true)`.
- Reject empty or `-`-prefixed `--json` output filenames in CLI argument parsing.

### Fixed
- Replace `println!` / `eprintln!` with `BrokenPipe`-safe stdout/stderr handling so piping CLI output (e.g., `| head -n 1`) exits cleanly instead of panicking with code `101`.
- Restrict `--help`/`-h` and `--version`/`-V` to standalone invocations and reject unexpected positional arguments or `+`-prefixed integer flags.
- Replace `.expect("Result lock poisoned")` and unchecked `as u64` casts in `src/lib.rs` with graceful lock error handling and `u64::try_from(...).unwrap_or(u64::MAX)`.
- Derive HTTP `User-Agent` dynamically from `env!("CARGO_PKG_VERSION")`.
- Harden `publish.sh` with `command -v` prerequisite checks and `BASH_SOURCE[0]`-safe directory resolution.

### Added
- `--version` / `-V` CLI flag.
- Expanded integration tests in `tests/monitor.rs` covering FIFO/symlink config rejection, >1 MiB config rejection, URL whitespace validation, `0o600` report permissions, dangling symlink protection, CLI flags/validation, and `BrokenPipe` safety.
- `shellcheck`, job timeouts, concurrency cancellation, and release CLI smoke checks in `.github/workflows/checks.yml`.
- Architecture, security policy, contributing guide, and changelog documentation.

## [0.1.0] - 2026-10-19

### Added
- Initial Rust CLI and library (`rust_service_monitor`) for concurrent HTTP/HTTPS health checks with bounded worker pool, strict config/URL validation, JSON report generation (`0600` on Unix, `create_new` + `sync_all`), integration tests, and GitHub Actions CI.
