//! Health rules ported from the reference `Panel.qml`: metric rows
//! (`hostRows`, `tailnetRows`), workload state (`containerState`), the host
//! roll-up (`summaryFor`), active issues (`activeIssuesFor`), the fleet worst
//! state (`worstState`), and notifications (`maybeNotify`,
//! `summaryForSnapshot`, `describeProblems`).
//!
//! Every judgement is pure: time is injected and mutes come from
//! [`MuteSet`]. Rows always carry real numbers; muting only removes a row
//! from roll-ups and issue lists. Row ids are persisted in mute lists, so
//! they match the reference exactly.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{MuteSet, TAILNET_ERROR_ID, TAILNET_PSEUDO_HOST};
use crate::js;
use crate::model::{
    ContainerMetrics, ContainerRuntime, DiskMetrics, HostMetrics, ServerSnapshot, TailnetConnectionType, TailnetDevice,
};
use crate::rates::parse_iso8601_ms;

/// Health level of a row, workload, host, or the whole fleet.
pub use crate::model::FlowState as Level;

pub const CPU_WARN: f64 = 0.7;
pub const CPU_FAIL: f64 = 1.0;
pub const MEM_WARN: f64 = 0.75;
pub const MEM_FAIL: f64 = 0.85;
pub const DISK_WARN: f64 = 0.7;
pub const DISK_FAIL: f64 = 0.8;
/// Key expiry warns when this many days or fewer remain.
pub const KEY_WARN_DAYS: i64 = 14;
/// CPU temperature at or above this colours the text as warn (display only).
pub const CPU_TEMP_WARN_C: f64 = 85.0;

pub const ID_CPU: &str = "cpu";
pub const ID_MEM: &str = "mem";
pub const ID_NET: &str = "net";
pub const ID_UPTIME: &str = "uptime";
pub const ID_SYSTEMD_FAILED: &str = "systemd-failed";
pub const ID_NOT_ON_TAILNET: &str = "not-on-tailnet";
pub const ID_SAVED_TARGET: &str = "saved-target";
pub const ID_TAILSCALE_STATUS: &str = "tailscale-status";
pub const ID_TAILSCALE_LINK: &str = "tailscale-link";
pub const ID_DEVICE_TYPE: &str = "device-type";
pub const ID_TAILSCALE_IP: &str = "tailscale-ip";
pub const ID_MAGIC_DNS: &str = "magic-dns";
pub const ID_TAILSCALE_KEY_EXPIRY: &str = "tailscale-key-expiry";
pub const ID_TAILSCALE_TAGS: &str = "tailscale-tags";
pub const ID_SSH_ERROR: &str = "ssh-error";
pub const ID_NO_TELEMETRY: &str = "no-telemetry";
/// The snapshot's workload probes were cut off ([`ServerSnapshot::partial`]).
pub const ID_PARTIAL_TELEMETRY: &str = "partial-telemetry";
pub const LABEL_PARTIAL_TELEMETRY: &str = "Partial telemetry";
/// Privacy-mode detail of the partial-telemetry row (the real one names the host).
pub const PRIVATE_PARTIAL: &str = "Workloads may be incomplete";

pub const TITLE_ALERT: &str = "Server alert";
pub const TITLE_WARNING: &str = "Server warning";
pub const TITLE_RECOVERED: &str = "Server recovered";
pub const TITLE_UNREACHABLE: &str = "Server unreachable";
pub const RECOVERED_BODY: &str = "All metrics back within thresholds";
pub const PRIVATE_ERROR: &str = "Host telemetry is currently unavailable.";

const MS_PER_DAY: f64 = 86_400_000.0;

// ---- levels ----

/// Lowercase wire name (`pass`, `warn`, ...), as used in dedupe keys.
pub fn level_name(level: Level) -> &'static str {
    match level {
        Level::Pass => "pass",
        Level::Running => "running",
        Level::Warn => "warn",
        Level::Fail => "fail",
        Level::Unknown => "unknown",
        Level::Idle => "idle",
    }
}

/// `worstState` order: fail (0) < warn (1) < unknown (2) < pass (3);
/// running and idle are not ranked.
fn worst_rank(level: Level) -> Option<usize> {
    match level {
        Level::Fail => Some(0),
        Level::Warn => Some(1),
        Level::Unknown => Some(2),
        Level::Pass => Some(3),
        Level::Running | Level::Idle => None,
    }
}

/// `levelFor`: `frac >= fail` → fail, `>= warn` → warn; non-finite → unknown.
pub fn level_for(frac: f64, warn: f64, fail: f64) -> Level {
    if !frac.is_finite() {
        Level::Unknown
    } else if frac >= fail {
        Level::Fail
    } else if frac >= warn {
        Level::Warn
    } else {
        Level::Pass
    }
}

// ---- formatting ----

/// JavaScript `String(number)` for the finite values formatted here.
fn js_num(x: f64) -> String {
    if x == 0.0 { "0".to_owned() } else { format!("{x}") }
}

/// `Number.prototype.toFixed`: exact ties round toward +∞ (Rust rounds them to even).
pub fn to_fixed(x: f64, digits: usize) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let scale = 10f64.powi(digits as i32);
    let scaled = x * scale;
    let value = if (scaled - scaled.trunc()).abs() == 0.5 && scaled / scale == x {
        (scaled.floor() + 1.0) / scale
    } else {
        x
    };
    format!("{:.*}", digits, value + 0.0)
}

