//! Port of the tailnet tests in the reference `tests/collect.test.ts`.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use serde_json::json;
use thm_core::runner::RunLimits;
use thm_core::tailnet::{collect_tailnet_snapshot_with_limits, device_kind};
use thm_core::{parse_tailnet_status, TailnetConnectionType, TailnetDevice, TailnetSnapshot};

fn basic() -> TailnetSnapshot {
    parse_tailnet_status(
        &json!({
            "BackendState": "Running",
            "Self": {
                "ID": "self-1", "HostName": "server-one", "DNSName": "server-one.example.ts.net.", "OS": "linux",
                "Online": true, "TailscaleIPs": ["100.64.0.1"], "Tags": ["tag:server"],
            },
            "Peer": {
                "ios": {
                    "ID": "ios-1", "HostName": "localhost", "DNSName": "iphone.example.ts.net.", "OS": "iOS",
                    "Online": false, "LastSeen": "2026-08-20T12:00:00Z", "TailscaleIPs": ["100.64.0.2"],
                },
                "mac": {
                    "ID": "mac-1", "HostName": "laptop-one", "DNSName": "laptop-one.example.ts.net.", "OS": "macOS",
                    "Online": true, "TailscaleIPs": ["100.64.0.3"],
                },
            },
        })
        .to_string(),
    )
    .unwrap()
}

fn by_id<'a>(snapshot: &'a TailnetSnapshot, id: &str) -> &'a TailnetDevice {
    snapshot.devices.iter().find(|d| d.id == id).unwrap_or_else(|| panic!("no device {id}"))
}

#[test]
fn keeps_self_and_offline_peers_clickable_in_the_discovery_model() {
    let snapshot = basic();
    assert_eq!(snapshot.devices.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["self-1", "ios-1", "mac-1"]);
    assert!(!by_id(&snapshot, "ios-1").online);
}

#[test]
fn uses_magicdns_for_generic_mobile_hostnames() {
    let snapshot = basic();
    let iphone = by_id(&snapshot, "ios-1");
    assert_eq!(iphone.name, "iphone");
    assert_eq!(iphone.ssh_host, "iphone.example.ts.net");
    assert!(!iphone.supports_metrics);
}

#[test]
fn classifies_host_types_and_linux_metric_support() {
    let snapshot = basic();
    assert_eq!(snapshot.devices[0].kind, "Linux server");
    assert!(snapshot.devices[0].supports_metrics);
    assert_eq!(device_kind("android", &[]), "Android device");
}

#[test]
fn caps_tailnet_devices_before_sorting() {
    let mut peers = serde_json::Map::new();
    for i in 0..600 {
        peers.insert(format!("p{i}"), json!({ "ID": format!("id{i}"), "HostName": format!("host{i}"), "OS": "linux" }));
    }
    let snapshot = parse_tailnet_status(&json!({ "BackendState": "Running", "Peer": peers }).to_string()).unwrap();
    assert_eq!(snapshot.devices.len(), 512);
    // The first 512 peers in document order survive the cap.
    assert!(snapshot.devices.iter().any(|d| d.id == "id511"));
    assert!(!snapshot.devices.iter().any(|d| d.id == "id512"));
}

