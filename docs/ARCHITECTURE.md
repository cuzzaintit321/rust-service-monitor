# Architecture

`rust-service-monitor` is a single-binary Rust CLI backed by a small library crate (`rust_service_monitor`) designed for deterministic, one-shot HTTP/HTTPS availability checks.

## Module Layout

- [`src/main.rs`](../src/main.rs) — CLI argument parsing (`CONFIG.json`, `--timeout-seconds`, `--workers`, `--json`, `--help`/`-h`, `--version`/`-V`), `BrokenPipe`-safe stdout formatting, and deterministic exit codes (`0`, `1`, `2`).
- [`src/lib.rs`](../src/lib.rs) — Configuration loading (`load_config`), schema and URL validation (`validate`), bounded worker-pool execution (`run`), and safe JSON report emission (`write_report`).
- [`tests/monitor.rs`](../tests/monitor.rs) — Integration tests using local `TcpListener` HTTP fixtures and temporary directories/FIFOs/symlinks.

## Execution Flow

```text
CLI args -> execute() -> load_config() -> validate() -> run() -> write_stdout_line() -> write_report()
```

1. **CLI Validation (`src/main.rs`)**
   - Handles standalone `--help`/`-h` and `--version`/`-V` (rejecting extra arguments combined with them).
   - Rejects empty or `-`-prefixed `--json` filenames, duplicate flags, missing flag values, non-digit integer arguments, and unexpected positional arguments.
   - Uses a `BrokenPipe`-safe writer (`write_stdout_line`) so piping output to commands like `head -n 1` never panics with Rust exit code `101`.

2. **Configuration Loading & Validation (`src/lib.rs`)**
   - `load_config` inspects `fs::symlink_metadata(path)` **before** `File::open(path)` so symlinks, FIFOs/named pipes, directories, sockets, and device nodes are rejected immediately without blocking or traversing symlinks.
   - After opening, `file.metadata()?.is_file()` re-verifies the open descriptor, and reading is bounded to `1_048_576` bytes (`1 MiB`) via `Read::take`.
   - `Config` and `Endpoint` use `#[serde(deny_unknown_fields)]` to fail closed on typos or unexpected fields.
   - `validate` enforces 1–32 unique endpoint names (1–80 chars, no control chars or leading/trailing whitespace), 1–2048-byte URLs rejected if containing control or whitespace characters prior to `Url::parse`, `http`/`https` schemes with a host and no embedded credentials, query strings, or fragments, and 1–20 expected HTTP status codes in `100..=599`.

3. **Bounded Concurrent Execution (`src/lib.rs`)**
   - Builds a single `reqwest::blocking::Client` with `rustls-tls`, `Policy::none()` (redirects are not followed), `no_proxy()` (proxy environment variables are ignored), capped connect timeout (`min(timeout_seconds, 5)`), per-request timeout (`1..=60` seconds), and `User-Agent: rust-service-monitor/<version>`.
   - Spawns at most `min(workers, endpoints.len())` scoped threads (`workers` bounded to `1..=8`) pulling work via an `AtomicUsize` cursor.
   - Each endpoint sends a `GET` request and measures header receipt latency (`u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)`), dropping the response without buffering bodies.
   - Results are sorted by original configuration index so report ordering is deterministic regardless of completion timing.

4. **Report Persistence (`src/lib.rs`)**
   - `write_report` checks that the output path is non-empty, its parent directory (when specified) exists and is a directory, and `fs::symlink_metadata(path)` returns `NotFound` (never overwriting existing files or symlinks, including dangling symlinks).
   - Opens the target with `OpenOptions::create_new(true)` (and mode `0o600` on Unix), writes pretty-printed JSON + trailing newline, calls `sync_all()`, and removes partial files if a write error occurs.

## Trust Model & SSRF Considerations

`rust-service-monitor` is intended to run **locally with operator-authored configurations** against services the operator owns or is authorized to probe.

- Configuration files are treated as explicit probe targets; the monitor intentionally permits loopback and RFC1918 addresses (e.g., `127.0.0.1` in `endpoints.example.json`) for monitoring local or internal services.
- **Do not execute `rust-service-monitor` on untrusted user-supplied configuration files** in multi-tenant or shared environments without network isolation (egress firewalling) or external URL allowlisting, as arbitrary HTTP/HTTPS targets in an untrusted config would allow Server-Side Request Forgery (SSRF) probing against internal network endpoints.
- Query strings, fragments, embedded credentials, and HTTP redirects are disabled by design to avoid credential leakage and redirect-based target pivots.
- Generated JSON reports can expose internal hostnames, paths, and latencies; on Unix they are created with mode `0o600` so only the invoking user can read them.
