//! Port of the tailnet tests in the reference `tests/collect.test.ts`.

use serde_json::json;
use thm_core::tailnet::device_kind;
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
