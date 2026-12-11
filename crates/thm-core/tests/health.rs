//! Health rules, host roll-up, active issues, fleet worst, and notifications,
//! ported from the reference `Panel.qml` (hostRows, tailnetRows,
//! containerState, summaryFor, activeIssuesFor, worstState, maybeNotify,
//! summaryForSnapshot, describeProblems).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thm_core::clock::format_iso8601;
use thm_core::config::MuteSet;
use thm_core::health::{
    active_issues, active_issues_with, describe_problems_with, notification_for_with, partial_row_with,
    summarize_host_with, summary_for_snapshot_with, Transition, RECOVERED_BODY, container_detail, container_rows, container_state, container_warning_id, describe_problems,
    fleet_worst, format_bytes, format_uptime, host_rows, indicator_level, key_expiry_info, level_for,
    notification_for, partial_row, plain, summarize_host, summary_for_snapshot, tailnet_issue, tailnet_rows, to_fixed,
    transition_title, display_metric_detail, HealthRow, HostContext, HostNotification, Issue, Level, NotificationDedupe, TailnetScan,
};
use thm_core::model::{
    ContainerMetrics, ContainerRuntime, DiskMetrics, HostMetrics, ServerSnapshot, TailnetConnectionType,
    TailnetDevice,
};

const DAY: u64 = 86_400;

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

fn host() -> HostMetrics {
    HostMetrics {
        hostname: "alpha".into(),
        cpu_count: 4,
        load1: 0.1,
        load5: 0.1,
        load15: 0.1,
        uptime_seconds: 3 * DAY + 3600,
        mem_total_bytes: 100,
        mem_used_bytes: 10,
        mem_available_bytes: 90,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
        disks: vec![disk("/", 10, 100)],
        net_rx_bytes: 1024,
        net_tx_bytes: 2048,
        cpu_ticks_total: None,
        cpu_ticks_idle: None,
        os_name: None,
        kernel: None,
        cpu_temp_c: None,
        failed_units: None,
    }
}

fn disk(mount: &str, used: u64, total: u64) -> DiskMetrics {
    DiskMetrics {
        mount: mount.into(),
        total_bytes: total,
        used_bytes: used,
        avail_bytes: total.saturating_sub(used),
        source: None,
        fstype: None,
        shared_mounts: None,
    }
}

fn container(name: &str, runtime: Option<ContainerRuntime>, state: &str, health: &str, oom: bool) -> ContainerMetrics {
    ContainerMetrics {
        name: name.into(),
        runtime,
        image: "img".into(),
        status: format!("{state} status"),
        state: state.into(),
        health: health.into(),
        restarts: 0,
        started_at: String::new(),
        oom_killed: oom,
        cpu_percent: None,
        mem_usage_bytes: None,
        mem_limit_bytes: None,
        mem_percent: None,
        net_io: String::new(),
        block_io: String::new(),
        pids: None,
        vcpus: None,
    }
}

fn snap(host: Option<HostMetrics>, containers: Vec<ContainerMetrics>, error: &str) -> ServerSnapshot {
    ServerSnapshot {
        schema_version: 1,
        generated_at: "2027-01-15T08:00:00.000Z".into(),
        ssh_host: "alpha".into(),
        host,
        containers,
        error: error.into(),
        rtt_ms: Some(20),
        partial: None,
    }
}

fn healthy() -> ServerSnapshot {
    snap(Some(host()), vec![], "")
}

fn hot_disk() -> ServerSnapshot {
    snap(Some(HostMetrics { disks: vec![disk("/", 90, 100)], ..host() }), vec![], "")
}

fn device(online: bool) -> TailnetDevice {
    TailnetDevice {
        id: "n1".into(),
        name: "alpha".into(),
        host_name: "alpha".into(),
        dns_name: "alpha.example.ts.net".into(),
        os: "linux".into(),
        kind: "Linux host".into(),
        online,
        ips: vec!["fd7a:115c::1".into(), "100.64.0.1".into()],
        tags: vec![],
        last_seen: String::new(),
        active: true,
        is_self: false,
        ssh_host: "alpha.example.ts.net".into(),
        supports_metrics: true,
        relay: Some("fra".into()),
        cur_addr: Some(if online { "1.2.3.4:41641".into() } else { String::new() }),
        connection_type: Some(if online { TailnetConnectionType::Direct } else { TailnetConnectionType::Offline }),
        exit_node: Some(false),
        exit_node_option: Some(false),
        key_expiry: Some(String::new()),
        key_expired: Some(false),
        rx_bytes: Some(0),
        tx_bytes: Some(0),
    }
}

fn expiring_in(offset: Duration) -> TailnetDevice {
    TailnetDevice { key_expiry: Some(format_iso8601(now() + offset)), ..device(true) }
}

fn expired_ago(offset: Duration) -> TailnetDevice {
    TailnetDevice { key_expiry: Some(format_iso8601(now() - offset)), ..device(true) }
}

fn mutes(entries: &[(&str, &str)]) -> MuteSet {
    let mut set = MuteSet::default();
    for (host, id) in entries {
        set.toggle(host, id);
    }
    set
}

fn ctx<'a>(device: Option<&'a TailnetDevice>, snapshot: Option<&'a ServerSnapshot>, mutes: &'a MuteSet) -> HostContext<'a> {
    HostContext {
        host: "alpha",
        device,
        tailnet: TailnetScan { initial_scan_complete: true, error: "" },
        snapshot,
        fetch_failed: false,
        mutes,
        now: now(),
    }
}

fn row<'a>(rows: &'a [HealthRow], id: &str) -> &'a HealthRow {
    rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no row {id} in {rows:?}"))
}

fn ids(rows: &[HealthRow]) -> Vec<&str> {
    rows.iter().map(|r| r.id.as_str()).collect()
}

fn issue(id: &str, state: Level, label: &str) -> Issue {
    Issue { host: "alpha".into(), id: id.into(), state, label: label.into() }
}

// ---- formatting helpers ----

#[test]
fn level_for_uses_inclusive_thresholds_and_unknown_for_non_finite() {
    assert_eq!(level_for(0.69, 0.7, 1.0), Level::Pass);
    assert_eq!(level_for(0.7, 0.7, 1.0), Level::Warn);
    assert_eq!(level_for(0.99, 0.7, 1.0), Level::Warn);
    assert_eq!(level_for(1.0, 0.7, 1.0), Level::Fail);
    assert_eq!(level_for(f64::NAN, 0.7, 1.0), Level::Unknown);
    assert_eq!(level_for(f64::INFINITY, 0.7, 1.0), Level::Unknown);
}

