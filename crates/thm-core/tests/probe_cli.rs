//! Port of the reference "missing executables" tests, run against the
//! `thm-probe` binary with a PATH that contains nothing.

use std::process::{Command, Output};

const EMPTY_PATH: &str = "/nonexistent-empty-path";

fn probe(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_thm-probe"))
        .args(args)
        .env("PATH", EMPTY_PATH)
        // Discovery would otherwise find the real app-bundle CLI.
        .env("TAILSCALE_BIN", format!("{EMPTY_PATH}/tailscale"))
        .output()
        .expect("run thm-probe")
}

fn text(output: &Output) -> (String, String) {
    (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn a_missing_tailscale_cli_yields_a_clean_snapshot_not_a_stack_trace() {
    let output = probe(&["tailnet", "--compact"]);
    let (out, err) = text(&output);
    assert_eq!(output.status.code(), Some(0));
    let snapshot: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(snapshot["backendState"], "Unavailable");
    let error = snapshot["error"].as_str().unwrap();
    assert!(error.contains("tailscale was not found on PATH"), "{error}");
    assert!(!(out.clone() + &err).contains("No such file"));
    assert!(!error.contains('/'));
}

#[test]
fn a_missing_ssh_client_yields_a_clean_host_error_not_a_stack_trace() {
    let output = probe(&["status", "--host", "example-host", "--compact"]);
    let (out, err) = text(&output);
    assert_eq!(output.status.code(), Some(0));
    let snapshot: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(snapshot["host"].is_null());
    assert!(snapshot["error"].as_str().unwrap().contains("ssh was not found on PATH"));
    assert!(!(out + &err).contains("No such file"));
}

#[test]
fn bad_arguments_exit_2_with_usage() {
    let unknown = probe(&["--bogus"]);
    let (out, err) = text(&unknown);
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(out, "");
    assert!(err.starts_with("Unknown argument: --bogus\nUsage: thm-probe <status|tailnet>"), "{err}");

    let no_host = probe(&["status"]);
    assert_eq!(no_host.status.code(), Some(2));
    assert!(text(&no_host).1.starts_with("--host is required\nUsage:"));

    let empty_host = probe(&["--host"]);
    assert_eq!(empty_host.status.code(), Some(2));
    assert_eq!(text(&empty_host).1, "--host requires an ssh host alias\n");
}

#[test]
fn tailnet_rejects_a_host_with_exit_2() {
    for args in [["tailnet", "--host", "example-host"], ["--host", "example-host", "tailnet"]] {
        let output = probe(&args);
        let (out, err) = text(&output);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(out, "");
        assert_eq!(err, "--host is only valid with status\n");
    }
}

#[test]
fn help_prints_usage_to_stdout() {
    let output = probe(&["--help"]);
    let (out, err) = text(&output);
    assert_eq!(output.status.code(), Some(0));
    assert!(out.starts_with("Usage: thm-probe <status|tailnet> [--host <ssh-host>] [--compact]"));
    assert_eq!(err, "");
}
