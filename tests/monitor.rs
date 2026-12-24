use rust_service_monitor::{load_config, run, validate, write_report, Config, Endpoint};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rust-monitor-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn endpoint(name: &str, url: &str) -> Endpoint {
    Endpoint {
        name: name.into(),
        url: url.into(),
        expected_statuses: vec![200],
    }
}

fn fixture(response: &'static str, delay_ms: u64) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut buffer = [0; 4096];
        let _ = stream.read(&mut buffer);
        thread::sleep(Duration::from_millis(delay_ms));
        let _ = stream.write_all(response.as_bytes());
    });
    (format!("http://{address}/health"), handle)
}

#[test]
fn successful_http_check_records_status() {
    let (url, server) = fixture(
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        0,
    );
    let result = run(
        &Config {
            endpoints: vec![endpoint("healthy", &url)],
        },
        2,
        1,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(result.summary.passed, 1);
    assert_eq!(result.results[0].status, Some(200));
}

#[test]
fn unexpected_http_status_is_a_failure() {
    let (url, server) = fixture(
        "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        0,
    );
    let result = run(
        &Config {
            endpoints: vec![endpoint("unhealthy", &url)],
        },
        2,
        1,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(result.summary.failed, 1);
    assert_eq!(result.results[0].status, Some(503));
}

#[test]
fn expected_status_can_be_customized() {
    let (url, server) = fixture("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n", 0);
    let mut item = endpoint("no-content", &url);
    item.expected_statuses = vec![200, 204];
    let result = run(
        &Config {
            endpoints: vec![item],
        },
        2,
        1,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(result.summary.failed, 0);
}

#[test]
fn redirects_are_not_followed() {
    let (url, server) = fixture("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", 0);
    let result = run(
        &Config {
            endpoints: vec![endpoint("redirect", &url)],
        },
        2,
        1,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(result.results[0].status, Some(302));
    assert!(!result.results[0].ok);
}

#[test]
fn slow_response_times_out() {
    let (url, server) = fixture("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 1400);
    let result = run(
        &Config {
            endpoints: vec![endpoint("slow", &url)],
        },
        1,
        1,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(
        result.results[0].error.as_deref(),
        Some("Request timed out")
    );
    assert_eq!(result.summary.failed, 1);
}

#[test]
fn concurrent_completion_keeps_configuration_order() {
    let (slow, first) = fixture("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 150);
    let (fast, second) = fixture("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 0);
    let result = run(
        &Config {
            endpoints: vec![endpoint("first", &slow), endpoint("second", &fast)],
        },
        2,
        2,
    )
    .unwrap();
    first.join().unwrap();
    second.join().unwrap();
    assert_eq!(
        result
            .results
            .iter()
            .map(|x| x.name.as_str())
            .collect::<Vec<_>>(),
        vec!["first", "second"]
    );
    assert_eq!(result.summary.passed, 2);
}

#[test]
fn validation_rejects_credentials_queries_and_duplicate_names() {
    for url in [
        "ftp://example.com/",
        "https://user:pass@example.com/",
        "https://example.com/?token=secret",
        "https://example.com/#fragment",
    ] {
        assert!(validate(&Config {
            endpoints: vec![endpoint("unsafe", url)]
        })
        .is_err());
    }
    assert!(validate(&Config {
        endpoints: vec![
            endpoint("same", "http://localhost/"),
            endpoint("same", "http://localhost/")
        ]
    })
    .is_err());
    assert!(run(
        &Config {
            endpoints: vec![endpoint("test", "http://localhost/")]
        },
        0,
        1
    )
    .is_err());
    assert!(run(
        &Config {
            endpoints: vec![endpoint("test", "http://localhost/")]
        },
        1,
        9
    )
    .is_err());
}

#[test]
fn validation_rejects_url_whitespace_and_invalid_names_and_bounds() {
    for bad_url in [
        "",
        " http://localhost/",
        "http://localhost/ ",
        "http://localhost/\t",
        "http://localhost/with space",
        "http://localhost/\n",
    ] {
        assert!(
            validate(&Config {
                endpoints: vec![endpoint("bad-url", bad_url)]
            })
            .is_err(),
            "expected error for URL {bad_url:?}"
        );
    }

    let long_url = format!("http://localhost/{}", "a".repeat(2040));
    assert!(validate(&Config {
        endpoints: vec![endpoint("long-url", &long_url)]
    })
    .is_err());

    let long_name = "n".repeat(81);
    for bad_name in ["", "   ", " leading", "trailing ", "bad\nname", &long_name] {
        assert!(
            validate(&Config {
                endpoints: vec![endpoint(bad_name, "http://localhost/")]
            })
            .is_err(),
            "expected error for name {bad_name:?}"
        );
    }

    assert!(validate(&Config { endpoints: vec![] }).is_err());
    let too_many_endpoints = (0..33)
        .map(|idx| endpoint(&format!("svc-{idx}"), "http://localhost/"))
        .collect();
    assert!(validate(&Config {
        endpoints: too_many_endpoints
    })
    .is_err());

    let mut invalid_status = endpoint("bad-status", "http://localhost/");
    invalid_status.expected_statuses = vec![99];
    assert!(validate(&Config {
        endpoints: vec![invalid_status]
    })
    .is_err());

    let mut too_many_statuses = endpoint("many-statuses", "http://localhost/");
    too_many_statuses.expected_statuses = vec![200; 21];
    assert!(validate(&Config {
        endpoints: vec![too_many_statuses]
    })
    .is_err());
}

#[test]
fn config_defaults_and_unknown_fields_are_checked() {
    let dir = TempDir::new();
    let path = dir.0.join("config.json");
    fs::write(
        &path,
        r#"{"endpoints":[{"name":"demo","url":"http://localhost/"}]}"#,
    )
    .unwrap();
    assert_eq!(
        load_config(&path).unwrap().endpoints[0].expected_statuses,
        vec![200]
    );
    fs::write(
        &path,
        r#"{"endpoints":[{"name":"demo","url":"http://localhost/","misspelled":true}]}"#,
    )
    .unwrap();
    assert!(load_config(&path).is_err());
}

#[test]
fn load_config_rejects_empty_directory_and_oversized_files() {
    assert!(load_config(Path::new("")).is_err());

    let dir = TempDir::new();
    assert!(load_config(&dir.0).is_err());

    let oversized = dir.0.join("oversized.json");
    let data = vec![b' '; 1_048_577];
    fs::write(&oversized, data).unwrap();
    assert!(load_config(&oversized).is_err());
}

#[cfg(unix)]
#[test]
fn load_config_rejects_symlink_and_fifo() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new();
    let real = dir.0.join("real.json");
    fs::write(
        &real,
        r#"{"endpoints":[{"name":"demo","url":"http://localhost/"}]}"#,
    )
    .unwrap();

    let link = dir.0.join("link.json");
    symlink(&real, &link).unwrap();
    assert!(load_config(&link).is_err());

    let fifo = dir.0.join("config.fifo");
    let status = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(status.success());
    assert!(load_config(&fifo).is_err());
}

#[test]
fn report_serialization_and_overwrite_protection() {
    let (url, server) = fixture("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 0);
    let report = run(
        &Config {
            endpoints: vec![endpoint("demo", &url)],
        },
        2,
        1,
    )
    .unwrap();
    server.join().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("report.json");
    write_report(&path, &report).unwrap();
    let original = fs::read(&path).unwrap();
    let data: serde_json::Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(data["summary"]["passed"], 1);
    assert!(write_report(&path, &report).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(write_report(Path::new(""), &report).is_err());
    assert!(write_report(&dir.0.join("missing/report.json"), &report).is_err());
}

#[cfg(unix)]
#[test]
fn write_report_sets_0600_permissions_and_rejects_symlinks() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let (url, server) = fixture("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", 0);
    let report = run(
        &Config {
            endpoints: vec![endpoint("secure", &url)],
        },
        2,
        1,
    )
    .unwrap();
    server.join().unwrap();

    let dir = TempDir::new();
    let path = dir.0.join("secure-report.json");
    write_report(&path, &report).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let target = dir.0.join("target.json");
    let dangling = dir.0.join("dangling.json");
    symlink(&target, &dangling).unwrap();
    assert!(write_report(&dangling, &report).is_err());
    assert!(!target.exists());
}

#[test]
fn cli_failure_status_and_json_report() {
    let (url, server) = fixture("HTTP/1.1 500 Error\r\nContent-Length: 0\r\n\r\n", 0);
    let dir = TempDir::new();
    let config = dir.0.join("config.json");
    let report = dir.0.join("report.json");
    fs::write(
        &config,
        serde_json::json!({"endpoints":[{"name":"cli-demo","url":url}]}).to_string(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rust-service-monitor"))
        .arg(&config)
        .arg("--json")
        .arg(&report)
        .output()
        .unwrap();
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(report.exists());
    let invalid = Command::new(env!("CARGO_BIN_EXE_rust-service-monitor"))
        .arg(&config)
        .args(["--workers", "0"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
}

#[test]
fn cli_help_version_and_argument_validation() {
    let bin = env!("CARGO_BIN_EXE_rust-service-monitor");

    for flag in ["--help", "-h"] {
        let output = Command::new(bin).arg(flag).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("Usage: rust-service-monitor"));
    }

    for flag in ["--version", "-V"] {
        let output = Command::new(bin).arg(flag).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            stdout.trim(),
            concat!("rust-service-monitor ", env!("CARGO_PKG_VERSION"))
        );
    }

    let dir = TempDir::new();
    let config = dir.0.join("config.json");
    fs::write(
        &config,
        r#"{"endpoints":[{"name":"demo","url":"http://127.0.0.1:1/"}]}"#,
    )
    .unwrap();

    let invalid_invocations: Vec<Vec<String>> = vec![
        vec![],
        vec!["--help".into(), "--bogus".into()],
        vec!["--version".into(), "extra".into()],
        vec![config.to_string_lossy().into(), "--help".into()],
        vec![config.to_string_lossy().into(), "extra.json".into()],
        vec![
            config.to_string_lossy().into(),
            "--json".into(),
            "-bad".into(),
        ],
        vec![config.to_string_lossy().into(), "--json".into(), "".into()],
        vec![config.to_string_lossy().into(), "--json".into()],
        vec![
            config.to_string_lossy().into(),
            "--workers".into(),
            "1".into(),
            "--workers".into(),
            "2".into(),
        ],
        vec![
            config.to_string_lossy().into(),
            "--timeout-seconds".into(),
            "+5".into(),
        ],
    ];

    for args in invalid_invocations {
        let output = Command::new(bin).args(&args).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "expected exit 2 for args {args:?}, got {:?}",
            output.status.code()
        );
    }
}

#[test]
fn cli_success_status_and_broken_pipe_safety() {
    let bin = env!("CARGO_BIN_EXE_rust-service-monitor");

    let mut help_child = Command::new(bin)
        .arg("--help")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(help_child.stdout.take());
    let help_output = help_child.wait_with_output().unwrap();
    assert_eq!(help_output.status.code(), Some(0));
    assert!(
        !String::from_utf8_lossy(&help_output.stderr).contains("panicked"),
        "unexpected panic on broken pipe: {}",
        String::from_utf8_lossy(&help_output.stderr)
    );

    let (url, server) = fixture(
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        0,
    );
    let dir = TempDir::new();
    let config = dir.0.join("config.json");
    let report = dir.0.join("report.json");
    fs::write(
        &config,
        serde_json::json!({"endpoints":[{"name":"ok-demo","url":url}]}).to_string(),
    )
    .unwrap();

    let mut child = Command::new(bin)
        .arg(&config)
        .args(["--timeout-seconds", "2", "--workers", "1"])
        .arg("--json")
        .arg(&report)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(report.exists());
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("panicked"),
        "unexpected panic on broken pipe: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