#[test]
fn format_bytes_matches_reference_rounding() {
    assert_eq!(format_bytes(0.0), "0 B");
    assert_eq!(format_bytes(512.0), "512 B");
    assert_eq!(format_bytes(1536.0), "1.5 KiB");
    assert_eq!(format_bytes(10.0 * 1024.0), "10 KiB");
    assert_eq!(format_bytes(15.6 * 1024.0), "16 KiB");
    assert_eq!(format_bytes(1024f64.powi(4)), "1 TiB");
    assert_eq!(format_bytes(2048.0 * 1024f64.powi(4)), "2048 TiB");
}

#[test]
fn format_uptime_shows_days_hours_or_hours_minutes() {
    assert_eq!(format_uptime(3 * DAY + 3600), "3d 1h");
    assert_eq!(format_uptime(3900), "1h 5m");
    assert_eq!(format_uptime(59), "0h 0m");
}

#[test]
fn to_fixed_rounds_exact_ties_up_like_javascript() {
    assert_eq!(to_fixed(0.125, 2), "0.13");
    assert_eq!(to_fixed(0.25, 1), "0.3");
    assert_eq!(to_fixed(2.5, 0), "3");
    assert_eq!(to_fixed(1.005, 2), "1.00", "1.005 is below the tie in binary");
    assert_eq!(to_fixed(7.0, 2), "7.00");
}

#[test]
fn plain_strips_markup_controls_and_bidi_and_caps_at_200() {
    assert_eq!(plain("<b>x&y</b>\u{1b}[1m\u{202e}z\u{2066}"), " b x y /b [1mz");
    assert_eq!(plain(&"a".repeat(300)).len(), 200);
}

// ---- hostRows ----

#[test]
fn host_rows_use_reference_ids_and_order() {
    let rows = host_rows(&HostMetrics { failed_units: Some(vec!["x.service".into()]), ..host() }, None, 0.0);
    assert_eq!(ids(&rows), vec!["cpu", "mem", "disk-/", "net", "uptime", "systemd-failed"]);
}

#[test]
fn cpu_row_judges_load5_per_core_at_0_7_and_1_0() {
    let at = |load5: f64, cpu_count: u32| row(&host_rows(&HostMetrics { load5, cpu_count, ..host() }, None, 0.0), "cpu").clone();
    assert_eq!(at(6.9, 10).level, Level::Pass);
    assert_eq!(at(7.0, 10).level, Level::Warn);
    assert_eq!(at(9.99, 10).level, Level::Warn);
    assert_eq!(at(10.0, 10).level, Level::Fail);
    assert_eq!(at(20.0, 10).value, 1.0, "value is capped at 1");
    let zero_cores = at(50.0, 0);
    assert_eq!((zero_cores.level, zero_cores.value), (Level::Pass, 0.0));
    let cpu = at(7.0, 10);
    assert_eq!(cpu.label, "CPU load");
    assert_eq!(cpu.detail, "1m 0.10 · 5m 7.00 · 15m 0.10 · 10 cores");
    assert_eq!(cpu.value, 0.7);
}

#[test]
fn mem_row_judges_used_minus_available_at_0_75_and_0_85() {
    let at = |available: u64, total: u64| {
        row(&host_rows(&HostMetrics { mem_available_bytes: available, mem_total_bytes: total, ..host() }, None, 0.0), "mem")
            .clone()
    };
    assert_eq!(at(26, 100).level, Level::Pass);
    assert_eq!(at(25, 100).level, Level::Warn);
    assert_eq!(at(16, 100).level, Level::Warn);
    assert_eq!(at(15, 100).level, Level::Fail);
    let empty = at(0, 0);
    assert_eq!((empty.level, empty.value), (Level::Pass, 0.0), "total 0 → fraction 0");
    let mem = at(25, 100);
    assert_eq!((mem.label.as_str(), mem.detail.as_str(), mem.value), ("Memory", "75 B / 100 B", 0.75));
    let swapping = host_rows(&HostMetrics { swap_used_bytes: 5, ..host() }, None, 0.0);
    assert_eq!(row(&swapping, "mem").detail, "10 B / 100 B · swap 5 B");
}

#[test]
fn disk_rows_are_per_mount_and_judged_at_0_7_and_0_8() {
    let rows = host_rows(
        &HostMetrics {
            disks: vec![disk("/", 69, 100), disk("/srv", 70, 100), disk("/data", 79, 100), disk("/vault", 80, 100), disk("/z", 0, 0)],
            ..host()
        },
        None,
        0.0,
    );
    assert_eq!(row(&rows, "disk-/").level, Level::Pass);
    assert_eq!(row(&rows, "disk-/srv").level, Level::Warn);
    assert_eq!(row(&rows, "disk-/data").level, Level::Warn);
    assert_eq!(row(&rows, "disk-/vault").level, Level::Fail);
    assert_eq!((row(&rows, "disk-/z").level, row(&rows, "disk-/z").value), (Level::Pass, 0.0));
    let vault = row(&rows, "disk-/vault");
    assert_eq!((vault.label.as_str(), vault.detail.as_str(), vault.value), ("Disk /vault", "80 B / 100 B", 0.8));
    assert_eq!(vault.tooltip, "");
}

#[test]
fn shared_pool_disk_row_counts_members_in_label() {
    let pool = DiskMetrics {
        fstype: Some("btrfs".into()),
        shared_mounts: Some(vec!["/home".into(), "/var".into()]),
        ..disk("/", 50, 100)
    };
    let rows = host_rows(&HostMetrics { disks: vec![pool], ..host() }, None, 0.0);
    let root = row(&rows, "disk-/");
    assert_eq!(root.label, "Disk / +2");
    assert_eq!(root.detail, "50 B / 100 B · btrfs");
    assert_eq!(root.tooltip, "btrfs · 3 volumes on one filesystem\n/\n/home\n/var");
}