/// `formatBytes`: binary units up to TiB, whole numbers from 10 up, one decimal below.
pub fn format_bytes(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = if bytes.is_nan() { 0.0 } else { bytes };
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let shown = if value >= 10.0 { js::round(value) } else { js::round(value * 10.0) / 10.0 };
    format!("{} {}", js_num(shown), UNITS[unit])
}

/// `formatUptime`: `Nd Hh` with days, else `Hh Mm`.
pub fn format_uptime(seconds: u64) -> String {
    let (days, hours) = (seconds / 86_400, seconds % 86_400 / 3600);
    if days > 0 { format!("{days}d {hours}h") } else { format!("{hours}h {}m", seconds % 3600 / 60) }
}

fn stripped(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `plain`: markup characters become spaces, control and bidi characters are
/// dropped, and the result is capped at 200 UTF-16 units. Apply to remote
/// text before it reaches a notification or tooltip.
pub fn plain(value: &str) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in value.chars().filter(|c| !stripped(*c)) {
        let c = if matches!(c, '<' | '>' | '&') { ' ' } else { c };
        units += c.len_utf16();
        if units > 200 {
            break;
        }
        out.push(c);
    }
    out
}

fn percent_suffix(value: f64) -> String {
    js_num(js::round(value * 100.0))
}

// ---- metric rows ----

/// One judged line of the Host cockpit.
#[derive(Debug, Clone, PartialEq)]
pub struct HealthRow {
    /// Stable mute id, e.g. `cpu`, `disk-/srv`, `container-docker-web`.
    pub id: String,
    pub label: String,
    pub level: Level,
    /// Human-readable detail with the real numbers.
    pub detail: String,
    /// Gauge fraction; 0 for rows without one.
    pub value: f64,
    /// Hover text; empty when none.
    pub tooltip: String,
}

impl HealthRow {
    fn new(id: impl Into<String>, label: impl Into<String>, level: Level, detail: impl Into<String>, value: f64) -> Self {
        Self { id: id.into(), label: label.into(), level, detail: detail.into(), value, tooltip: String::new() }
    }

    fn with_tooltip(mut self, tooltip: String) -> Self {
        self.tooltip = tooltip;
        self
    }
}

/// `load5 / cpuCount`, or 0 when the core count is 0 (uncapped).
pub fn cpu_load_frac(host: &HostMetrics) -> f64 {
    if host.cpu_count > 0 { host.load5 / f64::from(host.cpu_count) } else { 0.0 }
}

/// `(total - available) / total`, or 0 when total is 0.
pub fn mem_frac(host: &HostMetrics) -> f64 {
    if host.mem_total_bytes > 0 {
        (host.mem_total_bytes as f64 - host.mem_available_bytes as f64) / host.mem_total_bytes as f64
    } else {
        0.0
    }
}

/// `used / total`, or 0 when total is 0.
pub fn disk_frac(disk: &DiskMetrics) -> f64 {
    if disk.total_bytes > 0 { disk.used_bytes as f64 / disk.total_bytes as f64 } else { 0.0 }
}

fn shared_mounts(disk: &DiskMetrics) -> &[String] {
    disk.shared_mounts.as_deref().unwrap_or(&[])
}

/// `diskTooltip`: pool membership for grouped filesystems, else empty.
fn disk_tooltip(disk: &DiskMetrics) -> String {
    let shared = shared_mounts(disk);
    if shared.is_empty() {
        return String::new();
    }
    let fstype = disk.fstype.as_deref().unwrap_or("");
    let mounts: Vec<String> = std::iter::once(&disk.mount).chain(shared).map(|m| plain(m)).collect();
    let prefix = if fstype.is_empty() { String::new() } else { format!("{} · ", plain(fstype)) };
    format!("{prefix}{} volumes on one filesystem\n{}", mounts.len(), mounts.join("\n"))
}

