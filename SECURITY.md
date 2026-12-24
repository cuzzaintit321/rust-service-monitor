# Security Policy

## Supported Scope

Security fixes apply to the latest commit on the `main` branch of `cuzzaintit321/rust-service-monitor`.

## Reporting a Vulnerability

Please report security issues privately rather than opening a public issue:

- Contact via [jasonpauledwards.com](https://jasonpauledwards.com/) with reproduction steps, affected component/file, and impact assessment.

Do not include sensitive tokens, private URLs, or third-party production data in public issues or pull requests.

## Security Design & Trust Boundaries

`rust-service-monitor` is a local operator CLI tool rather than a multi-tenant network service:

1. **Configuration Trust & SSRF**:
   - The monitor intentionally supports loopback and private network URLs for local service checks.
   - Running the binary against **untrusted** configuration files grants SSRF capability to whatever network the host can reach; isolate untrusted runs in a firewalled network namespace or disallow untrusted configs.
   - HTTP redirects (`Policy::none()`), proxy environment variables (`no_proxy()`), query strings, URL fragments, and URL-embedded credentials are disabled/rejected.

2. **Filesystem Protections**:
   - `load_config` checks `fs::symlink_metadata` before `File::open` to reject symlinks, FIFOs/named pipes, directories, sockets, and devices without blocking on `open()`, then re-checks opened file metadata and caps reads at `1 MiB`.
   - `write_report` verifies parent directory validity and checks `fs::symlink_metadata` before opening with `create_new(true)` (preventing overwrites of existing files or symlinks) and sets `0o600` permissions on Unix.

3. **TLS & Transport**:
   - Uses `reqwest` with `rustls-tls` and bundled webpki roots; certificate verification cannot be disabled via CLI flags or configuration.
   - Response bodies are neither buffered nor persisted; only status codes, timings, and generic transport error categories are recorded.