#[test]
fn failed_systemd_units_warn_only_when_present() {
    let rows = host_rows(&HostMetrics { failed_units: Some(vec!["nginx.service".into(), "x.timer".into()]), ..host() }, None, 0.0);
    let failed = row(&rows, "systemd-failed");
    assert_eq!((failed.level, failed.label.as_str()), (Level::Warn, "Systemd"));
    assert_eq!(failed.detail, "2 failed units · nginx.service");
    assert_eq!(failed.tooltip, "2 failed systemd units\nnginx.service\nx.timer");
    let one = host_rows(&HostMetrics { failed_units: Some(vec!["a.service".into()]), ..host() }, None, 0.0);
    assert_eq!(row(&one, "systemd-failed").detail, "1 failed unit · a.service");
    assert!(!ids(&host_rows(&host(), None, 0.0)).contains(&"systemd-failed"));
    assert!(!ids(&host_rows(&HostMetrics { failed_units: Some(vec![]), ..host() }, None, 0.0)).contains(&"systemd-failed"));
}

#[test]
fn net_and_uptime_rows_always_pass() {
    let rows = host_rows(&host(), None, 0.0);
    let net = row(&rows, "net");
    assert_eq!((net.level, net.label.as_str(), net.detail.as_str()), (Level::Pass, "Network", "rx 1 KiB · tx 2 KiB total"));
    let uptime = row(&rows, "uptime");
    assert_eq!((uptime.level, uptime.detail.as_str()), (Level::Pass, "3d 1h · alpha"));
}

#[test]
fn net_row_shows_rates_when_previous_and_elapsed_allow() {
    let prev = HostMetrics { net_rx_bytes: 0, net_tx_bytes: 1548, ..host() };
    let rows = host_rows(&host(), Some(&prev), 10.0);
    assert_eq!(row(&rows, "net").detail, "↓ 102 B/s · ↑ 50 B/s");
    let reset = HostMetrics { net_rx_bytes: 999_999, ..host() };
    assert_eq!(row(&host_rows(&host(), Some(&reset), 10.0), "net").detail, "rx 1 KiB · tx 2 KiB total");
    assert_eq!(row(&host_rows(&host(), Some(&prev), 0.0), "net").detail, "rx 1 KiB · tx 2 KiB total");
}

// ---- tailnetRows / keyExpiryInfo ----

#[test]
fn key_expiry_info_fails_when_expired_and_warns_within_14_days() {
    let info = |d: &TailnetDevice| {
        let k = key_expiry_info(Some(d), now());
        (k.level, k.text)
    };
    assert_eq!(info(&device(true)), (Level::Pass, String::new()), "expiry disabled");
    let expired_flag = TailnetDevice { key_expired: Some(true), ..expiring_in(Duration::from_secs(100 * DAY)) };
    assert_eq!(info(&expired_flag), (Level::Fail, "Key expired".into()));
    assert_eq!(info(&expiring_in(Duration::ZERO)), (Level::Fail, "Key expired".into()), "ceil(0) <= 0");
    assert_eq!(info(&expired_ago(Duration::from_secs(DAY))), (Level::Fail, "Key expired".into()));
    assert_eq!(info(&expiring_in(Duration::from_secs(DAY / 2))), (Level::Warn, "Key expires in 1d".into()));
    assert_eq!(info(&expiring_in(Duration::from_secs(14 * DAY))), (Level::Warn, "Key expires in 14d".into()));
    assert_eq!(
        info(&expiring_in(Duration::from_secs(14 * DAY) + Duration::from_millis(1))),
        (Level::Pass, "Expires in 15d".into())
    );
    let garbage = TailnetDevice { key_expiry: Some("soon".into()), ..device(true) };
    assert_eq!(info(&garbage), (Level::Pass, String::new()));
    assert_eq!(key_expiry_info(None, now()).text, "");
}

#[test]
fn tailnet_rows_for_an_online_direct_device() {
    let d = TailnetDevice { tags: vec!["tag:server".into(), "tag:prod".into()], ..expiring_in(Duration::from_secs(90 * DAY)) };
    let rows = tailnet_rows(Some(&d), "alpha", now());
    assert_eq!(
        ids(&rows),
        vec!["tailscale-status", "tailscale-link", "device-type", "tailscale-ip", "magic-dns", "tailscale-key-expiry", "tailscale-tags"]
    );
    let detail = |id: &str| (row(&rows, id).level, row(&rows, id).label.clone(), row(&rows, id).detail.clone());
    assert_eq!(detail("tailscale-status"), (Level::Pass, "Tailscale".into(), "Online now".into()));
    assert_eq!(detail("tailscale-link"), (Level::Pass, "Connection".into(), "Direct".into()));
    assert_eq!(detail("device-type"), (Level::Pass, "Device type".into(), "Linux host · linux".into()));
    assert_eq!(detail("tailscale-ip").2, "100.64.0.1", "first IPv4 wins");
    assert_eq!(detail("magic-dns").2, "alpha.example.ts.net");
    assert_eq!(detail("tailscale-key-expiry"), (Level::Pass, "Node key".into(), "Expires in 90d".into()));
    assert_eq!(detail("tailscale-tags"), (Level::Pass, "Tags".into(), "tag:server, tag:prod".into()));
}

#[test]
fn offline_device_fails_status_and_link() {
    let gone = TailnetDevice { last_seen: "2026-01-01T00:00:00Z".into(), ..device(false) };
    let rows = tailnet_rows(Some(&gone), "alpha", now());
    assert_eq!((row(&rows, "tailscale-status").level, row(&rows, "tailscale-status").detail.as_str()), (Level::Fail, "Last seen 2026-01-01T00:00:00Z"));
    assert_eq!((row(&rows, "tailscale-link").level, row(&rows, "tailscale-link").detail.as_str()), (Level::Fail, "Offline"));
    assert_eq!(row(&tailnet_rows(Some(&device(false)), "alpha", now()), "tailscale-status").detail, "Offline");
}

#[test]
fn relay_link_warns_and_link_label_variants() {
    let relayed = TailnetDevice {
        cur_addr: Some(String::new()),
        connection_type: Some(TailnetConnectionType::Relay),
        rx_bytes: Some(1024),
        tx_bytes: Some(2048),
        ..device(true)
    };
    let link = row(&tailnet_rows(Some(&relayed), "alpha", now()), "tailscale-link").clone();
    assert_eq!((link.level, link.detail.as_str()), (Level::Warn, "DERP FRA · ↓ 1 KiB · ↑ 2 KiB"));
    let me = TailnetDevice { is_self: true, connection_type: Some(TailnetConnectionType::SelfNode), ..device(true) };
    assert_eq!(row(&tailnet_rows(Some(&me), "alpha", now()), "tailscale-link").detail, "This host");
    let exit = TailnetDevice { exit_node: Some(true), ..device(true) };
    assert_eq!(row(&tailnet_rows(Some(&exit), "alpha", now()), "tailscale-link").detail, "Direct · Exit");
}