/// `hostRows`: cpu, mem, one row per disk, net, uptime, then systemd-failed
/// when any unit failed. `previous` and `elapsed_sec` turn the network
/// detail into rates when both counters moved forward.
pub fn host_rows(info: &HostMetrics, previous: Option<&HostMetrics>, elapsed_sec: f64) -> Vec<HealthRow> {
    let mut rows = Vec::with_capacity(info.disks.len() + 5);

    let load_per_core = cpu_load_frac(info);
    rows.push(HealthRow::new(
        ID_CPU,
        "CPU load",
        level_for(load_per_core, CPU_WARN, CPU_FAIL),
        format!(
            "1m {} · 5m {} · 15m {} · {} cores",
            to_fixed(info.load1, 2),
            to_fixed(info.load5, 2),
            to_fixed(info.load15, 2),
            info.cpu_count
        ),
        load_per_core.min(1.0),
    ));

    let mem = mem_frac(info);
    let swap = if info.swap_used_bytes > 0 {
        format!(" · swap {}", format_bytes(info.swap_used_bytes as f64))
    } else {
        String::new()
    };
    rows.push(HealthRow::new(
        ID_MEM,
        "Memory",
        level_for(mem, MEM_WARN, MEM_FAIL),
        format!(
            "{} / {}{swap}",
            format_bytes(info.mem_total_bytes as f64 - info.mem_available_bytes as f64),
            format_bytes(info.mem_total_bytes as f64)
        ),
        mem,
    ));

    for disk in &info.disks {
        let frac = disk_frac(disk);
        let shared = shared_mounts(disk).len();
        let fstype = disk.fstype.as_deref().unwrap_or("");
        let label_suffix = if shared > 0 { format!(" +{shared}") } else { String::new() };
        let detail_suffix = if shared > 0 && !fstype.is_empty() { format!(" · {fstype}") } else { String::new() };
        rows.push(
            HealthRow::new(
                format!("disk-{}", disk.mount),
                format!("Disk {}{label_suffix}", disk.mount),
                level_for(frac, DISK_WARN, DISK_FAIL),
                format!(
                    "{} / {}{detail_suffix}",
                    format_bytes(disk.used_bytes as f64),
                    format_bytes(disk.total_bytes as f64)
                ),
                frac,
            )
            .with_tooltip(disk_tooltip(disk)),
        );
    }

    let mut net_detail = format!(
        "rx {} · tx {} total",
        format_bytes(info.net_rx_bytes as f64),
        format_bytes(info.net_tx_bytes as f64)
    );
    if let Some(prev) = previous
        && elapsed_sec > 0.0
    {
        let rate = |now: u64, before: u64| (i128::from(now) - i128::from(before)) as f64 / elapsed_sec;
        let (rx, tx) = (rate(info.net_rx_bytes, prev.net_rx_bytes), rate(info.net_tx_bytes, prev.net_tx_bytes));
        if rx >= 0.0 && tx >= 0.0 {
            net_detail = format!("↓ {}/s · ↑ {}/s", format_bytes(rx), format_bytes(tx));
        }
    }
    rows.push(HealthRow::new(ID_NET, "Network", Level::Pass, net_detail, 0.0));
    rows.push(HealthRow::new(
        ID_UPTIME,
        "Uptime",
        Level::Pass,
        format!("{} · {}", format_uptime(info.uptime_seconds), info.hostname),
        0.0,
    ));

    if let Some(units) = info.failed_units.as_ref().filter(|u| !u.is_empty()) {
        let count = units.len();
        let plural = if count == 1 { "" } else { "s" };
        let names: Vec<String> = units.iter().map(|u| plain(u)).collect();
        rows.push(
            HealthRow::new(
                ID_SYSTEMD_FAILED,
                "Systemd",
                Level::Warn,
                format!("{count} failed unit{plural} · {}", units[0]),
                0.0,
            )
            .with_tooltip(format!("{count} failed systemd unit{plural}\n{}", names.join("\n"))),
        );
    }
    rows
}

// ---- tailnet rows ----

fn epoch_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

/// `keyExpiryInfo` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyExpiry {
    pub level: Level,
    /// Empty when the key does not expire (no row is shown then).
    pub text: String,
}

/// `keyExpiryInfo`: expired or `ceil(days) <= 0` → fail "Key expired";
/// `<= 14` days → warn "Key expires in Nd"; else pass "Expires in Nd".
/// Disabled or unparseable expiry → pass with empty text.
pub fn key_expiry_info(device: Option<&TailnetDevice>, now: SystemTime) -> KeyExpiry {
    let result = |level, text: String| KeyExpiry { level, text };
    let Some(device) = device else { return result(Level::Pass, String::new()) };
    if device.key_expired == Some(true) {
        return result(Level::Fail, "Key expired".into());
    }
    let Some(expiry) = device.key_expiry.as_deref().filter(|e| !e.is_empty()).and_then(parse_iso8601_ms) else {
        return result(Level::Pass, String::new());
    };
    let days = ((expiry - epoch_ms(now)) as f64 / MS_PER_DAY).ceil() as i64;
    if days <= 0 {
        result(Level::Fail, "Key expired".into())
    } else if days <= KEY_WARN_DAYS {
        result(Level::Warn, format!("Key expires in {days}d"))
    } else {
        result(Level::Pass, format!("Expires in {days}d"))
    }
}

/// `linkLabel` for a device on the tailnet.
pub fn link_label(device: &TailnetDevice) -> String {
    let relay = device.relay.as_deref().unwrap_or("");
    if device.is_self {
        "This host".into()
    } else if !device.online {
        "Offline".into()
    } else if device.connection_type == Some(TailnetConnectionType::Relay) && !relay.is_empty() {
        format!("DERP {}", relay.to_uppercase())
    } else if device.exit_node == Some(true) {
        "Direct · Exit".into()
    } else {
        "Direct".into()
    }
}

/// `lastSeenText`. The reference renders `lastSeen` with
/// `toLocaleString()`; this returns the raw timestamp for the UI to localize.
pub fn last_seen_text(device: &TailnetDevice) -> String {
    if device.online {
        "Online now".into()
    } else if device.last_seen.is_empty() {
        "Offline".into()
    } else {
        format!("Last seen {}", device.last_seen)
    }
}

/// `primaryIp`: first IPv4, else the first address, else empty.
pub fn primary_ip(device: &TailnetDevice) -> String {
    device
        .ips
        .iter()
        .find(|ip| !ip.contains(':'))
        .or_else(|| device.ips.first())
        .cloned()
        .unwrap_or_default()
}

