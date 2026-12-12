//! macOS integrations: desktop notifications and opening the config file.
//! Every user- or network-derived string travels as an `osascript` argv item
//! (`on run argv`), never interpolated into script source. SSH and btop
//! sessions run in the app's own terminal pane (`terminal`).

use std::path::Path;
use std::process::{Command, Stdio};

use thm_core::health::plain;

/// Remote command for the btop action: btop, else htop, else top.
///
/// `ssh host cmd` runs a non-login shell that skips the profile setting the
/// locale, and btop exits without UTF-8 ("No UTF-8 locale detected!"), so
/// it gets `C.UTF-8`. `env` keeps this valid in bash, zsh and fish.
pub const BTOP_COMMAND: &str = "env LC_ALL=C.UTF-8 btop || htop || top";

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

    /// `ssh host 'cmd'` runs in a non-login shell, which skips the profile
    /// that sets the locale, and btop refuses to start without UTF-8
    /// ("No UTF-8 locale detected!"). Fakes stand in for the real tools.
    #[test]
    fn btop_starts_without_a_remote_locale() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("thm-btop-locale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = |name: &str, body: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        fake("btop", r#"case "$LC_ALL$LC_CTYPE$LANG" in *UTF-8*|*utf8*) echo btop-ran ;; *) echo 'No UTF-8 locale detected!' >&2; exit 1 ;; esac"#);
        fake("htop", "echo htop-ran");
        fake("top", "echo top-ran");

        let out = Command::new("/bin/sh")
            .args(["-c", BTOP_COMMAND])
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
            .output()
            .expect("run sh");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "btop-ran", "stderr: {}", String::from_utf8_lossy(&out.stderr));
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