#[test]
fn missing_device_rows_are_not_on_tailnet_and_saved_target() {
    let rows = tailnet_rows(None, "nas.example", now());
    assert_eq!(ids(&rows), vec!["not-on-tailnet", "saved-target"]);
    assert_eq!(
        (rows[0].level, rows[0].label.as_str(), rows[0].detail.as_str()),
        (Level::Fail, "Not on this tailnet", "No tailnet device matches this target.")
    );
    assert_eq!((rows[1].level, rows[1].label.as_str(), rows[1].detail.as_str()), (Level::Pass, "Saved target", "nas.example"));
}

// ---- containers ----

#[test]
fn container_state_follows_reference_first_match_order() {
    use ContainerRuntime::*;
    let state = |runtime, s: &str, health: &str, oom| container_state(&container("c", runtime, s, health, oom));
    assert_eq!(state(Some(Docker), "running", "healthy", true), Level::Fail, "oomKilled wins");
    assert_eq!(state(Some(Docker), "running", "unhealthy", false), Level::Fail);
    assert_eq!(state(Some(Docker), "running", "starting", false), Level::Running);
    assert_eq!(state(Some(Docker), "running", "none", false), Level::Pass);
    assert_eq!(state(Some(Docker), "restarting", "none", false), Level::Fail);
    assert_eq!(state(Some(Podman), "paused", "none", false), Level::Warn);
    assert_eq!(state(Some(Pve), "exited", "none", false), Level::Idle);
    assert_eq!(state(Some(Lxc), "exited", "none", false), Level::Idle);
    assert_eq!(state(Some(Kvm), "exited", "none", false), Level::Warn);
    assert_eq!(state(Some(Docker), "exited", "none", false), Level::Warn);
    assert_eq!(state(Some(Pve), "dead", "none", false), Level::Warn);
    assert_eq!(state(None, "created", "none", false), Level::Unknown);
}

#[test]
fn container_warning_id_defaults_runtime_to_docker() {
    assert_eq!(container_warning_id(&container("web", None, "running", "none", false)), "container-docker-web");
    assert_eq!(
        container_warning_id(&container("db", Some(ContainerRuntime::Podman), "running", "none", false)),
        "container-podman-db"
    );
    let rows = container_rows(&[container("vm1", Some(ContainerRuntime::Pve), "exited", "none", false)]);
    assert_eq!((rows[0].id.as_str(), rows[0].level, rows[0].label.as_str()), ("container-pve-vm1", Level::Idle, "vm1"));
}

#[test]
fn container_detail_joins_runtime_usage_restarts_and_health() {
    let busy = ContainerMetrics {
        cpu_percent: Some(1.25),
        mem_usage_bytes: Some(10),
        mem_percent: Some(12.4),
        restarts: 2,
        ..container("web", Some(ContainerRuntime::Docker), "running", "unhealthy", false)
    };
    assert_eq!(container_detail(&busy), "docker · cpu 1.3% · mem 10 B (12%) · 2 restarts · unhealthy");
    assert_eq!(container_detail(&container("old", None, "exited", "none", false)), "exited status");
}

// ---- summaryFor ----

#[test]
fn summary_muted_host_passes() {
    let m = MuteSet { hosts: vec!["alpha".into()], ..MuteSet::default() };
    assert_eq!(summarize_host(&ctx(Some(&device(false)), None, &m)), Level::Pass);
    assert_eq!(summarize_host(&ctx(None, None, &m)), Level::Pass);
}

#[test]
fn summary_missing_device_depends_on_scan_state_and_mutes() {
    let none = MuteSet::default();
    assert_eq!(summarize_host(&ctx(None, None, &none)), Level::Fail);
    let scanning = HostContext { tailnet: TailnetScan { initial_scan_complete: false, error: "" }, ..ctx(None, None, &none) };
    assert_eq!(summarize_host(&scanning), Level::Unknown);
    let errored = HostContext { tailnet: TailnetScan { initial_scan_complete: true, error: "boom" }, ..ctx(None, None, &none) };
    assert_eq!(summarize_host(&errored), Level::Unknown);
    let tailnet_muted = mutes(&[("__tailnet__", "tailnet-error")]);
    assert_eq!(summarize_host(&HostContext { mutes: &tailnet_muted, ..errored }), Level::Pass);
    let missing_muted = mutes(&[("alpha", "not-on-tailnet")]);
    assert_eq!(summarize_host(&ctx(None, None, &missing_muted)), Level::Pass);
}

#[test]
fn summary_offline_fails_or_passes_when_status_muted() {
    let bad = hot_disk();
    assert_eq!(summarize_host(&ctx(Some(&device(false)), Some(&bad), &MuteSet::default())), Level::Fail);
    let m = mutes(&[("alpha", "tailscale-status")]);
    assert_eq!(summarize_host(&ctx(Some(&device(false)), Some(&bad), &m)), Level::Pass, "muted offline returns pass outright");
}

#[test]
fn summary_key_expiry_fails_warns_or_is_skipped_when_muted() {
    let ok = healthy();
    let none = MuteSet::default();
    assert_eq!(summarize_host(&ctx(Some(&expired_ago(Duration::from_secs(DAY))), Some(&ok), &none)), Level::Fail);
    assert_eq!(summarize_host(&ctx(Some(&expiring_in(Duration::from_secs(3 * DAY))), Some(&ok), &none)), Level::Warn);
    let m = mutes(&[("alpha", "tailscale-key-expiry")]);
    assert_eq!(summarize_host(&ctx(Some(&expired_ago(Duration::from_secs(DAY))), Some(&ok), &m)), Level::Pass);
    let wrong_id = mutes(&[("alpha", "tailscale-key")]);
    assert_eq!(summarize_host(&ctx(Some(&expired_ago(Duration::from_secs(DAY))), Some(&ok), &wrong_id)), Level::Fail);
}

