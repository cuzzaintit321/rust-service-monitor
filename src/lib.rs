use reqwest::{blocking::Client, redirect::Policy, Url};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_CONFIG_BYTES: usize = 1_048_576;
const MAX_CONFIG_BYTES_U64: u64 = 1_048_576;
const MAX_ENDPOINTS: usize = 32;
const MAX_NAME_CHARS: usize = 80;
const MAX_URL_BYTES: usize = 2048;
const MAX_EXPECTED_STATUSES: usize = 20;
const MAX_TIMEOUT_SECONDS: u64 = 60;
const MAX_WORKERS: usize = 8;
const USER_AGENT: &str = concat!("rust-service-monitor/", env!("CARGO_PKG_VERSION"));

fn default_statuses() -> Vec<u16> {
    vec![200]
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub name: String,
    pub url: String,
    #[serde(default = "default_statuses")]
    pub expected_statuses: Vec<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub endpoints: Vec<Endpoint>,
}

pub fn validate(config: &Config) -> Result<(), String> {
    if config.endpoints.is_empty() || config.endpoints.len() > MAX_ENDPOINTS {
        return Err("Configure between 1 and 32 endpoints".into());
    }
    let mut names = HashSet::with_capacity(config.endpoints.len());
    for endpoint in &config.endpoints {
        if endpoint.name.is_empty()
            || endpoint.name.trim() != endpoint.name
            || endpoint.name.chars().count() > MAX_NAME_CHARS
            || endpoint.name.chars().any(char::is_control)
        {
            return Err(
                "Endpoint names must contain 1–80 characters without control characters or leading/trailing whitespace".into(),
            );
        }
        if !names.insert(endpoint.name.as_str()) {
            return Err("Endpoint names must be unique".into());
        }
        if endpoint.url.is_empty() || endpoint.url.len() > MAX_URL_BYTES {
            return Err("Endpoint URL must be 1–2048 bytes".into());
        }
        if endpoint
            .url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            return Err("Whitespace and control characters are not allowed in URLs".into());
        }
        let url = Url::parse(&endpoint.url).map_err(|_| "Invalid endpoint URL")?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err("Only absolute HTTP and HTTPS URLs are supported".into());
        }
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(
                "Do not use credentials, query strings, or fragments in endpoint URLs".into(),
            );
        }
        if endpoint.expected_statuses.is_empty()
            || endpoint.expected_statuses.len() > MAX_EXPECTED_STATUSES
            || endpoint
                .expected_statuses
                .iter()
                .any(|status| !(100..=599).contains(status))
        {
            return Err(
                "Expected statuses must contain 1–20 HTTP status codes between 100 and 599".into(),
            );
        }
    }
    Ok(())
}

pub fn load_config(path: &Path) -> Result<Config, String> {
    if path.as_os_str().is_empty() {
        return Err("Config path must not be empty".into());
    }
    // Inspect path without following symlinks or opening FIFOs/devices.
    let symlink_meta =
        fs::symlink_metadata(path).map_err(|error| format!("Cannot inspect config: {error}"))?;
    if !symlink_meta.file_type().is_file() {
        return Err(
            "Config must be a regular file (symlinks and special files are not allowed)".into(),
        );
    }
    let file = fs::File::open(path).map_err(|error| format!("Cannot open config: {error}"))?;
    let file_meta = file
        .metadata()
        .map_err(|error| format!("Cannot inspect opened config: {error}"))?;
    if !file_meta.is_file() {
        return Err("Config must be a regular file".into());
    }
    if file_meta.len() > MAX_CONFIG_BYTES_U64 {
        return Err("Config must not exceed 1 MiB".into());
    }
    // Read through a bounded reader as the file may grow after metadata checks.
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES_U64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err("Config must not exceed 1 MiB".into());
    }
    let config: Config =
        serde_json::from_slice(&bytes).map_err(|error| format!("Invalid config JSON: {error}"))?;
    validate(&config)?;
    Ok(config)
}

