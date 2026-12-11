//! Values derived between consecutive snapshots: live CPU from `/proc/stat`
//! tick deltas, network byte rates, the sparkline history, and the Fleet
//! per-host summary.

use std::collections::VecDeque;

use crate::config::MuteSet;
use crate::health::{self, level_for, Level};
use crate::js;
use crate::model::{ContainerRuntime, HostMetrics, ServerSnapshot};

/// Samples kept per sparkline series.
pub const HISTORY_LEN: usize = 24;

const MS_PER_DAY: i64 = 86_400_000;

fn fixed_digits(text: &str, len: usize) -> Option<i64> {
    if text.len() == len && text.bytes().all(|b| b.is_ascii_digit()) { text.parse().ok() } else { None }
}

/// Howard Hinnant's proleptic Gregorian date to days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Milliseconds since the Unix epoch for an RFC 3339 / ISO 8601 timestamp
/// such as `clock::now_iso8601` output (`2026-12-11T10:00:00.123Z`) or a
/// Tailscale `KeyExpiry` (`2027-05-01T12:00:00-05:00`). A missing zone is UTC.
pub fn parse_iso8601_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    if !text.is_ascii() {
        return None;
    }
    let (date, time) = text.split_once(['T', 't', ' '])?;
    let mut parts = date.split('-');
    let year = fixed_digits(parts.next()?, 4)?;
    let month = fixed_digits(parts.next()?, 2)?;
    let day = fixed_digits(parts.next()?, 2)?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }

    if time.len() < 8 || &time[2..3] != ":" || &time[5..6] != ":" {
        return None;
    }
    let hour = fixed_digits(&time[0..2], 2)?;
    let minute = fixed_digits(&time[3..5], 2)?;
    let second = fixed_digits(&time[6..8], 2)?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut zone = &time[8..];
    let mut millis = 0;
    if let Some(fraction) = zone.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let padded = format!("{:0<3}", &fraction[..digits.min(3)]);
        millis = padded.parse::<i64>().ok()?;
        zone = &fraction[digits..];
    }
    let offset_minutes = match zone {
        "" | "Z" | "z" => 0,
        _ => {
            let sign = match &zone[..1] {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            let rest = &zone[1..];
            let (h, m) = match rest.len() {
                5 if &rest[2..3] == ":" => (&rest[0..2], &rest[3..5]),
                4 => (&rest[0..2], &rest[2..4]),
                2 => (rest, "00"),
                _ => return None,
            };
            sign * (fixed_digits(h, 2)? * 60 + fixed_digits(m, 2)?)
        }
    };

    let days = days_from_civil(year, month, day);
    let seconds = hour * 3600 + minute * 60 + second - offset_minutes * 60;
    Some(days * MS_PER_DAY + seconds * 1000 + millis)
}

/// Live CPU busy fraction `1 - Δidle/Δtotal` between two samples; `None`
/// when ticks are missing, Δtotal ≤ 0, Δidle < 0, or Δidle > Δtotal.
pub fn live_cpu(prev: &HostMetrics, cur: &HostMetrics) -> Option<f64> {
    let delta = |a: Option<u64>, b: Option<u64>| Some(i128::from(b?) - i128::from(a?));
    let total = delta(prev.cpu_ticks_total, cur.cpu_ticks_total)?;
    let idle = delta(prev.cpu_ticks_idle, cur.cpu_ticks_idle)?;
    if total <= 0 || idle < 0 || idle > total {
        return None;
    }
    Some((1.0 - idle as f64 / total as f64).clamp(0.0, 1.0))
}

/// Fallback CPU fraction `min(1, load5 / cores)`; 0 when the core count is 0.
pub fn load_cpu_frac(host: &HostMetrics) -> f64 {
    if host.cpu_count == 0 { 0.0 } else { (host.load5 / f64::from(host.cpu_count)).min(1.0) }
}