#[test]
fn summary_non_linux_returns_worst_so_far() {
    let mac = TailnetDevice { supports_metrics: false, os: "macOS".into(), ..device(true) };
    assert_eq!(summarize_host(&ctx(Some(&mac), None, &MuteSet::default())), Level::Pass);
    let expiring_mac = TailnetDevice { supports_metrics: false, ..expiring_in(Duration::from_secs(DAY)) };
    assert_eq!(summarize_host(&ctx(Some(&expiring_mac), None, &MuteSet::default())), Level::Warn);
}

#[test]
fn summary_ssh_failure_fails_unless_ssh_error_muted() {
    let none = MuteSet::default();
    let ok = healthy();
    let online = device(true);
    let failed = HostContext { fetch_failed: true, ..ctx(Some(&online), Some(&ok), &none) };
    assert_eq!(summarize_host(&failed), Level::Fail);
    let errored = snap(None, vec![], "Permission denied (publickey)");
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&errored), &none)), Level::Fail);

    let m = mutes(&[("alpha", "ssh-error")]);
    // Muted and no host vitals → worst so far.
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&errored), &m)), Level::Pass);
    let warn_key = expiring_in(Duration::from_secs(DAY));
    assert_eq!(summarize_host(&ctx(Some(&warn_key), Some(&errored), &m)), Level::Warn);
    let no_snap = HostContext { fetch_failed: true, ..ctx(Some(&online), None, &m) };
    assert_eq!(summarize_host(&no_snap), Level::Pass);
    // Muted with stale vitals → rows are still judged.
    let stale = hot_disk();
    let stale_failed = HostContext { fetch_failed: true, ..ctx(Some(&online), Some(&stale), &m) };
    assert_eq!(summarize_host(&stale_failed), Level::Fail);
}

#[test]
fn summary_without_snapshot_is_unknown_unless_no_telemetry_muted() {
    assert_eq!(summarize_host(&ctx(Some(&device(true)), None, &MuteSet::default())), Level::Unknown);
    let m = mutes(&[("alpha", "no-telemetry")]);
    assert_eq!(summarize_host(&ctx(Some(&device(true)), None, &m)), Level::Pass);
}

#[test]
fn summary_rows_and_containers_skip_muted_ids() {
    let none = MuteSet::default();
    let hot = hot_disk();
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&hot), &none)), Level::Fail);
    let m = mutes(&[("alpha", "disk-/")]);
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&hot), &m)), Level::Pass);

    let busy = snap(Some(HostMetrics { load5: 3.0, ..host() }), vec![], "");
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&busy), &none)), Level::Warn);
    let tight = snap(Some(HostMetrics { mem_available_bytes: 20, ..host() }), vec![], "");
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&tight), &mutes(&[("alpha", "mem")]))), Level::Pass);

    let sick = snap(Some(host()), vec![container("web1", None, "running", "unhealthy", false)], "");
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&sick), &none)), Level::Fail);
    let prefix = MuteSet { warnings: [("alpha".to_owned(), vec!["container-docker-web*".to_owned()])].into(), ..MuteSet::default() };
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&sick), &prefix)), Level::Pass);

    let idle_vm = snap(Some(host()), vec![container("vm", Some(ContainerRuntime::Pve), "exited", "none", false)], "");
    assert_eq!(summarize_host(&ctx(Some(&device(true)), Some(&idle_vm), &none)), Level::Pass);
}

#[test]
fn summary_relay_link_alone_does_not_degrade_host() {
    let relayed = TailnetDevice { connection_type: Some(TailnetConnectionType::Relay), ..device(true) };
    let ok = healthy();
    assert_eq!(summarize_host(&ctx(Some(&relayed), Some(&ok), &MuteSet::default())), Level::Pass);
}

// ---- activeIssuesFor ----

#[test]
fn issues_empty_for_muted_host() {
    let m = MuteSet { hosts: vec!["alpha".into()], ..MuteSet::default() };
    assert!(active_issues(&ctx(Some(&device(false)), None, &m), false).is_empty());
}

#[test]
fn issues_for_missing_device() {
    let none = MuteSet::default();
    assert_eq!(active_issues(&ctx(None, None, &none), false), vec![issue("not-on-tailnet", Level::Fail, "Not on tailnet")]);
    let scanning = HostContext { tailnet: TailnetScan { initial_scan_complete: false, error: "" }, ..ctx(None, None, &none) };
    assert_eq!(active_issues(&scanning, false), vec![issue("not-on-tailnet", Level::Unknown, "Awaiting tailnet")]);
    let tailnet_muted = mutes(&[("__tailnet__", "tailnet-error")]);
    let errored = HostContext {
        tailnet: TailnetScan { initial_scan_complete: true, error: "boom" },
        ..ctx(None, None, &tailnet_muted)
    };
    assert!(active_issues(&errored, false).is_empty());
    assert!(active_issues(&ctx(None, None, &mutes(&[("alpha", "not-on-tailnet")])), false).is_empty());
}

#[test]
fn issues_for_offline_device_stop_at_status() {
    let d = TailnetDevice { key_expired: Some(true), ..device(false) };
    assert_eq!(active_issues(&ctx(Some(&d), None, &MuteSet::default()), false), vec![issue("tailscale-status", Level::Fail, "Offline")]);
    assert!(active_issues(&ctx(Some(&d), None, &mutes(&[("alpha", "tailscale-status")])), false).is_empty());
}

#[test]
fn issues_cover_key_ssh_and_telemetry() {
    let none = MuteSet::default();
    let warn_key = expiring_in(Duration::from_secs(3 * DAY));
    let ok = healthy();
    assert_eq!(
        active_issues(&ctx(Some(&warn_key), Some(&ok), &none), false),
        vec![issue("tailscale-key-expiry", Level::Warn, "Key expires in 3d")]
    );
    let errored = snap(None, vec![], "ssh: timeout");
    assert_eq!(active_issues(&ctx(Some(&device(true)), Some(&errored), &none), false), vec![issue("ssh-error", Level::Fail, "SSH error")]);
    assert!(active_issues(&ctx(Some(&device(true)), Some(&errored), &mutes(&[("alpha", "ssh-error")])), false).is_empty());
    assert_eq!(
        active_issues(&ctx(Some(&device(true)), None, &none), false),
        vec![issue("no-telemetry", Level::Unknown, "Awaiting telemetry")]
    );
    assert!(active_issues(&ctx(Some(&device(true)), None, &mutes(&[("alpha", "no-telemetry")])), false).is_empty());
    let mac = TailnetDevice { supports_metrics: false, ..device(true) };
    assert!(active_issues(&ctx(Some(&mac), None, &none), false).is_empty());
}