#[derive(Debug, Serialize)]
pub struct CheckResult {
    pub name: String,
    pub url: String,
    pub ok: bool,
    pub status: Option<u16>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u8,
    pub checked_at_unix_ms: u64,
    pub summary: Summary,
    pub results: Vec<CheckResult>,
}

fn check(client: &Client, endpoint: &Endpoint) -> CheckResult {
    let start = Instant::now();
    // Only response headers are measured. Do not download/retain response bodies.
    let response = client.get(&endpoint.url).send();
    let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (status, ok, error) = match response {
        Ok(response) => {
            let status = response.status().as_u16();
            let ok = endpoint.expected_statuses.contains(&status);
            (
                Some(status),
                ok,
                if ok {
                    None
                } else {
                    Some("Unexpected HTTP status".into())
                },
            )
        }
        Err(error) => (
            None,
            false,
            Some(
                if error.is_timeout() {
                    "Request timed out"
                } else if error.is_connect() {
                    "Connection or TLS failure"
                } else {
                    "HTTP transport failure"
                }
                .into(),
            ),
        ),
    };
    CheckResult {
        name: endpoint.name.clone(),
        url: endpoint.url.clone(),
        ok,
        status,
        elapsed_ms,
        error,
    }
}

pub fn run(config: &Config, timeout_seconds: u64, workers: usize) -> Result<Report, String> {
    validate(config)?;
    if !(1..=MAX_TIMEOUT_SECONDS).contains(&timeout_seconds) {
        return Err("Timeout must be 1–60 seconds".into());
    }
    if !(1..=MAX_WORKERS).contains(&workers) {
        return Err("Workers must be 1–8".into());
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(timeout_seconds))
        .connect_timeout(Duration::from_secs(timeout_seconds.min(5)))
        .redirect(Policy::none())
        .no_proxy()
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("Cannot build HTTP client: {e}"))?;
    let cursor = AtomicUsize::new(0);
    let output = Mutex::new(Vec::with_capacity(config.endpoints.len()));
    let timestamp = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| format!("System clock error: {e}"))?
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    thread::scope(|scope| {
        for _ in 0..workers.min(config.endpoints.len()) {
            let client = &client;
            let cursor = &cursor;
            let output = &output;
            scope.spawn(move || loop {
                let index = cursor.fetch_add(1, Ordering::Relaxed);
                if index >= config.endpoints.len() {
                    break;
                }
                let result = check(client, &config.endpoints[index]);
                let Ok(mut guard) = output.lock() else {
                    break;
                };
                guard.push((index, result));
            });
        }
    });
    let mut output = output.into_inner().map_err(|_| "Result lock poisoned")?;
    output.sort_by_key(|(index, _)| *index);
    let results: Vec<_> = output.into_iter().map(|(_, value)| value).collect();
    let passed = results.iter().filter(|item| item.ok).count();
    let total = results.len();
    Ok(Report {
        schema_version: 1,
        checked_at_unix_ms: timestamp,
        summary: Summary {
            total,
            passed,
            failed: total.saturating_sub(passed),
        },
        results,
    })
}

pub fn write_report(path: &Path, report: &Report) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Report path must not be empty".into());
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let parent_meta = fs::metadata(parent)
            .map_err(|e| format!("Cannot inspect report parent directory: {e}"))?;
        if !parent_meta.is_dir() {
            return Err("Report parent path is not a directory".into());
        }
    }
    match fs::symlink_metadata(path) {
        Ok(_) => {
            return Err(
                "Cannot create report (existing path or symlink is not overwritten)".into(),
            );
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Cannot inspect report path: {error}")),
    }
    let data = serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("Cannot create report (existing files are not overwritten): {e}"))?;
    if let Err(error) = file
        .write_all(&data)
        .and_then(|_| file.write_all(b"\n"))
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(format!("Report write failed: {error}"));
    }
    Ok(())
}
