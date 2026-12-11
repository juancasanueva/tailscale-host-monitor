//! macOS integrations: Terminal.app SSH sessions, desktop notifications and
//! opening the config file. Every user- or network-derived string travels as
//! an `osascript` argv item (`on run argv`), never interpolated into script
//! source, and the shell command quotes it with `quoted form of`.

use std::path::Path;
use std::process::{Command, Stdio};

use thm_core::health::plain;

/// Remote command for the btop action (`btop || htop || top`).
pub const BTOP_COMMAND: &str = "btop || htop || top";

/// Opens Terminal.app running `ssh -t -- <host> [command]`.
const TERMINAL_SCRIPT: &[&str] = &[
    "on run argv",
    "set cmd to \"ssh -t -- \" & quoted form of (item 1 of argv)",
    "if (count of argv) > 1 then set cmd to cmd & \" \" & quoted form of (item 2 of argv)",
    "tell application \"Terminal\"",
    "activate",
    "do script cmd",
    "end tell",
    "end run",
];

/// `display notification <body> with title <title>`.
const NOTIFY_SCRIPT: &[&str] = &[
    "on run argv",
    "display notification (item 2 of argv) with title (item 1 of argv)",
    "end run",
];

/// A host string safe to hand to ssh: non-empty, no leading `-`, no
/// whitespace or control characters.
pub fn valid_ssh_host(host: &str) -> bool {
    !host.is_empty() && !host.starts_with('-') && !host.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// `osascript` argv: one `-e` per script line, `--`, then the arguments.
pub fn osascript_args(script: &[&str], args: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(script.len() * 2 + args.len() + 1);
    for line in script {
        out.push("-e".to_owned());
        out.push((*line).to_owned());
    }
    out.push("--".to_owned());
    out.extend(args.iter().map(|a| (*a).to_owned()));
    out
}

/// Arguments for an SSH (`command = None`) or btop Terminal session.
pub fn terminal_args(host: &str, command: Option<&str>) -> Vec<String> {
    let mut args = vec![host];
    args.extend(command);
    osascript_args(TERMINAL_SCRIPT, &args)
}

/// Arguments for a notification; title and body pass through [`plain`].
pub fn notification_args(title: &str, body: &str) -> Vec<String> {
    osascript_args(NOTIFY_SCRIPT, &[&plain(title), &plain(body)])
}

fn spawn_detached(program: &str, args: &[String]) -> std::io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Reap in the background so no zombie is left behind.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Open Terminal.app with `ssh -t -- <host> [command]`.
pub fn open_terminal(host: &str, command: Option<&str>) -> Result<(), String> {
    if !valid_ssh_host(host) {
        return Err("Refusing an unsafe SSH target".to_owned());
    }
    spawn_detached("osascript", &terminal_args(host, command)).map_err(|e| format!("Could not run osascript: {e}"))
}

/// Post a macOS notification (Notification Center via `osascript`).
pub fn notify(title: &str, body: &str) {
    let _ = spawn_detached("osascript", &notification_args(title, body));
}

/// Open `path` in the default text editor (`open -t <path>`).
pub fn open_in_editor(path: &Path) -> Result<(), String> {
    let args = vec!["-t".to_owned(), path.to_string_lossy().into_owned()];
    spawn_detached("open", &args).map_err(|e| format!("Could not open the config: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_args_pass_host_and_command_as_argv() {
        let args = terminal_args("nas.tail.ts.net", Some(BTOP_COMMAND));
        let split = args.iter().position(|a| a == "--").expect("-- separator");
        assert_eq!(&args[split + 1..], ["nas.tail.ts.net", BTOP_COMMAND]);
        let script = args[..split].join("\n");
        assert!(!script.contains("nas.tail.ts.net"), "host must not be in the script source");
        assert!(script.contains("quoted form of (item 1 of argv)"));
        assert!(script.contains("ssh -t -- "));
    }

    #[test]
    fn ssh_without_command_has_one_argument() {
        let args = terminal_args("host", None);
        assert_eq!(args.last().map(String::as_str), Some("host"));
        assert_eq!(args[args.len() - 2], "--");
    }

    #[test]
    fn notification_text_is_sanitized_argv() {
        let args = notification_args("Server alert · <b>nas</b>", "disk\u{202e} 91%");
        let n = args.len();
        assert_eq!(args[n - 3], "--");
        assert_eq!(args[n - 2], "Server alert ·  b nas /b ");
        assert_eq!(args[n - 1], "disk 91%");
    }

    #[test]
    fn unsafe_hosts_are_rejected() {
        assert!(valid_ssh_host("nas.tail.ts.net"));
        assert!(valid_ssh_host("100.64.0.1"));
        assert!(!valid_ssh_host(""));
        assert!(!valid_ssh_host("-oProxyCommand=x"));
        assert!(!valid_ssh_host("a b"));
        assert!(!valid_ssh_host("a\nb"));
    }
}
