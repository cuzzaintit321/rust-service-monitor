use rust_service_monitor::{load_config, run, write_report};
use std::collections::HashSet;
use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

const USAGE: &str = "\
Rust Service Monitor
Usage: rust-service-monitor CONFIG.json [--timeout-seconds 5] [--workers 4] [--json NEW_FILE]
       rust-service-monitor --help | -h
       rust-service-monitor --version | -V
Exit: 0 all checks passed; 1 failed endpoint checks; 2 configuration/report error.";

const VERSION: &str = concat!("rust-service-monitor ", env!("CARGO_PKG_VERSION"));

fn write_stdout_line(line: &str) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    match writeln!(stdout, "{line}") {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(format!("Failed to write stdout: {error}")),
    }
}

fn execute(args: &[String]) -> Result<i32, String> {
    if args.is_empty() {
        return Err("Provide a config filename; use --help".into());
    }
    if matches!(args[0].as_str(), "--help" | "-h") {
        if args.len() > 1 {
            return Err("Unexpected arguments with --help; use --help alone".into());
        }
        write_stdout_line(USAGE)?;
        return Ok(0);
    }
    if matches!(args[0].as_str(), "--version" | "-V") {
        if args.len() > 1 {
            return Err("Unexpected arguments with --version; use --version alone".into());
        }
        write_stdout_line(VERSION)?;
        return Ok(0);
    }
    if args[0].is_empty() || args[0].starts_with('-') {
        return Err("Provide a config filename; use --help".into());
    }
    let config_path = PathBuf::from(&args[0]);
    let mut timeout = 5_u64;
    let mut workers = 4_usize;
    let mut report_path = None;
    let mut index = 1;
    let mut seen = HashSet::new();
    while index < args.len() {
        let option = &args[index];
        if !option.starts_with('-') {
            return Err(format!("Unexpected positional argument: {option}"));
        }
        if !matches!(
            option.as_str(),
            "--timeout-seconds" | "--workers" | "--json"
        ) {
            return Err(format!("Unknown option: {option}"));
        }
        if !seen.insert(option.as_str()) {
            return Err(format!("Duplicate option: {option}"));
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("Missing value for {option}"))?;
        match option.as_str() {
            "--timeout-seconds" => {
                if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("Timeout must be a positive integer".into());
                }
                timeout = value
                    .parse()
                    .map_err(|_| "Timeout must be a positive integer")?;
            }
            "--workers" => {
                if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("Workers must be a positive integer".into());
                }
                workers = value
                    .parse()
                    .map_err(|_| "Workers must be a positive integer")?;
            }
            "--json" => {
                if value.is_empty() || value.starts_with('-') {
                    return Err("Invalid report filename".into());
                }
                report_path = Some(PathBuf::from(value));
            }
            _ => unreachable!(),
        }
        index += 2;
    }
    let config = load_config(&config_path)?;
    let report = run(&config, timeout, workers)?;
    write_stdout_line("RUST SERVICE MONITOR")?;
    for result in &report.results {
        let status = result
            .status
            .map_or_else(|| "---".to_string(), |value| value.to_string());
        let line = format!(
            "[{}] {} | HTTP {} | {} ms{}",
            if result.ok { "PASS" } else { "FAIL" },
            result.name,
            status,
            result.elapsed_ms,
            result
                .error
                .as_ref()
                .map_or(String::new(), |e| format!(" | {e}"))
        );
        write_stdout_line(&line)?;
    }
    let summary_line = format!(
        "{} checked | {} passed | {} failed",
        report.summary.total, report.summary.passed, report.summary.failed
    );
    write_stdout_line(&summary_line)?;
    if let Some(path) = report_path {
        write_report(&path, &report)?;
        write_stdout_line("JSON report saved.")?;
    }
    Ok(if report.summary.failed == 0 { 0 } else { 1 })
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let code = match execute(&args) {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(io::stderr(), "Rust Service Monitor: {error}");
            2
        }
    };
    std::process::exit(code);
}