/// `tailnetRows`. `None` is the reference's missing device: a
/// `not-on-tailnet` fail plus the `saved-target` (`target`).
pub fn tailnet_rows(device: Option<&TailnetDevice>, target: &str, now: SystemTime) -> Vec<HealthRow> {
    let Some(device) = device else {
        return vec![
            HealthRow::new(ID_NOT_ON_TAILNET, "Not on this tailnet", Level::Fail, "No tailnet device matches this target.", 0.0),
            HealthRow::new(ID_SAVED_TARGET, "Saved target", Level::Pass, target, 0.0),
        ];
    };
    let (rx, tx) = (device.rx_bytes.unwrap_or(0), device.tx_bytes.unwrap_or(0));
    let traffic = if rx > 0 || tx > 0 {
        format!(" · ↓ {} · ↑ {}", format_bytes(rx as f64), format_bytes(tx as f64))
    } else {
        String::new()
    };
    let link = if !device.online {
        Level::Fail
    } else if device.connection_type == Some(TailnetConnectionType::Relay) {
        Level::Warn
    } else {
        Level::Pass
    };
    let os = if device.os.is_empty() { "unknown" } else { &device.os };
    let mut rows = vec![
        HealthRow::new(
            ID_TAILSCALE_STATUS,
            "Tailscale",
            if device.online { Level::Pass } else { Level::Fail },
            last_seen_text(device),
            0.0,
        ),
        HealthRow::new(ID_TAILSCALE_LINK, "Connection", link, format!("{}{traffic}", link_label(device)), 0.0),
        HealthRow::new(ID_DEVICE_TYPE, "Device type", Level::Pass, format!("{} · {os}", device.kind), 0.0),
    ];
    let ip = primary_ip(device);
    if !ip.is_empty() {
        rows.push(HealthRow::new(ID_TAILSCALE_IP, "Tailscale IP", Level::Pass, ip, 0.0));
    }
    if !device.dns_name.is_empty() {
        rows.push(HealthRow::new(ID_MAGIC_DNS, "MagicDNS", Level::Pass, device.dns_name.clone(), 0.0));
    }
    let expiry = key_expiry_info(Some(device), now);
    if !expiry.text.is_empty() {
        rows.push(HealthRow::new(ID_TAILSCALE_KEY_EXPIRY, "Node key", expiry.level, expiry.text, 0.0));
    }
    if !device.tags.is_empty() {
        rows.push(HealthRow::new(ID_TAILSCALE_TAGS, "Tags", Level::Pass, device.tags.join(", "), 0.0));
    }
    rows
}

// ---- workloads ----

/// `containerState`, first match wins.
pub fn container_state(c: &ContainerMetrics) -> Level {
    if c.oom_killed {
        return Level::Fail;
    }
    if c.state == "running" {
        return match c.health.as_str() {
            "unhealthy" => Level::Fail,
            "starting" => Level::Running,
            _ => Level::Pass,
        };
    }
    match c.state.as_str() {
        "restarting" => Level::Fail,
        "paused" => Level::Warn,
        "exited" if matches!(c.runtime, Some(ContainerRuntime::Pve | ContainerRuntime::Lxc)) => Level::Idle,
        "exited" | "dead" => Level::Warn,
        _ => Level::Unknown,
    }
}

/// `containerWarningId`: `container-<runtime|docker>-<name>`.
pub fn container_warning_id(c: &ContainerMetrics) -> String {
    let runtime = c.runtime.map_or("docker", ContainerRuntime::as_str);
    format!("container-{runtime}-{}", c.name)
}

/// `containerDetail`: runtime, CPU, memory, restarts, then health or status.
pub fn container_detail(c: &ContainerMetrics) -> String {
    let mut parts = Vec::new();
    if let Some(runtime) = c.runtime {
        parts.push(runtime.as_str().to_owned());
    }
    if let Some(cpu) = c.cpu_percent {
        parts.push(format!("cpu {}%", to_fixed(cpu, 1)));
    }
    if let (Some(pct), Some(usage)) = (c.mem_percent, c.mem_usage_bytes) {
        parts.push(format!("mem {} ({}%)", format_bytes(usage as f64), to_fixed(pct, 0)));
    }
    if c.restarts > 0 {
        parts.push(format!("{} restarts", c.restarts));
    }
    if !c.health.is_empty() && c.health != "none" {
        parts.push(c.health.clone());
    } else {
        parts.push(if c.status.is_empty() { c.state.clone() } else { c.status.clone() });
    }
    parts.join(" · ")
}

/// One row per workload: id [`container_warning_id`], label name, detail [`container_detail`].
pub fn container_rows(containers: &[ContainerMetrics]) -> Vec<HealthRow> {
    containers
        .iter()
        .map(|c| HealthRow::new(container_warning_id(c), c.name.clone(), container_state(c), container_detail(c), 0.0))
        .collect()
}

/// The `partial-telemetry` warn row for a snapshot whose workload probes
/// were cut off; detail is [`ServerSnapshot::partial`]. `None` when complete.
/// Judged without history: [`partial_row_with`] with no previous snapshot.
pub fn partial_row(snapshot: &ServerSnapshot) -> Option<HealthRow> {
    partial_row_with(snapshot, None)
}

