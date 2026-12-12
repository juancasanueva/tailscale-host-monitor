//! Tailnet discovery from the local `tailscale status --json`.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::clock::now_iso8601;
use crate::js;
use crate::model::{TailnetConnectionType, TailnetDevice, TailnetSnapshot};
use crate::runner::{run_bounded_env, spawn_failure, RunLimits};

pub const TAILSCALE_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_TAILSCALE_STDOUT_BYTES: usize = 4_194_304; // 4 MiB
pub const MAX_TAILSCALE_STDERR_BYTES: usize = 16_384;
pub const MAX_DEVICES: usize = 512;

/// Production budgets for one `tailscale status --json` run.
pub const TAILSCALE_LIMITS: RunLimits = RunLimits {
    timeout: TAILSCALE_TIMEOUT,
    max_stdout: MAX_TAILSCALE_STDOUT_BYTES,
    max_stderr: MAX_TAILSCALE_STDERR_BYTES,
};

/// The CLI shipped inside the macOS Tailscale app bundle.
pub const MACOS_APP_CLI: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
/// Homebrew locations; GUI apps do not inherit the shell's Homebrew PATH.
pub const HOMEBREW_CLIS: [&str; 2] = ["/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"];
/// Environment variable that overrides CLI discovery.
pub const TAILSCALE_BIN_ENV: &str = "TAILSCALE_BIN";
/// The Tailscale.app binary is both the GUI and the CLI. Started without a
/// terminal (e.g. by an app launched from Finder) it tries to start the GUI
/// and prints "The Tailscale GUI failed to start"; this forces CLI mode.
/// Other `tailscale` binaries ignore it.
pub const TAILSCALE_CLI_MODE_ENV: (&str, &str) = ("TAILSCALE_BE_CLI", "1");

const INSTALL_HINT: &str = "Install the Tailscale app or set TAILSCALE_BIN to discover nodes";

fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().map(js::string).filter(|s| !s.is_empty()).collect(),
        _ => Vec::new(),
    }
}

fn clean_dns_name(value: Option<&Value>) -> String {
    js::string_or(value, "").trim_end_matches('.').to_owned()
}

fn dns_short_name(dns_name: &str) -> String {
    dns_name.trim_end_matches('.').split('.').next().unwrap_or("").to_owned()
}

fn clean_timestamp(value: Option<&Value>) -> String {
    let raw = js::string_or(value, "");
    if raw.starts_with("0001-") { String::new() } else { raw }
}

/// Human-readable device class from the Tailscale OS string and ACL tags.
pub fn device_kind(os_value: &str, tags: &[String]) -> String {
    let os = if os_value.is_empty() { "unknown".to_owned() } else { os_value.to_lowercase() };
    let tagged_server = tags.iter().any(|tag| tag.to_lowercase() == "tag:server");
    match os.as_str() {
        "linux" if tagged_server => "Linux server".to_owned(),
        "linux" => "Linux host".to_owned(),
        "macos" | "darwin" => "Mac".to_owned(),
        "windows" => "Windows PC".to_owned(),
        "ios" => "iPhone / iPad".to_owned(),
        "android" => "Android device".to_owned(),
        "unknown" => "Unknown device".to_owned(),
        _ => os_value.to_owned(),
    }
}

fn connection_type_for(is_self: bool, online: bool, cur_addr: &str, relay: &str) -> TailnetConnectionType {
    if is_self {
        TailnetConnectionType::SelfNode
    } else if !online {
        TailnetConnectionType::Offline
    } else if !cur_addr.is_empty() {
        TailnetConnectionType::Direct
    } else if !relay.is_empty() {
        TailnetConnectionType::Relay
    } else {
        TailnetConnectionType::Direct
    }
}

