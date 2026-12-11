//! Live CPU, network rates, sparkline history, and the Fleet per-host summary
//! (reference-behavior.md §2 and §4 "Per-host summary").

use std::time::{Duration, UNIX_EPOCH};

use thm_core::clock::format_iso8601;
use thm_core::config::MuteSet;
use thm_core::health::Level;
use thm_core::model::{ContainerMetrics, ContainerRuntime, DiskMetrics, HostMetrics, ServerSnapshot};
use thm_core::rates::{
    cpu_frac, host_summary, live_cpu, load_cpu_frac, net_rates, parse_iso8601_ms, History, HISTORY_LEN,
};

fn host() -> HostMetrics {
    HostMetrics {
        hostname: "alpha".into(),
        cpu_count: 4,
        load1: 1.0,
        load5: 2.0,
        load15: 1.0,
        uptime_seconds: 100,
        mem_total_bytes: 1000,
        mem_used_bytes: 400,
        mem_available_bytes: 600,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
        disks: vec![],
        net_rx_bytes: 10_000,
        net_tx_bytes: 5_000,
        cpu_ticks_total: Some(1000),
        cpu_ticks_idle: Some(800),
        os_name: None,
        kernel: None,
        cpu_temp_c: None,
        failed_units: None,
    }
}

fn ticks(total: u64, idle: u64) -> HostMetrics {
    HostMetrics { cpu_ticks_total: Some(total), cpu_ticks_idle: Some(idle), ..host() }
}

fn at_secs(secs: u64) -> String {
    format_iso8601(UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs))
}