/// The `partial-telemetry` row given the host's previous snapshot: warn
/// only when partial telemetry is sustained (see [`partial_warns`]),
/// otherwise a calm `idle` information row with the same detail, so one
/// intermittent cut-off never flips the host between pass and warn.
pub fn partial_row_with(snapshot: &ServerSnapshot, previous: Option<&ServerSnapshot>) -> Option<HealthRow> {
    let reason = snapshot.partial.as_deref()?;
    let level = if partial_warns(snapshot, previous) { Level::Warn } else { Level::Idle };
    Some(HealthRow::new(ID_PARTIAL_TELEMETRY, LABEL_PARTIAL_TELEMETRY, level, reason, 0.0))
}

/// Partial telemetry warns when `snapshot` is partial and so was the host's
/// previous snapshot (two in a row), or when there is no previous snapshot
/// to compare with.
pub fn partial_warns(snapshot: &ServerSnapshot, previous: Option<&ServerSnapshot>) -> bool {
    snapshot.partial.is_some() && previous.is_none_or(|p| p.partial.is_some())
}

// ---- privacy display ----

/// `displayMetricLabel`: in privacy mode disk labels become `Disk volume` (keeping ` +N`).
pub fn display_metric_label(row: &HealthRow, privacy: bool) -> String {
    if privacy && row.id.starts_with("disk-") {
        let grouped = row
            .label
            .rfind(" +")
            .map(|at| &row.label[at..])
            .filter(|suffix| suffix.len() > 2 && suffix[2..].bytes().all(|b| b.is_ascii_digit()))
            .unwrap_or("");
        return format!("Disk volume{grouped}");
    }
    row.label.clone()
}

/// `displayMetricDetail`: privacy mode hides uptime hostnames, IPs, DNS
/// names, tags, unit names, and the host named by a partial-telemetry reason.
pub fn display_metric_detail(row: &HealthRow, privacy: bool) -> String {
    if !privacy {
        return row.detail.clone();
    }
    let first = || row.detail.split(" · ").next().unwrap_or("").to_owned();
    match row.id.as_str() {
        ID_UPTIME | ID_SYSTEMD_FAILED => first(),
        ID_TAILSCALE_IP => "100.x.x.x".into(),
        ID_MAGIC_DNS => "host.tailnet.example".into(),
        ID_TAILSCALE_TAGS => "Private tags".into(),
        ID_PARTIAL_TELEMETRY => PRIVATE_PARTIAL.into(),
        _ => row.detail.clone(),
    }
}

/// `displayContainerName`: in privacy mode `Container NN` / `VM NN` by list position.
pub fn display_container_name(c: &ContainerMetrics, index: usize, privacy: bool) -> String {
    if !privacy {
        return c.name.clone();
    }
    let prefix = if matches!(c.runtime, Some(ContainerRuntime::Kvm | ContainerRuntime::Pve)) { "VM" } else { "Container" };
    format!("{prefix} {:02}", index + 1)
}

/// `displayError`: privacy mode replaces any remote error with a fixed sentence.
pub fn display_error(error: &str, privacy: bool) -> String {
    if privacy && !error.is_empty() { PRIVATE_ERROR.to_owned() } else { error.to_owned() }
}

// ---- host roll-up ----

/// Tailnet scan state the roll-up depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TailnetScan<'a> {
    /// The first `tailscale status` scan has finished.
    pub initial_scan_complete: bool,
    /// Last scan error; empty when the scan succeeded.
    pub error: &'a str,
}

/// Everything `summaryFor` / `activeIssuesFor` read for one monitored target.
#[derive(Debug, Clone, Copy)]
pub struct HostContext<'a> {
    /// Monitored target (mute key).
    pub host: &'a str,
    /// Matching tailnet device, if any.
    pub device: Option<&'a TailnetDevice>,
    pub tailnet: TailnetScan<'a>,
    /// Latest snapshot for the host.
    pub snapshot: Option<&'a ServerSnapshot>,
    /// The last fetch for this host failed.
    pub fetch_failed: bool,
    pub mutes: &'a MuteSet,
    pub now: SystemTime,
}

impl HostContext<'_> {
    fn muted(&self, id: &str) -> bool {
        self.mutes.is_muted(self.host, id)
    }

    fn tailnet_error_muted(&self) -> bool {
        !self.tailnet.error.is_empty() && self.mutes.is_muted(TAILNET_PSEUDO_HOST, TAILNET_ERROR_ID)
    }

    fn ssh_failed(&self) -> bool {
        self.fetch_failed || self.snapshot.is_some_and(|s| !s.error.is_empty())
    }
}

/// `summaryFor`: the host roll-up.
///
/// Muted host → pass. No device → pass if `not-on-tailnet` or the tailnet
/// error is muted, else fail once the first scan finished cleanly, else
/// unknown. Offline → fail (pass if `tailscale-status` muted). Key expiry
/// fail → fail, warn → at least warn (skipped if `tailscale-key-expiry`
/// muted). Non-Linux → worst so far. SSH failure → fail unless `ssh-error`
/// is muted (then worst so far without vitals). No snapshot → unknown (worst
/// if `no-telemetry` muted). Then the first unmuted failing host metric row
/// or workload fails; any warn, or an unmuted `partial-telemetry`, → warn.
///
/// Judged without history: [`summarize_host_with`] with no previous snapshot.
pub fn summarize_host(ctx: &HostContext) -> Level {
    summarize_host_with(ctx, None)
}