#[test]
fn issues_list_unmuted_rows_and_workloads() {
    let s = snap(
        Some(HostMetrics { disks: vec![disk("/", 90, 100)], failed_units: Some(vec!["x.service".into()]), ..host() }),
        vec![
            container("web", None, "running", "unhealthy", false),
            container("legacy", None, "exited", "none", false),
            container("ok", None, "running", "none", false),
        ],
        "",
    );
    let (online, ssh_muted) = (device(true), mutes(&[("alpha", "ssh-error")]));
    let failed = HostContext { fetch_failed: true, ..ctx(Some(&online), Some(&s), &ssh_muted) };
    assert_eq!(
        active_issues(&failed, false),
        vec![
            issue("disk-/", Level::Fail, "Disk / 90%"),
            issue("systemd-failed", Level::Warn, "Systemd · 1 failed unit · x.service"),
            issue("container-docker-web", Level::Fail, "web (unhealthy)"),
            issue("container-docker-legacy", Level::Warn, "legacy (exited)"),
        ]
    );
    assert_eq!(
        active_issues(&failed, true),
        vec![
            issue("disk-/", Level::Fail, "Disk volume 90%"),
            issue("systemd-failed", Level::Warn, "Systemd · 1 failed unit"),
            issue("container-docker-web", Level::Fail, "Container 01 (unhealthy)"),
            issue("container-docker-legacy", Level::Warn, "Container 02 (exited)"),
        ]
    );
    let m = mutes(&[("alpha", "disk-/"), ("alpha", "container-legacy"), ("alpha", "systemd-failed")]);
    assert_eq!(
        active_issues(&ctx(Some(&device(true)), Some(&s), &m), false),
        vec![issue("container-docker-web", Level::Fail, "web (unhealthy)")]
    );
}

#[test]
fn tailnet_issue_is_fleet_wide_and_mutable() {
    let none = MuteSet::default();
    assert_eq!(
        tailnet_issue("boom", &none),
        Some(Issue { host: "__tailnet__".into(), id: "tailnet-error".into(), state: Level::Fail, label: "Tailscale error".into() })
    );
    assert_eq!(tailnet_issue("", &none), None);
    assert_eq!(tailnet_issue("boom", &mutes(&[("__tailnet__", "tailnet-error")])), None);
}

// ---- worstState / indicator ----

#[test]
fn fleet_worst_orders_fail_warn_unknown_pass() {
    let none = MuteSet::default();
    assert_eq!(fleet_worst([Level::Pass, Level::Warn, Level::Unknown], false, &none), Level::Warn);
    assert_eq!(fleet_worst([Level::Pass, Level::Unknown], false, &none), Level::Unknown);
    assert_eq!(fleet_worst([Level::Warn, Level::Fail, Level::Pass], false, &none), Level::Fail);
    assert_eq!(fleet_worst([Level::Pass, Level::Pass], false, &none), Level::Pass);
}

#[test]
fn fleet_worst_is_unknown_without_hosts_or_on_any_unmuted_tailnet_error() {
    let none = MuteSet::default();
    assert_eq!(fleet_worst([], false, &none), Level::Unknown);
    assert_eq!(fleet_worst([Level::Pass], true, &none), Level::Unknown);
    assert_eq!(fleet_worst([Level::Fail], true, &none), Level::Unknown, "tailnet error short-circuits");
    let m = mutes(&[("__tailnet__", "tailnet-error")]);
    assert_eq!(fleet_worst([Level::Pass], true, &m), Level::Pass);
}

#[test]
fn indicator_passes_until_startup_sweep_completes() {
    assert_eq!(indicator_level(false, Level::Fail), Level::Pass);
    assert_eq!(indicator_level(true, Level::Fail), Level::Fail);
}

// ---- notifications ----

#[test]
fn summary_for_snapshot_judges_one_snapshot() {
    let none = MuteSet::default();
    assert_eq!(summary_for_snapshot(None, "alpha", &none), Level::Unknown);
    assert_eq!(summary_for_snapshot(None, "alpha", &mutes(&[("alpha", "no-telemetry")])), Level::Pass);
    let errored = snap(Some(host()), vec![], "boom");
    assert_eq!(summary_for_snapshot(Some(&errored), "alpha", &none), Level::Fail);
    assert_eq!(summary_for_snapshot(Some(&errored), "alpha", &mutes(&[("alpha", "ssh-error")])), Level::Pass);
    assert_eq!(summary_for_snapshot(Some(&hot_disk()), "alpha", &none), Level::Fail);
    let warn = snap(Some(host()), vec![container("w", None, "paused", "none", false)], "");
    assert_eq!(summary_for_snapshot(Some(&warn), "alpha", &none), Level::Warn);
    assert_eq!(summary_for_snapshot(Some(&snap(None, vec![], "")), "alpha", &none), Level::Pass);
}

#[test]
fn describe_problems_lists_up_to_four_unmuted_problems() {
    let s = snap(
        Some(HostMetrics { disks: vec![disk("/", 90, 100), disk("/a", 75, 100)], failed_units: Some(vec!["x.service".into()]), ..host() }),
        vec![container("web", None, "running", "unhealthy", false), container("db", None, "exited", "none", false)],
        "",
    );
    let none = MuteSet::default();
    assert_eq!(describe_problems(Some(&s), "alpha", &none, false), "Disk / 90%, Disk /a 75%, Systemd 1 failed unit · x.service, web: unhealthy");
    let m = mutes(&[("alpha", "disk-/a"), ("alpha", "systemd-failed")]);
    assert_eq!(describe_problems(Some(&s), "alpha", &m, false), "Disk / 90%, web: unhealthy, db: exited");
    assert_eq!(describe_problems(Some(&s), "alpha", &m, true), "Disk volume 90%, Container 01: unhealthy, Container 02: exited");
    assert_eq!(describe_problems(None, "alpha", &none, false), "");
}

