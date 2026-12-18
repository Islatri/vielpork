#![cfg(feature = "cli")]

#[allow(dead_code)]
mod common;

use std::process::{Command, Output, Stdio};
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