fn snap_at(secs: u64, host: HostMetrics) -> ServerSnapshot {
    ServerSnapshot {
        schema_version: 1,
        generated_at: at_secs(secs),
        ssh_host: "alpha".into(),
        host: Some(host),
        containers: vec![],
        error: String::new(),
        rtt_ms: None,
        partial: None,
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

fn workload(name: &str, runtime: Option<ContainerRuntime>, state: &str) -> ContainerMetrics {
    ContainerMetrics {
        name: name.into(),
        runtime,
        image: String::new(),
        status: String::new(),
        state: state.into(),
        health: "none".into(),
        restarts: 0,
        started_at: String::new(),
        oom_killed: false,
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

#[test]
fn parses_clock_iso_strings_and_rfc3339_offsets() {
    let t = UNIX_EPOCH + Duration::from_millis(1_700_000_000_042);
    assert_eq!(parse_iso8601_ms(&format_iso8601(t)), Some(1_700_000_000_042));
    assert_eq!(parse_iso8601_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(parse_iso8601_ms("2000-02-29T00:00:00.5Z"), Some(951_782_400_500));
    assert_eq!(parse_iso8601_ms("1970-01-01T02:00:00+02:00"), Some(0));
    assert_eq!(parse_iso8601_ms("1969-12-31T19:00:00.123456789-05:00"), Some(123));
    assert_eq!(parse_iso8601_ms(""), None);
    assert_eq!(parse_iso8601_ms("yesterday"), None);
    assert_eq!(parse_iso8601_ms("2026-13-01T00:00:00Z"), None);
}

#[test]
fn live_cpu_is_one_minus_idle_share_of_tick_delta() {
    assert_eq!(live_cpu(&ticks(1000, 800), &ticks(2000, 1300)), Some(0.5));
    assert_eq!(live_cpu(&ticks(1000, 800), &ticks(2000, 1800)), Some(0.0));
}

#[test]
fn live_cpu_is_null_for_non_positive_total_negative_idle_or_idle_over_total() {
    assert_eq!(live_cpu(&ticks(1000, 800), &ticks(1000, 800)), None, "Δtotal = 0");
    assert_eq!(live_cpu(&ticks(2000, 800), &ticks(1000, 700)), None, "Δtotal < 0");
    assert_eq!(live_cpu(&ticks(1000, 800), &ticks(2000, 700)), None, "Δidle < 0");
    assert_eq!(live_cpu(&ticks(1000, 800), &ticks(1100, 1000)), None, "Δidle > Δtotal");
    let no_ticks = HostMetrics { cpu_ticks_total: None, cpu_ticks_idle: None, ..host() };
    assert_eq!(live_cpu(&no_ticks, &ticks(2000, 1300)), None);
}

#[test]
fn cpu_falls_back_to_load_per_core_capped_at_one() {
    assert_eq!(load_cpu_frac(&HostMetrics { load5: 2.0, cpu_count: 4, ..host() }), 0.5);
    assert_eq!(load_cpu_frac(&HostMetrics { load5: 8.0, cpu_count: 4, ..host() }), 1.0);
    assert_eq!(load_cpu_frac(&HostMetrics { load5: 8.0, cpu_count: 0, ..host() }), 0.0);

    let cur = snap_at(30, ticks(2000, 1300));
    assert_eq!(cpu_frac(Some(&snap_at(0, ticks(1000, 800))), &cur), Some(0.5));
    assert_eq!(cpu_frac(None, &cur), Some(0.5), "no previous snapshot → load5/cores = 2/4");
    assert_eq!(cpu_frac(Some(&snap_at(0, ticks(3000, 800))), &cur), Some(0.5), "null live → fallback");
    let failed = ServerSnapshot { host: None, error: "ssh failed".into(), ..cur };
    assert_eq!(cpu_frac(None, &failed), None);
}

#[test]
fn net_rates_divide_counter_deltas_by_generated_at_elapsed() {
    let prev = snap_at(0, host());
    let cur = snap_at(10, HostMetrics { net_rx_bytes: 11_000, net_tx_bytes: 5_500, ..host() });
    let rates = net_rates(&prev, &cur).expect("rates");
    assert_eq!(rates.rx_bytes_per_sec, 100.0);
    assert_eq!(rates.tx_bytes_per_sec, 50.0);
}

#[test]
fn net_rates_are_dropped_unless_both_directions_are_non_negative() {
    let prev = snap_at(0, host());
    let rx_reset = snap_at(10, HostMetrics { net_rx_bytes: 0, net_tx_bytes: 6_000, ..host() });
    assert_eq!(net_rates(&prev, &rx_reset), None);
    let tx_reset = snap_at(10, HostMetrics { net_rx_bytes: 20_000, net_tx_bytes: 0, ..host() });
    assert_eq!(net_rates(&prev, &tx_reset), None);
    let flat = net_rates(&prev, &snap_at(10, host())).expect("zero is kept");
    assert_eq!((flat.rx_bytes_per_sec, flat.tx_bytes_per_sec), (0.0, 0.0));
    assert_eq!(net_rates(&prev, &snap_at(0, host())), None, "no elapsed time");
}

#[test]
fn history_keeps_the_last_24_samples_per_series() {
    assert_eq!(HISTORY_LEN, 24);
    let mut history = History::default();
    let mut prev: Option<ServerSnapshot> = None;
    for i in 0..30u64 {
        let cur = snap_at(
            i * 10,
            HostMetrics {
                net_rx_bytes: 10_000 + i * 1000,
                net_tx_bytes: 5_000 + i * 100,
                mem_available_bytes: 1000 - i,
                ..ticks(1000 + i * 100, 800 + i * 50)
            },
        );
        history.record(prev.as_ref(), &cur);
        prev = Some(cur);
    }
    assert_eq!(history.cpu.len(), 24);
    assert_eq!(history.mem.len(), 24);
    assert_eq!(history.rx.len(), 24);
    assert_eq!(history.tx.len(), 24);
    assert_eq!(history.mem.back().copied(), Some(29.0 / 1000.0));
    assert_eq!(history.mem.front().copied(), Some(6.0 / 1000.0), "oldest samples dropped");
    assert_eq!(history.rx.back().copied(), Some(100.0));
    assert_eq!(history.tx.back().copied(), Some(10.0));
    assert_eq!(history.cpu.back().copied(), Some(0.5));
}

#[test]
fn history_skips_net_samples_when_rates_are_dropped() {
    let mut history = History::default();
    let prev = snap_at(0, host());
    let reset = snap_at(10, HostMetrics { net_rx_bytes: 0, ..host() });
    history.record(Some(&prev), &reset);
    assert_eq!(history.cpu.len(), 1);
    assert_eq!(history.mem.len(), 1);
    assert!(history.rx.is_empty() && history.tx.is_empty());
}

#[test]
fn history_seeds_one_sample_from_a_cached_snapshot() {
    let history = History::seeded(&snap_at(0, host()));
    assert_eq!(history.cpu.iter().copied().collect::<Vec<_>>(), vec![0.5]);
    assert_eq!(history.mem.iter().copied().collect::<Vec<_>>(), vec![0.4]);
    assert!(history.rx.is_empty() && history.tx.is_empty());
    let failed = ServerSnapshot { host: None, ..snap_at(0, host()) };
    let empty = History::seeded(&failed);
    assert!(empty.cpu.is_empty() && empty.mem.is_empty());
}


#[test]
fn history_memory_sample_is_clamped_and_zero_without_total() {
    let mut history = History::default();
    history.record(None, &snap_at(0, HostMetrics { mem_total_bytes: 0, mem_available_bytes: 0, ..host() }));
    history.record(None, &snap_at(10, HostMetrics { mem_total_bytes: 100, mem_available_bytes: 200, ..host() }));
    assert_eq!(history.mem.iter().copied().collect::<Vec<_>>(), vec![0.0, 0.0]);
}

#[test]
fn host_summary_reports_fleet_columns() {
    let cur = ServerSnapshot {
        containers: vec![
            workload("web", Some(ContainerRuntime::Docker), "running"),
            workload("legacy", None, "exited"),
            workload("db", Some(ContainerRuntime::Podman), "running"),
            workload("ct", Some(ContainerRuntime::Lxc), "running"),
            workload("vm1", Some(ContainerRuntime::Kvm), "running"),
            workload("vm2", Some(ContainerRuntime::Pve), "exited"),
        ],
        rtt_ms: Some(42),
        ..snap_at(
            30,
            HostMetrics {
                disks: vec![disk("/", 50, 100), disk("/vault", 90, 100), disk("/data", 90, 100), disk("/empty", 0, 0)],
                failed_units: Some(vec!["x.service".into()]),
                ..ticks(2000, 1300)
            },
        )
    };
    let mutes = MuteSet::default();
    let live = host_summary("alpha", Some(&snap_at(0, ticks(1000, 900))), &cur, &mutes);
    assert!(live.has_data);
    assert_eq!((live.cpu_frac, live.cpu_live, live.cpu_label.as_str()), (0.6, true, "60%"));
    assert_eq!(live.cpu_state, Level::Pass, "state judges load5/cores = 0.5, not live CPU");
    assert_eq!((live.mem_frac, live.mem_label.as_str(), live.mem_state), (0.4, "40%", Level::Pass));
    // hostMetricsSummary uses `f >= worst`, so the last fullest disk wins ties.
    assert_eq!((live.disk_frac, live.disk_label.as_str(), live.disk_state), (0.9, "90%", Level::Fail));
    assert_eq!(live.disk_mount.as_deref(), Some("/data"));
    assert_eq!((live.containers, live.vms), (4, 2));
    // workloadAlerts counts unmuted warn/fail workloads only (legacy exited → warn).
    assert_eq!(live.workload_alerts, 1);
    assert_eq!((live.rtt_ms, live.uptime_text.as_str()), (42, "0h 1m"));

    let fallback = host_summary("alpha", None, &cur, &mutes);
    assert_eq!((fallback.cpu_frac, fallback.cpu_live, fallback.cpu_label.as_str()), (0.5, false, "2.00 / 4c"));

    let mut muted = MuteSet::default();
    muted.toggle("alpha", "container-legacy");
    assert_eq!(host_summary("alpha", None, &cur, &muted).workload_alerts, 0);
}

#[test]
fn host_summary_of_failed_snapshot_has_no_data() {
    let failed = ServerSnapshot {
        host: None,
        error: "ssh failed".into(),
        rtt_ms: Some(7),
        containers: vec![workload("web", None, "exited")],
        ..snap_at(0, host())
    };
    let summary = host_summary("alpha", None, &failed, &MuteSet::default());
    assert!(!summary.has_data);
    assert_eq!((summary.cpu_frac, summary.cpu_label.as_str(), summary.cpu_state), (0.0, "--", Level::Unknown));
    assert_eq!((summary.mem_frac, summary.mem_label.as_str(), summary.mem_state), (0.0, "--", Level::Unknown));
    assert_eq!((summary.disk_frac, summary.disk_label.as_str(), summary.disk_state), (0.0, "--", Level::Unknown));
    assert_eq!(summary.disk_mount, None);
    assert_eq!((summary.containers, summary.vms, summary.workload_alerts), (0, 0, 0));
    assert_eq!((summary.rtt_ms, summary.uptime_text.as_str()), (7, ""));
}