#[test]
fn extracts_direct_relay_connection_type_exit_node_key_expiry_and_daemon_version() {
    let snap = parse_tailnet_status(
        &json!({
            "BackendState": "Running",
            "Version": "1.106.4-test",
            "Self": {
                "ID": "s1", "HostName": "workstation", "DNSName": "workstation.example.ts.net.", "OS": "linux",
                "Online": true, "TailscaleIPs": ["100.64.0.1"],
            },
            "Peer": {
                "directPeer": {
                    "ID": "p1", "HostName": "core", "DNSName": "core.example.ts.net.", "OS": "linux",
                    "Online": true, "CurAddr": "198.51.100.2:41641", "Relay": "atl", "ExitNode": true,
                    "TailscaleIPs": ["100.64.0.2"], "RxBytes": 1200, "TxBytes": 3400,
                },
                "relayedPeer": {
                    "ID": "p2", "HostName": "edge", "DNSName": "edge.example.ts.net.", "OS": "linux",
                    "Online": true, "CurAddr": "", "Relay": "nyc", "Expired": true,
                    "KeyExpiry": "2026-01-01T00:00:00Z", "TailscaleIPs": ["100.64.0.3"],
                },
            },
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(snap.version.as_deref(), Some("1.106.4-test"));
    assert_eq!(by_id(&snap, "s1").connection_type, Some(TailnetConnectionType::SelfNode));
    let core = by_id(&snap, "p1");
    assert_eq!(core.connection_type, Some(TailnetConnectionType::Direct));
    assert_eq!(core.exit_node, Some(true));
    assert_eq!(core.rx_bytes, Some(1200));
    let edge = by_id(&snap, "p2");
    assert_eq!(edge.connection_type, Some(TailnetConnectionType::Relay));
    assert_eq!(edge.relay.as_deref(), Some("nyc"));
    assert_eq!(edge.key_expired, Some(true));
}

#[test]
fn offline_peers_and_sorting_are_case_insensitive() {
    let snap = parse_tailnet_status(
        &json!({
            "Peer": [
                { "ID": "b", "HostName": "bravo", "OS": "windows", "Online": true },
                { "ID": "a", "HostName": "Alpha", "OS": "linux", "Online": false },
                { "HostName": "", "DNSName": "" },
            ],
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(snap.devices.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(snap.devices[0].connection_type, Some(TailnetConnectionType::Offline));
    assert_eq!(snap.devices[0].kind, "Linux host");
    assert_eq!(snap.devices[1].kind, "Windows PC");
}

#[test]
fn tailnet_snapshot_serializes_with_reference_keys() {
    let json = serde_json::to_value(basic()).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["backendState"], "Running");
    assert_eq!(json["devices"][0]["self"], true);
    assert_eq!(json["devices"][0]["connectionType"], "self");
    assert_eq!(json["devices"][0]["supportsMetrics"], true);
    assert_eq!(json["devices"][1]["lastSeen"], "2026-08-20T12:00:00Z");
    assert!(json.get("version").is_none());
}

// --- CLI paths against fake executables ---

/// Excludes writing a fake executable (open write fd) from any concurrent
/// spawn, which would otherwise fail with ETXTBSY on Linux.
static SPAWN_LOCK: RwLock<()> = RwLock::new(());

struct FakeCli {
    dir: PathBuf,
    path: PathBuf,
}

impl FakeCli {
    fn new(body: &str) -> Self {
        let dir = private_temp_dir("thm-core-tailnet");
        let _guard = SPAWN_LOCK.write().unwrap_or_else(|e| e.into_inner());
        let path = dir.join("fake-tailscale");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fake");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake");
        FakeCli { dir, path }
    }

    fn collect(&self, limits: &RunLimits) -> (TailnetSnapshot, Duration) {
        let _guard = SPAWN_LOCK.read().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        let snapshot = collect_tailnet_snapshot_with_limits(&self.path, limits);
        (snapshot, started.elapsed())
    }
}

/// A fresh directory only this user can enter. `create` (never
/// `create_dir_all`) fails on an existing path, so a pre-planted directory or
/// symlink is never reused; a name clash retries with the next name.
fn private_temp_dir(prefix: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    loop {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{n}", std::process::id()));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create {}: {error}", dir.display()),
        }
    }
}

impl Drop for FakeCli {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn cli_limits(timeout_ms: u64) -> RunLimits {
    RunLimits { timeout: Duration::from_millis(timeout_ms), max_stdout: 4_194_304, max_stderr: 16_384 }
}

const STATUS_JSON: &str = r#"echo '{"BackendState":"Running","Self":{"ID":"s","HostName":"me","OS":"macOS"}}'"#;

#[test]
fn cli_non_zero_exit_reports_stderr_detail_or_the_exit_code() {
    let fake = FakeCli::new("echo 'failed to connect to local tailscaled; it doesn'\\''t appear to be running' >&2\nexit 1");
    let (snapshot, _) = fake.collect(&cli_limits(5_000));
    assert_eq!(snapshot.backend_state, "Unavailable");
    assert_eq!(snapshot.error, "failed to connect to local tailscaled; it doesn't appear to be running");
    assert!(snapshot.devices.is_empty());

    let silent = FakeCli::new("exit 1");
    assert_eq!(silent.collect(&cli_limits(5_000)).0.error, "tailscale exited 1");
}

/// The Tailscale.app binary is both GUI and CLI; launched from Finder (no
/// terminal) it tries to start the GUI unless `TAILSCALE_BE_CLI=1` is set:
/// "The Tailscale GUI failed to start: … (Tailscale.CLIError error 3.)", exit 0.
#[test]
fn cli_is_forced_into_cli_mode() {
    let fake = FakeCli::new(&format!(
        "if [ \"$TAILSCALE_BE_CLI\" = 1 ]; then {STATUS_JSON}; else echo 'The Tailscale GUI failed to start'; fi"
    ));
    let (snapshot, _) = fake.collect(&cli_limits(5_000));
    assert_eq!(snapshot.backend_state, "Running", "{}", snapshot.error);
    assert!(snapshot.error.is_empty(), "{}", snapshot.error);
}

#[test]
fn cli_invalid_json_is_an_invalid_backend_state() {
    let fake = FakeCli::new("echo '{not json'");
    let (snapshot, _) = fake.collect(&cli_limits(5_000));
    assert_eq!(snapshot.backend_state, "Invalid");
    assert!(snapshot.error.starts_with("Could not read tailscale status: "), "{}", snapshot.error);
    assert!(snapshot.devices.is_empty());
}

#[test]
fn cli_timeout_is_unavailable() {
    let fake = FakeCli::new("sleep 30");
    let (snapshot, elapsed) = fake.collect(&cli_limits(300));
    assert_eq!(snapshot.backend_state, "Unavailable");
    assert_eq!(snapshot.error, "tailscale status timed out");
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
}

#[test]
fn cli_overflow_names_the_stream_and_its_limit() {
    let limits = RunLimits { timeout: Duration::from_secs(5), max_stdout: 1024, max_stderr: 512 };
    let stdout = FakeCli::new("head -c 5000 /dev/zero | tr '\\000' a");
    assert_eq!(stdout.collect(&limits).0.error, "tailscale status stdout exceeded 1024 bytes");
    let stderr = FakeCli::new(&format!("{STATUS_JSON}\nhead -c 5000 /dev/zero | tr '\\000' e >&2"));
    let (snapshot, _) = stderr.collect(&limits);
    assert_eq!(snapshot.backend_state, "Unavailable");
    assert_eq!(snapshot.error, "tailscale status stderr exceeded 512 bytes");
}

#[test]
fn cli_pipe_holder_returns_promptly_with_the_parsed_snapshot() {
    let fake = FakeCli::new(&format!("sleep 30 &\n{STATUS_JSON}\nexit 0"));
    let (snapshot, elapsed) = fake.collect(&cli_limits(5_000));
    assert_eq!(snapshot.error, "");
    assert_eq!(snapshot.backend_state, "Running");
    assert_eq!(snapshot.devices.len(), 1);
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
}