#[test]
fn transition_titles_follow_maybe_notify() {
    use Level::*;
    assert_eq!(transition_title(Pass, Fail), Some(("Server alert", true)));
    assert_eq!(transition_title(Warn, Fail), Some(("Server alert", true)));
    assert_eq!(transition_title(Unknown, Fail), Some(("Server alert", true)));
    assert_eq!(transition_title(Pass, Warn), Some(("Server warning", false)));
    assert_eq!(transition_title(Fail, Pass), Some(("Server recovered", false)));
    assert_eq!(transition_title(Warn, Pass), Some(("Server recovered", false)));
    assert_eq!(transition_title(Pass, Unknown), Some(("Server unreachable", true)));
    assert_eq!(transition_title(Fail, Unknown), Some(("Server unreachable", true)));
    assert_eq!(transition_title(Fail, Fail), None);
    assert_eq!(transition_title(Unknown, Unknown), None);
    assert_eq!(transition_title(Fail, Warn), None);
    assert_eq!(transition_title(Unknown, Warn), None);
    assert_eq!(transition_title(Unknown, Pass), None);
}

#[test]
fn notification_titles_name_the_host_and_bodies_describe_problems() {
    let none = MuteSet::default();
    let ok = healthy();
    let hot = hot_disk();
    assert_eq!(
        notification_for("alpha", "Alpha", Some(&ok), &hot, true, &none, false),
        Some(HostNotification { title: "Server alert · Alpha".into(), body: "Disk / 90%".into(), critical: true, state: Level::Fail })
    );
    assert_eq!(
        notification_for("alpha", "Alpha", Some(&hot), &ok, true, &none, false),
        Some(HostNotification {
            title: "Server recovered · Alpha".into(),
            body: "All metrics back within thresholds".into(),
            critical: false,
            state: Level::Pass
        })
    );
    let errored = snap(None, vec![], "ssh: timeout");
    assert_eq!(notification_for("alpha", "Alpha", Some(&ok), &errored, true, &none, false).unwrap().body, "ssh: timeout");
    assert_eq!(
        notification_for("alpha", "Host 01", Some(&ok), &errored, true, &none, true).unwrap().body,
        "Host telemetry is currently unavailable."
    );
}

#[test]
fn notifications_skip_before_sweep_for_muted_host_without_previous_or_same_state() {
    let none = MuteSet::default();
    let (ok, hot) = (healthy(), hot_disk());
    assert_eq!(notification_for("alpha", "Alpha", Some(&ok), &hot, false, &none, false), None);
    assert_eq!(notification_for("alpha", "Alpha", None, &hot, true, &none, false), None);
    let host_muted = MuteSet { hosts: vec!["alpha".into()], ..MuteSet::default() };
    assert_eq!(notification_for("alpha", "Alpha", Some(&ok), &hot, true, &host_muted, false), None);
    assert_eq!(notification_for("alpha", "Alpha", Some(&hot), &hot, true, &none, false), None);
}

#[test]
fn notification_dedupe_keys_on_host_state_body() {
    assert_eq!(NotificationDedupe::key("alpha", Level::Fail, "disk / 90%"), "alpha|fail|disk / 90%");
    let mut dedupe = NotificationDedupe::default();
    assert!(dedupe.should_send("alpha", Level::Fail, "disk / 90%"));
    assert!(!dedupe.should_send("alpha", Level::Fail, "disk / 90%"));
    assert!(dedupe.should_send("alpha", Level::Fail, "disk / 95%"));
    assert!(dedupe.should_send("beta", Level::Fail, "disk / 95%"));
    assert!(dedupe.should_send("alpha", Level::Pass, "recovered"));
    assert!(dedupe.should_send("alpha", Level::Fail, "disk / 90%"), "only the last key per host is remembered");
}

// ---- partial telemetry ----

fn partial(snapshot: ServerSnapshot) -> ServerSnapshot {
    ServerSnapshot { partial: Some("ssh alpha timed out; workloads may be incomplete".into()), rtt_ms: None, ..snapshot }
}

#[test]
fn partial_telemetry_makes_the_host_at_least_warn_unless_muted() {
    let none = MuteSet::default();
    let muted = mutes(&[("alpha", "partial-telemetry")]);
    let online = device(true);
    let p = partial(healthy());
    assert_eq!(summarize_host(&ctx(Some(&online), Some(&p), &none)), Level::Warn);
    assert_eq!(summary_for_snapshot(Some(&p), "alpha", &none), Level::Warn);
    // Muted: the snapshot passes through to its metric judgement.
    assert_eq!(summarize_host(&ctx(Some(&online), Some(&p), &muted)), Level::Pass);
    assert_eq!(summary_for_snapshot(Some(&p), "alpha", &muted), Level::Pass);
    // A real failure still wins over the partial warning.
    let hot = partial(hot_disk());
    assert_eq!(summarize_host(&ctx(Some(&online), Some(&hot), &none)), Level::Fail);
    assert_eq!(summary_for_snapshot(Some(&hot), "alpha", &muted), Level::Fail);
}

#[test]
fn partial_telemetry_is_an_active_issue_and_a_described_problem() {
    let none = MuteSet::default();
    let muted = mutes(&[("alpha", "partial-telemetry")]);
    let online = device(true);
    let p = partial(healthy());
    for privacy in [false, true] {
        assert_eq!(
            active_issues(&ctx(Some(&online), Some(&p), &none), privacy),
            vec![issue("partial-telemetry", Level::Warn, "Partial telemetry")]
        );
    }
    assert!(active_issues(&ctx(Some(&online), Some(&p), &muted), false).is_empty());
    let hot = partial(hot_disk());
    assert_eq!(
        active_issues(&ctx(Some(&online), Some(&hot), &none), false),
        vec![issue("disk-/", Level::Fail, "Disk / 90%"), issue("partial-telemetry", Level::Warn, "Partial telemetry")]
    );
    assert_eq!(describe_problems(Some(&p), "alpha", &none, false), "Partial telemetry");
    assert_eq!(describe_problems(Some(&hot), "alpha", &none, true), "Disk volume 90%, Partial telemetry");
    assert_eq!(describe_problems(Some(&p), "alpha", &muted, false), "");
    assert_eq!(
        notification_for("alpha", "Alpha", Some(&healthy()), &p, true, &none, false),
        Some(HostNotification { title: "Server warning · Alpha".into(), body: "Partial telemetry".into(), critical: false, state: Level::Warn })
    );
}

#[test]
fn a_complete_snapshot_has_no_partial_telemetry_issue() {
    let none = MuteSet::default();
    let online = device(true);
    assert!(active_issues(&ctx(Some(&online), Some(&healthy()), &none), false).is_empty());
    assert_eq!(summarize_host(&ctx(Some(&online), Some(&healthy()), &none)), Level::Pass);
}