fn parse_device(source: &Value, is_self: bool) -> Option<TailnetDevice> {
    let field = |key: &str| js::get(source, key);
    let id = js::first_truthy(&[field("ID"), field("StableID")], "");
    let host_name = js::string_or(field("HostName"), "");
    let dns_name = clean_dns_name(field("DNSName"));
    let dns_short = dns_short_name(&dns_name);
    let generic_host_name = host_name.is_empty() || host_name.to_lowercase() == "localhost";
    let name = if generic_host_name {
        [&dns_short, &host_name, &id]
            .into_iter()
            .find(|s| !s.is_empty())
            .cloned()
            .unwrap_or_default()
    } else {
        host_name.clone()
    };
    if id.is_empty() && name.is_empty() {
        return None;
    }
    let os = js::string_or(field("OS"), "unknown");
    let online = js::truthy(field("Online"));
    let relay = js::string_or(field("Relay"), "");
    let cur_addr = js::string_or(field("CurAddr"), "");
    let tags = strings(field("Tags"));
    let counter = |key: &str| {
        let n = js::number(field(key));
        if n.is_finite() && n > 0.0 { n as u64 } else { 0 }
    };
    let ssh_host = [&dns_name, &host_name, &name]
        .into_iter()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_default();

    Some(TailnetDevice {
        id: if id.is_empty() { format!("{dns_name}|{host_name}") } else { id },
        kind: device_kind(&os, &tags),
        supports_metrics: os.to_lowercase() == "linux",
        connection_type: Some(connection_type_for(is_self, online, &cur_addr, &relay)),
        name,
        host_name,
        dns_name,
        os,
        online,
        ips: strings(field("TailscaleIPs")),
        tags,
        last_seen: clean_timestamp(field("LastSeen")),
        active: js::truthy(field("Active")),
        is_self,
        ssh_host,
        relay: Some(relay),
        cur_addr: Some(cur_addr),
        exit_node: Some(js::truthy(field("ExitNode"))),
        exit_node_option: Some(js::truthy(field("ExitNodeOption"))),
        key_expiry: Some(clean_timestamp(field("KeyExpiry"))),
        key_expired: Some(js::truthy(field("Expired"))),
        rx_bytes: Some(counter("RxBytes")),
        tx_bytes: Some(counter("TxBytes")),
    })
}

/// Parse `tailscale status --json` output. Fails only on invalid JSON.
pub fn parse_tailnet_status(raw: &str) -> anyhow::Result<TailnetSnapshot> {
    let parsed: Value = serde_json::from_str(raw)?;
    let mut devices = Vec::new();
    if let Some(self_device) = js::get(&parsed, "Self").and_then(|v| parse_device(v, true)) {
        devices.push(self_device);
    }

    let peers: Vec<&Value> = match js::get(&parsed, "Peer") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(map)) => map.values().collect(),
        _ => Vec::new(),
    };
    for peer in peers {
        // Cap before the sort so an oversized peer map never materializes fully.
        if devices.len() >= MAX_DEVICES {
            break;
        }
        if let Some(device) = parse_device(peer, false) {
            devices.push(device);
        }
    }

    devices.sort_by(|a, b| {
        b.is_self
            .cmp(&a.is_self)
            .then_with(|| js::locale_compare_base(&a.name, &b.name))
    });

    let version = js::string_or(js::get(&parsed, "Version"), "");
    Ok(TailnetSnapshot {
        schema_version: 1,
        generated_at: now_iso8601(),
        backend_state: js::string_or(js::get(&parsed, "BackendState"), "Unknown"),
        devices,
        error: String::new(),
        version: (!version.is_empty()).then_some(version),
    })
}

fn unavailable(backend_state: &str, error: String) -> TailnetSnapshot {
    TailnetSnapshot {
        schema_version: 1,
        generated_at: now_iso8601(),
        backend_state: backend_state.to_owned(),
        devices: Vec::new(),
        error,
        version: None,
    }
}

/// Locate the Tailscale CLI from explicit inputs (testable core of
/// [`resolve_tailscale_cli`]): `TAILSCALE_BIN`, the macOS app bundle, PATH,
/// then Homebrew prefixes; falls back to bare `tailscale`.
pub fn resolve_tailscale_cli_with(
    env_bin: Option<OsString>,
    path_var: Option<OsString>,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(bin) = env_bin.filter(|bin| !bin.is_empty()) {
        return PathBuf::from(bin);
    }
    if exists(Path::new(MACOS_APP_CLI)) {
        return PathBuf::from(MACOS_APP_CLI);
    }
    if let Some(path_var) = path_var {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("tailscale");
            if exists(&candidate) {
                return candidate;
            }
        }
    }
    HOMEBREW_CLIS
        .iter()
        .map(PathBuf::from)
        .find(|candidate| exists(candidate))
        .unwrap_or_else(|| PathBuf::from("tailscale"))
}

/// Locate the Tailscale CLI for this process.
pub fn resolve_tailscale_cli() -> PathBuf {
    resolve_tailscale_cli_with(env::var_os(TAILSCALE_BIN_ENV), env::var_os("PATH"), |p| p.is_file())
}

/// Run `tailscale status --json` (blocking) and parse it. Never panics;
/// failures become an `Unavailable` or `Invalid` snapshot with an error.
pub fn collect_tailnet_snapshot() -> TailnetSnapshot {
    collect_tailnet_snapshot_with(&resolve_tailscale_cli())
}