/// [`summarize_host`] given the host's snapshot before `ctx.snapshot`:
/// partial telemetry only warns per [`partial_warns`].
pub fn summarize_host_with(ctx: &HostContext, previous: Option<&ServerSnapshot>) -> Level {
    if ctx.mutes.is_host_muted(ctx.host) {
        return Level::Pass;
    }
    let Some(device) = ctx.device else {
        if ctx.muted(ID_NOT_ON_TAILNET) || ctx.tailnet_error_muted() {
            return Level::Pass;
        }
        return if ctx.tailnet.initial_scan_complete && ctx.tailnet.error.is_empty() { Level::Fail } else { Level::Unknown };
    };
    if !device.online {
        return if ctx.muted(ID_TAILSCALE_STATUS) { Level::Pass } else { Level::Fail };
    }
    let mut worst = Level::Pass;
    if !ctx.muted(ID_TAILSCALE_KEY_EXPIRY) {
        match key_expiry_info(Some(device), ctx.now).level {
            Level::Fail => return Level::Fail,
            Level::Warn => worst = Level::Warn,
            _ => {}
        }
    }
    if !device.supports_metrics {
        return worst;
    }
    if ctx.ssh_failed() {
        if !ctx.muted(ID_SSH_ERROR) {
            return Level::Fail;
        }
        if ctx.snapshot.is_none_or(|s| s.host.is_none()) {
            return worst;
        }
    }
    let Some(snapshot) = ctx.snapshot else {
        return if ctx.muted(ID_NO_TELEMETRY) { worst } else { Level::Unknown };
    };
    judge_snapshot(snapshot, previous, ctx.host, ctx.mutes, worst)
}

/// Unmuted host metric rows, workloads, then partial telemetry: first fail
/// wins, any warn → warn.
fn judge_snapshot(
    snapshot: &ServerSnapshot,
    previous: Option<&ServerSnapshot>,
    host: &str,
    mutes: &MuteSet,
    mut worst: Level,
) -> Level {
    let mut rows = snapshot.host.as_ref().map(|info| host_rows(info, None, 0.0)).unwrap_or_default();
    rows.extend(partial_row_with(snapshot, previous));
    let states = rows
        .iter()
        .filter(|row| !mutes.is_muted(host, &row.id))
        .map(|row| row.level)
        .chain(
            snapshot
                .containers
                .iter()
                .filter(|c| !mutes.is_muted(host, &container_warning_id(c)))
                .map(container_state),
        );
    for state in states {
        match state {
            Level::Fail => return Level::Fail,
            Level::Warn => worst = Level::Warn,
            _ => {}
        }
    }
    worst
}

// ---- active issues ----

/// One unmuted problem for the alerts list (`activeIssuesFor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Monitored target, or `__tailnet__` for the tailnet-wide error.
    pub host: String,
    /// Mute id.
    pub id: String,
    pub state: Level,
    pub label: String,
}

/// `activeIssuesFor`: the unmuted problems behind [`summarize_host`], in
/// the same order, with display labels (`privacy` masks names).
///
/// Judged without history: [`active_issues_with`] with no previous snapshot.
pub fn active_issues(ctx: &HostContext, privacy: bool) -> Vec<Issue> {
    active_issues_with(ctx, None, privacy)
}

/// [`active_issues`] given the host's snapshot before `ctx.snapshot`, in
/// step with [`summarize_host_with`].
pub fn active_issues_with(ctx: &HostContext, previous: Option<&ServerSnapshot>, privacy: bool) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut push = |id: &str, state: Level, label: String| {
        issues.push(Issue { host: ctx.host.to_owned(), id: id.to_owned(), state, label });
    };
    if ctx.mutes.is_host_muted(ctx.host) {
        return issues;
    }
    let Some(device) = ctx.device else {
        if ctx.muted(ID_NOT_ON_TAILNET) || ctx.tailnet_error_muted() {
            return issues;
        }
        if ctx.tailnet.initial_scan_complete && ctx.tailnet.error.is_empty() {
            push(ID_NOT_ON_TAILNET, Level::Fail, "Not on tailnet".into());
        } else {
            push(ID_NOT_ON_TAILNET, Level::Unknown, "Awaiting tailnet".into());
        }
        return issues;
    };
    if !device.online {
        if !ctx.muted(ID_TAILSCALE_STATUS) {
            push(ID_TAILSCALE_STATUS, Level::Fail, "Offline".into());
        }
        return issues;
    }
    let expiry = key_expiry_info(Some(device), ctx.now);
    if matches!(expiry.level, Level::Warn | Level::Fail) && !ctx.muted(ID_TAILSCALE_KEY_EXPIRY) {
        push(ID_TAILSCALE_KEY_EXPIRY, expiry.level, expiry.text);
    }
    if !device.supports_metrics {
        return issues;
    }
    if ctx.ssh_failed() {
        if !ctx.muted(ID_SSH_ERROR) {
            push(ID_SSH_ERROR, Level::Fail, "SSH error".into());
        }
        if ctx.snapshot.is_none_or(|s| s.host.is_none()) {
            return issues;
        }
    }
    let Some(snapshot) = ctx.snapshot else {
        if !ctx.muted(ID_NO_TELEMETRY) {
            push(ID_NO_TELEMETRY, Level::Unknown, "Awaiting telemetry".into());
        }
        return issues;
    };
    let rows = snapshot.host.as_ref().map(|info| host_rows(info, None, 0.0)).unwrap_or_default();
    for row in rows.iter().filter(|row| !ctx.muted(&row.id)) {
        if matches!(row.level, Level::Fail | Level::Warn) {
            let suffix = if row.value > 0.0 {
                format!(" {}%", percent_suffix(row.value))
            } else {
                format!(" · {}", display_metric_detail(row, privacy))
            };
            push(&row.id, row.level, format!("{}{suffix}", display_metric_label(row, privacy)));
        }
    }
    for (index, c) in snapshot.containers.iter().enumerate() {
        let id = container_warning_id(c);
        if ctx.muted(&id) {
            continue;
        }
        let state = container_state(c);
        if matches!(state, Level::Fail | Level::Warn) {
            let why = if !c.health.is_empty() && c.health != "none" { &c.health } else { &c.state };
            push(&id, state, format!("{} ({why})", display_container_name(c, index, privacy)));
        }
    }
    if partial_warns(snapshot, previous) && !ctx.muted(ID_PARTIAL_TELEMETRY) {
        push(ID_PARTIAL_TELEMETRY, Level::Warn, LABEL_PARTIAL_TELEMETRY.into());
    }
    issues
}

