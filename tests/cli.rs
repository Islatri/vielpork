#![cfg(feature = "cli")]

#[allow(dead_code)]
mod common;

use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{HttpResponse, TempDir, TestServer};

fn run_with_timeout(command: &mut Command) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn vielpork-cli");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if child.try_wait().expect("poll child").is_some() {
            return child.wait_with_output().expect("collect child output");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let output = child.wait_with_output().expect("collect killed output");
            panic!(
                "vielpork-cli did not finish in time; stdout: {}, stderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn cli_downloads_a_file_and_exits_successfully() {
    let server = TestServer::start(|_request| HttpResponse::ok("cli body"));
    let dir = TempDir::new();
    let url = server.url("/cli.txt");
    let save_dir = dir.path().to_string_lossy().to_string();

    let output = run_with_timeout(Command::new(env!("CARGO_BIN_EXE_vielpork-cli")).args([
        "download",
        &url,
        "--save-dir",
        &save_dir,
        "--timeout",
        "15",
        "--concurrency",
        "1",
        "--retries",
        "0",
        "--user-agent",
        "vielpork-test",
        "--verbose",
    ]));
    assert!(
        output.status.success(),
        "cli failed; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("cli.txt")).unwrap(),
        "cli body"
    );
}

#[test]
fn cli_fails_with_non_zero_exit_code_on_http_error() {
    let server = TestServer::start(|_request| HttpResponse::status(404, "not found"));
    let dir = TempDir::new();
    let url = server.url("/missing.txt");
    let save_dir = dir.path().to_string_lossy().to_string();

    let output = run_with_timeout(Command::new(env!("CARGO_BIN_EXE_vielpork-cli")).args([
        "download",
        &url,
        "--save-dir",
        &save_dir,
        "--timeout",
        "15",
        "--concurrency",
        "1",
        "--retries",
        "0",
    ]));
    assert!(
        !output.status.success(),
        "cli unexpectedly succeeded; stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined.contains("404"),
        "output should mention the HTTP status; got: {combined}"
    );
    assert!(!dir.join("missing.txt").exists());
}

#[test]
fn cli_help_lists_new_range_and_rate_options() {
    let binary = env!("CARGO_BIN_EXE_vielpork-cli");
    for args in [vec!["--help"], vec!["download", "--help"]] {
        let output = run_with_timeout(Command::new(binary).args(&args));
        assert!(output.status.success(), "help failed for {args:?}");
        let help = String::from_utf8_lossy(&output.stdout);
        for flag in [
            "--resume",
            "--no-range",
            "--chunk-size",
            "--rate-limit",
            "--per-connection-rate-limit",
            "--retry-base-delay-ms",
            "--retry-max-delay-ms",
        ] {
            assert!(
                help.contains(flag),
                "help for {args:?} missing {flag}:\n{help}"
            );
        }
    }
}

#[test]
fn cli_resume_flag_appends_partial_file_using_range() {
    let seen_ranges = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let seen = Arc::clone(&seen_ranges);
    let server = TestServer::start(move |request| {
        let range = request.header("range").map(str::to_string);
        seen.lock().unwrap().push(range.clone());
        match range.as_deref() {
            Some("bytes=5-") => {
                HttpResponse::status(206, " world").header("Content-Range", "bytes 5-10/11")
            }
            None => HttpResponse::ok("hello world"),
            _ => HttpResponse::status(416, "unexpected range"),
        }
    });
    let dir = TempDir::new();
    std::fs::write(dir.join("resume.txt"), "hello").unwrap();
    let url = server.url("/resume.txt");
    let save_dir = dir.path().to_string_lossy().to_string();

    let output = run_with_timeout(Command::new(env!("CARGO_BIN_EXE_vielpork-cli")).args([
        "download",
        &url,
        "--save-dir",
        &save_dir,
        "--timeout",
        "15",
        "--concurrency",
        "1",
        "--retries",
        "0",
        "--resume",
    ]));
    assert!(
        output.status.success(),
        "cli failed; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("resume.txt")).unwrap(),
        "hello world"
    );
    assert!(
        seen_ranges
            .lock()
            .unwrap()
            .iter()
            .any(|range| range.as_deref() == Some("bytes=5-")),
        "--resume did not send the expected Range request"
    );
}

#[test]
fn cli_config_get_unknown_key_exits_nonzero() {
    let output = run_with_timeout(Command::new(env!("CARGO_BIN_EXE_vielpork-cli")).args([
        "config",
        "get",
        "definitely_unknown_key_xyz",
    ]));
    assert!(
        !output.status.success(),
        "unknown config key unexpectedly succeeded"
    );
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("Unknown config key"), "got: {combined}");
}

#[test]
fn cli_rejects_resume_with_no_range_before_network() {
    let output = run_with_timeout(Command::new(env!("CARGO_BIN_EXE_vielpork-cli")).args([
        "download",
        "http://127.0.0.1:1/never-requested",
        "--resume",
        "--no-range",
    ]));
    assert!(!output.status.success());
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined.contains("--resume cannot be combined with --no-range"),
        "got: {combined}"
    );
}