/// (fraction, is_live) for the current snapshot's host.
fn cpu_sample(prev: Option<&ServerSnapshot>, cur: &ServerSnapshot) -> Option<(f64, bool)> {
    let host = cur.host.as_ref()?;
    let live = prev.and_then(|p| p.host.as_ref()).and_then(|p| live_cpu(p, host));
    Some(match live {
        Some(frac) => (frac, true),
        None => (load_cpu_frac(host), false),
    })
}

/// Displayed CPU fraction: live CPU against `prev` when available, else the
/// load-per-core fallback. `None` when `cur` has no host metrics.
pub fn cpu_frac(prev: Option<&ServerSnapshot>, cur: &ServerSnapshot) -> Option<f64> {
    cpu_sample(prev, cur).map(|(frac, _)| frac)
}

/// Network throughput derived from cumulative counters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetRates {
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

/// Byte rates over the `generatedAt` elapsed time; `None` unless time moved
/// forward and both rates are ≥ 0 (a counter reset drops the sample).
pub fn net_rates(prev: &ServerSnapshot, cur: &ServerSnapshot) -> Option<NetRates> {
    let (before, after) = (prev.host.as_ref()?, cur.host.as_ref()?);
    let elapsed_ms = parse_iso8601_ms(&cur.generated_at)? - parse_iso8601_ms(&prev.generated_at)?;
    if elapsed_ms <= 0 {
        return None;
    }
    let seconds = elapsed_ms as f64 / 1000.0;
    let rate = |a: u64, b: u64| (i128::from(b) - i128::from(a)) as f64 / seconds;
    let rx = rate(before.net_rx_bytes, after.net_rx_bytes);
    let tx = rate(before.net_tx_bytes, after.net_tx_bytes);
    (rx >= 0.0 && tx >= 0.0).then_some(NetRates { rx_bytes_per_sec: rx, tx_bytes_per_sec: tx })
}

/// Sparkline history: the last [`HISTORY_LEN`] samples per series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct History {
    /// CPU busy fraction (live, else load per core).
    pub cpu: VecDeque<f64>,
    /// Memory used fraction.
    pub mem: VecDeque<f64>,
    /// Received bytes per second.
    pub rx: VecDeque<f64>,
    /// Transmitted bytes per second.
    pub tx: VecDeque<f64>,
}

/// Memory sparkline sample: used fraction clamped to [0, 1]; 0 without a total.
fn mem_sample(host: &HostMetrics) -> f64 {
    if host.mem_total_bytes > 0 { health::mem_frac(host).clamp(0.0, 1.0) } else { 0.0 }
}

fn push(series: &mut VecDeque<f64>, value: f64) {
    series.push_back(value);
    while series.len() > HISTORY_LEN {
        series.pop_front();
    }
}

impl History {
    /// History seeded with one CPU (load per core) and memory sample from a
    /// cached snapshot; empty when the snapshot has no host metrics.
    pub fn seeded(snapshot: &ServerSnapshot) -> Self {
        let mut history = Self::default();
        history.record(None, snapshot);
        history
    }

    /// Append the samples `cur` yields against `prev`. Snapshots without host
    /// metrics add nothing; net samples are added only when rates are kept.
    pub fn record(&mut self, prev: Option<&ServerSnapshot>, cur: &ServerSnapshot) {
        let Some(host) = cur.host.as_ref() else { return };
        if let Some((cpu, _)) = cpu_sample(prev, cur) {
            push(&mut self.cpu, cpu);
        }
        push(&mut self.mem, mem_sample(host));
        if let Some(rates) = prev.and_then(|p| net_rates(p, cur)) {
            push(&mut self.rx, rates.rx_bytes_per_sec);
            push(&mut self.tx, rates.tx_bytes_per_sec);
        }
    }
}