#[test]
fn partial_row_is_a_warn_row_with_the_reason_hidden_in_privacy_mode() {
    assert_eq!(partial_row(&healthy()), None);
    let row = partial_row(&partial(healthy())).expect("partial row");
    assert_eq!((row.id.as_str(), row.label.as_str(), row.level), ("partial-telemetry", "Partial telemetry", Level::Warn));
    assert_eq!(row.detail, "ssh alpha timed out; workloads may be incomplete");
    assert_eq!(display_metric_detail(&row, false), "ssh alpha timed out; workloads may be incomplete");
    assert_eq!(display_metric_detail(&row, true), "Workloads may be incomplete");
}

// ---- partial telemetry across consecutive snapshots ----

#[test]
fn a_single_partial_snapshot_after_a_complete_one_is_an_info_row_not_a_warning() {
    let none = MuteSet::default();
    let online = device(true);
    let ok = healthy();
    let p = partial(healthy());
    assert_eq!(summarize_host_with(&ctx(Some(&online), Some(&p), &none), Some(&ok)), Level::Pass);
    assert_eq!(summary_for_snapshot_with(Some(&p), Some(&ok), "alpha", &none), Level::Pass);
    assert!(active_issues_with(&ctx(Some(&online), Some(&p), &none), Some(&ok), false).is_empty());
    assert_eq!(describe_problems_with(Some(&p), Some(&ok), "alpha", &none, false), "");
    let row = partial_row_with(&p, Some(&ok)).expect("the partial row is still shown");
    assert_eq!((row.id.as_str(), row.level), ("partial-telemetry", Level::Idle));
    assert_eq!(row.detail, "ssh alpha timed out; workloads may be incomplete");
    assert_eq!(partial_row_with(&ok, Some(&p)), None);
    // A previous snapshot that failed outright is not partial either.
    let errored = snap(None, vec![], "ssh: timeout");
    assert_eq!(summarize_host_with(&ctx(Some(&online), Some(&p), &none), Some(&errored)), Level::Pass);
}

#[test]
fn two_consecutive_partial_snapshots_warn_unless_muted() {
    let none = MuteSet::default();
    let muted = mutes(&[("alpha", "partial-telemetry")]);
    let online = device(true);
    let p = partial(healthy());
    assert_eq!(summarize_host_with(&ctx(Some(&online), Some(&p), &none), Some(&p)), Level::Warn);
    assert_eq!(summary_for_snapshot_with(Some(&p), Some(&p), "alpha", &none), Level::Warn);
    assert_eq!(
        active_issues_with(&ctx(Some(&online), Some(&p), &none), Some(&p), true),
        vec![issue("partial-telemetry", Level::Warn, "Partial telemetry")]
    );
    assert_eq!(describe_problems_with(Some(&p), Some(&p), "alpha", &none, false), "Partial telemetry");
    assert_eq!(partial_row_with(&p, Some(&p)).expect("row").level, Level::Warn);
    assert_eq!(summarize_host_with(&ctx(Some(&online), Some(&p), &muted), Some(&p)), Level::Pass);
    assert!(active_issues_with(&ctx(Some(&online), Some(&p), &muted), Some(&p), false).is_empty());
    // A real failure still wins whatever came before.
    let hot = partial(hot_disk());
    assert_eq!(summarize_host_with(&ctx(Some(&online), Some(&hot), &none), Some(&healthy())), Level::Fail);
}

#[test]
fn a_partial_snapshot_without_a_previous_one_warns_as_before() {
    let none = MuteSet::default();
    let online = device(true);
    let p = partial(healthy());
    assert_eq!(summarize_host_with(&ctx(Some(&online), Some(&p), &none), None), Level::Warn);
    assert_eq!(summarize_host(&ctx(Some(&online), Some(&p), &none)), Level::Warn);
    assert_eq!(summary_for_snapshot_with(Some(&p), None, "alpha", &none), Level::Warn);
    assert_eq!(partial_row_with(&p, None), partial_row(&p));
    assert_eq!(
        active_issues_with(&ctx(Some(&online), Some(&p), &none), None, false),
        active_issues(&ctx(Some(&online), Some(&p), &none), false)
    );
}

fn note(before_previous: Option<&ServerSnapshot>, previous: &ServerSnapshot, next: &ServerSnapshot) -> Option<HostNotification> {
    let transition = Transition { before_previous, previous: Some(previous), next };
    notification_for_with("alpha", "Alpha", transition, true, &MuteSet::default(), false)
}

#[test]
fn intermittent_partial_telemetry_never_flaps_notifications() {
    let ok = healthy();
    let p = partial(healthy());
    // complete → partial → complete: silent both ways.
    assert_eq!(note(Some(&ok), &ok, &p), None);
    assert_eq!(note(Some(&ok), &p, &ok), None);
    // A second partial in a row warns once; a third repeats nothing.
    assert_eq!(
        note(Some(&ok), &p, &p),
        Some(HostNotification { title: "Server warning · Alpha".into(), body: "Partial telemetry".into(), critical: false, state: Level::Warn })
    );
    assert_eq!(note(Some(&p), &p, &p), None);
    // Sustained partial telemetry that clears recovers.
    assert_eq!(
        note(Some(&p), &p, &ok),
        Some(HostNotification { title: "Server recovered · Alpha".into(), body: RECOVERED_BODY.into(), critical: false, state: Level::Pass })
    );
    // Real problems still notify whatever the partial history.
    let hot = partial(hot_disk());
    assert_eq!(note(Some(&ok), &ok, &hot).expect("alert").title, "Server alert · Alpha");
}

#[test]
fn notification_for_with_keeps_the_gates_of_notification_for() {
    let ok = healthy();
    let hot = hot_disk();
    let none = MuteSet::default();
    let host_muted = MuteSet { hosts: vec!["alpha".into()], ..MuteSet::default() };
    let gate = |previous: Option<&ServerSnapshot>, sweep_done: bool, mutes: &MuteSet| {
        notification_for_with("alpha", "Alpha", Transition { before_previous: None, previous, next: &hot }, sweep_done, mutes, false)
    };
    assert_eq!(gate(Some(&ok), false, &none), None);
    assert_eq!(gate(None, true, &none), None);
    assert_eq!(gate(Some(&ok), true, &host_muted), None);
    assert_eq!(gate(Some(&ok), true, &none), notification_for("alpha", "Alpha", Some(&ok), &hot, true, &none, false));
}