/// The tailnet-wide issue from `fleetActiveIssues`, unless muted or absent.
pub fn tailnet_issue(tailnet_error: &str, mutes: &MuteSet) -> Option<Issue> {
    (!tailnet_error.is_empty() && !mutes.is_muted(TAILNET_PSEUDO_HOST, TAILNET_ERROR_ID)).then(|| Issue {
        host: TAILNET_PSEUDO_HOST.to_owned(),
        id: TAILNET_ERROR_ID.to_owned(),
        state: Level::Fail,
        label: "Tailscale error".to_owned(),
    })
}

// ---- fleet ----

/// `worstState` over per-host [`summarize_host`] levels: an unmuted tailnet
/// error is unknown outright; otherwise fail > warn > unknown > pass, and
/// no hosts is unknown.
pub fn fleet_worst(levels: impl IntoIterator<Item = Level>, tailnet_error: bool, mutes: &MuteSet) -> Level {
    if tailnet_error && !mutes.is_muted(TAILNET_PSEUDO_HOST, TAILNET_ERROR_ID) {
        return Level::Unknown;
    }
    let order = [Level::Fail, Level::Warn, Level::Unknown, Level::Pass];
    let mut rank = order.len();
    for level in levels {
        if let Some(current) = worst_rank(level)
            && current < rank
        {
            rank = current;
        }
    }
    order.get(rank).copied().unwrap_or(Level::Unknown)
}

/// `hostIndicatorState`: a host reads pass until the startup sweep completes.
pub fn indicator_level(sweep_done: bool, summary: Level) -> Level {
    if sweep_done { summary } else { Level::Pass }
}

// ---- notifications ----

/// `summaryForSnapshot`: judge one snapshot on its own (used for transitions).
pub fn summary_for_snapshot(snapshot: Option<&ServerSnapshot>, host: &str, mutes: &MuteSet) -> Level {
    summary_for_snapshot_with(snapshot, None, host, mutes)
}

/// [`summary_for_snapshot`] given the snapshot before it: partial telemetry
/// only warns per [`partial_warns`].
pub fn summary_for_snapshot_with(
    snapshot: Option<&ServerSnapshot>,
    previous: Option<&ServerSnapshot>,
    host: &str,
    mutes: &MuteSet,
) -> Level {
    let Some(snapshot) = snapshot else {
        return if mutes.is_muted(host, ID_NO_TELEMETRY) { Level::Pass } else { Level::Unknown };
    };
    if !snapshot.error.is_empty() {
        return if mutes.is_muted(host, ID_SSH_ERROR) { Level::Pass } else { Level::Fail };
    }
    judge_snapshot(snapshot, previous, host, mutes, Level::Pass)
}

/// `describeProblems`: up to four unmuted problems, comma separated.
pub fn describe_problems(snapshot: Option<&ServerSnapshot>, host: &str, mutes: &MuteSet, privacy: bool) -> String {
    describe_problems_with(snapshot, None, host, mutes, privacy)
}

/// [`describe_problems`] given the snapshot before it, in step with
/// [`summary_for_snapshot_with`].
pub fn describe_problems_with(
    snapshot: Option<&ServerSnapshot>,
    previous: Option<&ServerSnapshot>,
    host: &str,
    mutes: &MuteSet,
    privacy: bool,
) -> String {
    let Some(snapshot) = snapshot else { return String::new() };
    let mut problems = Vec::new();
    let rows = snapshot.host.as_ref().map(|info| host_rows(info, None, 0.0)).unwrap_or_default();
    for row in rows.iter().filter(|row| !mutes.is_muted(host, &row.id)) {
        if matches!(row.level, Level::Fail | Level::Warn) {
            let suffix = if row.value > 0.0 {
                format!(" {}%", percent_suffix(row.value))
            } else {
                format!(" {}", display_metric_detail(row, privacy))
            };
            problems.push(format!("{}{suffix}", display_metric_label(row, privacy)));
        }
    }
    for (index, c) in snapshot.containers.iter().enumerate() {
        if mutes.is_muted(host, &container_warning_id(c)) {
            continue;
        }
        if matches!(container_state(c), Level::Fail | Level::Warn) {
            let why = if c.health != "none" { &c.health } else { &c.state };
            problems.push(format!("{}: {why}", display_container_name(c, index, privacy)));
        }
    }
    if partial_warns(snapshot, previous) && !mutes.is_muted(host, ID_PARTIAL_TELEMETRY) {
        problems.push(LABEL_PARTIAL_TELEMETRY.to_owned());
    }
    problems.truncate(4);
    problems.join(", ")
}