/// Fleet row values for one host (`hostMetricsSummary`).
#[derive(Debug, Clone, PartialEq)]
pub struct HostSummary {
    /// False when the snapshot has no host metrics; every field is then a placeholder.
    pub has_data: bool,
    /// Live CPU when derivable, else `min(1, load5/cores)`.
    pub cpu_frac: f64,
    /// True when `cpu_frac` came from tick deltas (not in the reference; display hint).
    pub cpu_live: bool,
    /// `NN%` when live, else `load5 / Nc`.
    pub cpu_label: String,
    /// Judged on load per core, never on live CPU.
    pub cpu_state: Level,
    pub mem_frac: f64,
    pub mem_label: String,
    pub mem_state: Level,
    /// Fullest disk; the last disk wins ties (`f >= worst`).
    pub disk_frac: f64,
    pub disk_label: String,
    pub disk_state: Level,
    /// Mount of the fullest disk (not in the reference; for tooltips).
    pub disk_mount: Option<String>,
    /// Docker, Podman, LXC, and runtime-less workloads.
    pub containers: usize,
    /// KVM/libvirt and Proxmox QEMU VMs.
    pub vms: usize,
    /// Unmuted warn/fail workloads.
    pub workload_alerts: usize,
    pub rtt_ms: u64,
    pub uptime_text: String,
}

fn percent_label(frac: f64) -> String {
    format!("{}%", js::round(frac * 100.0))
}

/// Summarize `snapshot` for the Fleet matrix; `prev` is the previous
/// snapshot of the same host (for live CPU).
pub fn host_summary(host: &str, prev: Option<&ServerSnapshot>, snapshot: &ServerSnapshot, mutes: &MuteSet) -> HostSummary {
    let rtt_ms = snapshot.rtt_ms.unwrap_or(0);
    let Some(info) = snapshot.host.as_ref() else {
        return HostSummary {
            has_data: false,
            cpu_frac: 0.0,
            cpu_live: false,
            cpu_label: "--".into(),
            cpu_state: Level::Unknown,
            mem_frac: 0.0,
            mem_label: "--".into(),
            mem_state: Level::Unknown,
            disk_frac: 0.0,
            disk_label: "--".into(),
            disk_state: Level::Unknown,
            disk_mount: None,
            containers: 0,
            vms: 0,
            workload_alerts: 0,
            rtt_ms,
            uptime_text: String::new(),
        };
    };

    let load_per_core = health::cpu_load_frac(info);
    let live = prev.and_then(|p| p.host.as_ref()).and_then(|p| live_cpu(p, info));
    let (cpu_frac, cpu_label) = match live {
        Some(util) => (util, percent_label(util)),
        None => (load_per_core.min(1.0), format!("{} / {}c", health::to_fixed(info.load5, 2), info.cpu_count)),
    };

    let mem_frac = health::mem_frac(info);
    let (mut disk_frac, mut disk_state, mut disk_label, mut disk_mount) = (0.0, Level::Pass, "--".to_owned(), None);
    for disk in &info.disks {
        let frac = health::disk_frac(disk);
        if frac >= disk_frac || disk_label == "--" {
            disk_frac = frac;
            disk_state = level_for(frac, health::DISK_WARN, health::DISK_FAIL);
            disk_label = percent_label(frac);
            disk_mount = Some(disk.mount.clone());
        }
    }

    let (mut containers, mut vms, mut workload_alerts) = (0, 0, 0);
    for workload in &snapshot.containers {
        match workload.runtime {
            Some(ContainerRuntime::Kvm | ContainerRuntime::Pve) => vms += 1,
            _ => containers += 1,
        }
        if matches!(health::container_state(workload), Level::Warn | Level::Fail)
            && !mutes.is_muted(host, &health::container_warning_id(workload))
        {
            workload_alerts += 1;
        }
    }

    HostSummary {
        has_data: true,
        cpu_frac,
        cpu_live: live.is_some(),
        cpu_label,
        cpu_state: level_for(load_per_core, health::CPU_WARN, health::CPU_FAIL),
        mem_frac,
        mem_label: percent_label(mem_frac),
        mem_state: level_for(mem_frac, health::MEM_WARN, health::MEM_FAIL),
        disk_frac,
        disk_label,
        disk_state,
        disk_mount,
        containers,
        vms,
        workload_alerts,
        rtt_ms,
        uptime_text: health::format_uptime(info.uptime_seconds),
    }
}