/// [`collect_tailnet_snapshot`] with an explicit CLI path.
pub fn collect_tailnet_snapshot_with(program: &Path) -> TailnetSnapshot {
    collect_tailnet_snapshot_with_limits(program, &TAILSCALE_LIMITS)
}

/// [`collect_tailnet_snapshot_with`] with explicit budgets.
pub fn collect_tailnet_snapshot_with_limits(program: &Path, limits: &RunLimits) -> TailnetSnapshot {
    let run = match run_bounded_env(program, &["status", "--json"], &[TAILSCALE_CLI_MODE_ENV], limits) {
        Ok(run) => run,
        Err(error) => return unavailable("Unavailable", spawn_failure("tailscale", &error, INSTALL_HINT)),
    };

    let read_error = [("stdout", &run.stdout), ("stderr", &run.stderr)]
        .into_iter()
        .find_map(|(stream, text)| text.read_error.as_ref().map(|error| (stream, error)));
    let error = if run.stdout.overflow {
        Some(format!("tailscale status stdout exceeded {} bytes", limits.max_stdout))
    } else if run.stderr.overflow {
        Some(format!("tailscale status stderr exceeded {} bytes", limits.max_stderr))
    } else if let Some((stream, error)) = read_error {
        Some(format!("tailscale status {stream} read failed: {}", js::squash(error, 160)))
    } else if run.timed_out {
        Some("tailscale status timed out".to_owned())
    } else if !run.success() {
        let detail = js::squash(&run.stderr.text, 240);
        Some(if detail.is_empty() { format!("tailscale exited {}", run.exit_label()) } else { detail })
    } else {
        None
    };
    if let Some(error) = error {
        return unavailable("Unavailable", error);
    }

    match parse_tailnet_status(&run.stdout.text) {
        Ok(snapshot) => snapshot,
        Err(error) => unavailable("Invalid", format!("Could not read tailscale status: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_tailscale_bin_override() {
        let cli = resolve_tailscale_cli_with(Some("/custom/ts".into()), None, |_| true);
        assert_eq!(cli, PathBuf::from("/custom/ts"));
    }

    #[test]
    fn falls_back_to_the_macos_app_bundle_cli() {
        let cli = resolve_tailscale_cli_with(Some("".into()), Some("/usr/bin".into()), |p| p == Path::new(MACOS_APP_CLI));
        assert_eq!(cli, PathBuf::from(MACOS_APP_CLI));
    }

    #[test]
    fn searches_path_then_homebrew_then_bare_name() {
        let on_path = resolve_tailscale_cli_with(None, Some("/a:/b".into()), |p| p == Path::new("/b/tailscale"));
        assert_eq!(on_path, PathBuf::from("/b/tailscale"));
        let brew = resolve_tailscale_cli_with(None, Some("/a".into()), |p| p == Path::new("/usr/local/bin/tailscale"));
        assert_eq!(brew, PathBuf::from("/usr/local/bin/tailscale"));
        let bare = resolve_tailscale_cli_with(None, None, |_| false);
        assert_eq!(bare, PathBuf::from("tailscale"));
    }

    #[test]
    fn missing_cli_yields_clean_unavailable_snapshot() {
        let snapshot = collect_tailnet_snapshot_with(Path::new("/nonexistent-empty-path/tailscale"));
        assert_eq!(snapshot.backend_state, "Unavailable");
        assert!(snapshot.error.contains("tailscale was not found on PATH"), "{}", snapshot.error);
        assert!(!snapshot.error.contains('/'));
        assert!(snapshot.devices.is_empty());
    }

    #[test]
    fn invalid_json_is_an_error() {
        assert!(parse_tailnet_status("{not json").is_err());
    }

    #[test]
    fn zero_timestamps_and_negative_counters_are_cleared() {
        let snap = parse_tailnet_status(
            r#"{"Self":{"ID":"s","HostName":"h","OS":"linux","LastSeen":"0001-01-01T00:00:00Z","KeyExpiry":"0001-01-01T00:00:00Z","RxBytes":-5}}"#,
        )
        .unwrap();
        let device = &snap.devices[0];
        assert_eq!(device.last_seen, "");
        assert_eq!(device.key_expiry.as_deref(), Some(""));
        assert_eq!(device.rx_bytes, Some(0));
        assert_eq!(snap.backend_state, "Unknown");
        assert_eq!(snap.version, None);
    }
}