/// Base notification title and whether it is critical for a summary
/// transition, per `maybeNotify`; `None` when nothing is announced.
pub fn transition_title(prev: Level, next: Level) -> Option<(&'static str, bool)> {
    if prev == next {
        return None;
    }
    match (prev, next) {
        (_, Level::Fail) => Some((TITLE_ALERT, true)),
        (Level::Pass, Level::Warn) => Some((TITLE_WARNING, false)),
        (Level::Fail | Level::Warn, Level::Pass) => Some((TITLE_RECOVERED, false)),
        (_, Level::Unknown) => Some((TITLE_UNREACHABLE, true)),
        _ => None,
    }
}

/// A desktop notification to send. Pass `title` and `body` through
/// [`plain`] when sending; dedupe with [`NotificationDedupe`] on `state` and `body`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostNotification {
    /// `"<base title> · <display host>"`.
    pub title: String,
    pub body: String,
    /// Critical urgency (alerts and unreachable).
    pub critical: bool,
    /// Summary of the new snapshot.
    pub state: Level,
}

/// `maybeNotify` minus the dedupe: compare [`summary_for_snapshot`] of the
/// previous and new snapshot. Skipped before the startup sweep completes,
/// for a muted host, or without a previous snapshot. `display_host` is the
/// (privacy-aware) host name for the title.
///
/// Judges each snapshot without history, so intermittent partial telemetry
/// flaps between warning and recovered; prefer [`notification_for_with`].
pub fn notification_for(
    host: &str,
    display_host: &str,
    previous: Option<&ServerSnapshot>,
    next: &ServerSnapshot,
    sweep_done: bool,
    mutes: &MuteSet,
    privacy: bool,
) -> Option<HostNotification> {
    if !sweep_done || mutes.is_host_muted(host) {
        return None;
    }
    let previous = previous?;
    notify(host, display_host, summary_for_snapshot(Some(previous), host, mutes), next, None, mutes, privacy)
}

/// The snapshots behind one notification: the new one, the one it
/// replaces, and the one before that (which decides whether `previous`'s
/// partial telemetry was warning).
#[derive(Debug, Clone, Copy)]
pub struct Transition<'a> {
    pub before_previous: Option<&'a ServerSnapshot>,
    pub previous: Option<&'a ServerSnapshot>,
    pub next: &'a ServerSnapshot,
}

/// [`notification_for`] that judges each snapshot against the one before
/// it ([`summary_for_snapshot_with`]): a single partial snapshot between
/// complete ones announces nothing; the second partial in a row warns, and
/// the complete snapshot after it recovers. Same gates as
/// [`notification_for`].
pub fn notification_for_with(
    host: &str,
    display_host: &str,
    transition: Transition,
    sweep_done: bool,
    mutes: &MuteSet,
    privacy: bool,
) -> Option<HostNotification> {
    if !sweep_done || mutes.is_host_muted(host) {
        return None;
    }
    let previous = transition.previous?;
    let prev_state = summary_for_snapshot_with(Some(previous), transition.before_previous, host, mutes);
    notify(host, display_host, prev_state, transition.next, Some(previous), mutes, privacy)
}

/// The notification for a move from `prev_state` to `next`, judged against
/// `next_previous`.
fn notify(
    host: &str,
    display_host: &str,
    prev_state: Level,
    next: &ServerSnapshot,
    next_previous: Option<&ServerSnapshot>,
    mutes: &MuteSet,
    privacy: bool,
) -> Option<HostNotification> {
    let next_state = summary_for_snapshot_with(Some(next), next_previous, host, mutes);
    let (title, critical) = transition_title(prev_state, next_state)?;
    let mut body = describe_problems_with(Some(next), next_previous, host, mutes, privacy);
    if body.is_empty() {
        body = display_error(&next.error, privacy);
    }
    if body.is_empty() {
        body = RECOVERED_BODY.to_owned();
    }
    Some(HostNotification { title: format!("{title} · {display_host}"), body, critical, state: next_state })
}

/// Remembers the last notification key per host so repeats are suppressed.
#[derive(Debug, Clone, Default)]
pub struct NotificationDedupe {
    last: HashMap<String, String>,
}

impl NotificationDedupe {
    /// Dedupe key `host|state|body`.
    pub fn key(host: &str, state: Level, body: &str) -> String {
        format!("{host}|{}|{body}", level_name(state))
    }

    /// True (and remembered) unless this host's last notification had the same key.
    pub fn should_send(&mut self, host: &str, state: Level, body: &str) -> bool {
        let key = Self::key(host, state, body);
        if self.last.get(host) == Some(&key) {
            return false;
        }
        self.last.insert(host.to_owned(), key);
        true
    }
}
