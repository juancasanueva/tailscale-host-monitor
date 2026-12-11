//! Fleet matrix rows (pure data): one [`FleetRow`] per monitored host,
//! built from [`AppState`] with every name, address, mount and error
//! already privacy-masked, plus the sort modes and the reorder helper.

use std::cmp::Ordering;
use std::time::SystemTime;

use thm_core::health::{self, Level};
use thm_core::TailnetDevice;

use crate::format;
use crate::state::AppState;

/// Fleet sort modes (reference `FleetView.qml` / artboard `SORTL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortMode {
    /// The user's custom order (`monitoredHosts`).
    #[default]
    Order,
    /// fail < warn < unknown < pass, then name.
    Alerts,
    /// Descending CPU fraction, then name.
    Cpu,
    /// Descending memory fraction, then name.
    Ram,
    /// Descending worst-disk fraction, then name.
    Disk,
}

impl SortMode {
    pub const ALL: [SortMode; 5] = [SortMode::Order, SortMode::Alerts, SortMode::Cpu, SortMode::Ram, SortMode::Disk];

    pub fn label(self) -> &'static str {
        match self {
            SortMode::Order => "Order",
            SortMode::Alerts => "Alerts",
            SortMode::Cpu => "CPU",
            SortMode::Ram => "RAM",
            SortMode::Disk => "Disk",
        }
    }
}

/// One metric cell: percentage, judged level, caption.
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    /// 0..=100, for the value text and the mini bar.
    pub pct: f32,
    pub level: Level,
    pub sub: String,
}

impl Metric {
    fn new(frac: f64, level: Level, sub: String) -> Self {
        let pct = if frac.is_finite() { (frac * 100.0).clamp(0.0, 100.0) as f32 } else { 0.0 };
        Self { pct, level, sub }
    }

    /// `42%`.
    pub fn value(&self) -> String {
        format!("{}%", self.pct.round() as i64)
    }
}

/// The LINK · RTT cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub text: String,
    pub sub: String,
    pub level: Level,
}

/// Everything one Fleet row shows (privacy already applied).
#[derive(Debug, Clone, PartialEq)]
pub struct FleetRow {
    /// Monitored target (never shown; used for commands).
    pub target: String,
    /// Position in the custom order.
    pub order: usize,
    pub name: String,
    pub level: Level,
    pub is_self: bool,
    pub muted: bool,
    pub selected: bool,
    /// `100.x.y.z · up 3d 4h`.
    pub address: String,
    /// MagicDNS name for the tooltip (masked).
    pub dns: String,
    pub link: Link,
    /// Online Linux host with host metrics (artboard `liveSnap`).
    pub live: bool,
    /// Why the metric cells are empty (`naReason`).
    pub na_reason: String,
    pub cpu: Option<Metric>,
    pub mem: Option<Metric>,
    pub disk: Option<Metric>,
    pub cpu_frac: Option<f64>,
    pub mem_frac: Option<f64>,
    pub disk_frac: Option<f64>,
    pub containers: usize,
    pub vms: usize,
    /// Unmuted warn/fail alerts (0 unless the indicator is warn/fail).
    pub alerts: usize,
    /// Remote or fetch error (masked in privacy mode).
    pub error: Option<String>,
    pub ssh_ok: bool,
    pub can_refresh: bool,
}

impl FleetRow {
    /// Caption under the workload counts: `2 alerts`, `muted`, `clean`.
    pub fn workload_note(&self) -> String {
        match self.alerts {
            0 if self.muted => "muted".into(),
            0 if self.live => "clean".into(),
            0 => String::new(),
            1 => "1 alert".into(),
            n => format!("{n} alerts"),
        }
    }
}

/// Fleet header totals (artboard `fleet()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    pub fail: usize,
    pub warn: usize,
    pub unknown: usize,
    pub pass: usize,
    pub containers: usize,
    pub vms: usize,
}

impl Totals {
    pub fn of(rows: &[FleetRow]) -> Self {
        let mut t = Totals::default();
        for row in rows {
            match row.level {
                Level::Fail => t.fail += 1,
                Level::Warn => t.warn += 1,
                Level::Pass => t.pass += 1,
                _ => t.unknown += 1,
            }
            if row.live {
                t.containers += row.containers;
                t.vms += row.vms;
            }
        }
        t
    }

    /// Non-zero `(level, count)` pairs in fail, warn, unknown, pass order.
    pub fn levels(&self) -> Vec<(Level, usize)> {
        [(Level::Fail, self.fail), (Level::Warn, self.warn), (Level::Unknown, self.unknown), (Level::Pass, self.pass)]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect()
    }
}

/// Mask a mount path in privacy mode, keeping a grouped-member suffix.
pub fn display_mount(mount: &str, more: usize, privacy: bool) -> String {
    let base = if privacy { "Disk volume" } else { mount };
    if more > 0 { format!("{base} +{more}") } else { base.to_owned() }
}

/// `41.2 / 64 GiB`, `0.6 / 3.7 GiB` (used = total − available, as judged;
/// totals of 10 GiB and more are whole numbers, like the artboard).
pub fn mem_caption(total: u64, available: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let used = total.saturating_sub(available) as f64 / GIB;
    let total = total as f64 / GIB;
    if total >= 10.0 { format!("{used:.1} / {total:.0} GiB") } else { format!("{used:.1} / {total:.1} GiB") }
}

fn link_info(state: &AppState, target: &str, device: Option<&TailnetDevice>) -> Link {
    let link = |text: &str, sub: String, level| Link { text: text.to_owned(), sub, level };
    if state.is_stale(target) {
        return link("Not on tailnet", "—".into(), Level::Fail);
    }
    let Some(d) = device else {
        return if state.initial_scan_complete {
            link("Tailnet unavailable", "—".into(), Level::Unknown)
        } else {
            link("Waiting for tailnet", "—".into(), Level::Unknown)
        };
    };
    let text = health::link_label(d);
    if d.is_self {
        return Link { text, sub: "local".into(), level: Level::Pass };
    }
    if !d.online {
        let sub = format::ago_iso(&d.last_seen, SystemTime::now()).unwrap_or_else(|| "—".into());
        return Link { text, sub, level: Level::Fail };
    }
    let level = if text.starts_with("DERP") { Level::Warn } else { Level::Pass };
    let sub = match state.snapshots.get(target).and_then(|s| s.rtt_ms) {
        Some(ms) => format!("{ms} ms"),
        None => "—".into(),
    };
    Link { text, sub, level }
}

fn na_reason(state: &AppState, target: &str, device: Option<&TailnetDevice>, error: bool) -> String {
    if state.is_stale(target) {
        return "not on tailnet".into();
    }
    let Some(d) = device else {
        return if state.initial_scan_complete { "tailnet unavailable".into() } else { "waiting for tailnet".into() };
    };
    if !d.supports_metrics {
        return if d.kind.is_empty() { "no metrics".into() } else { format!("no metrics · {}", d.kind) };
    }
    if !d.online {
        return "offline".into();
    }
    if error {
        return "SSH error".into();
    }
    if state.in_flight.as_deref() == Some(target) {
        "fetching…".into()
    } else if state.queue.contains(target) {
        "queued".into()
    } else {
        "waiting for first scan".into()
    }
}

/// Build one row per monitored host, in the custom order.
pub fn build_rows(state: &AppState) -> Vec<FleetRow> {
    let privacy = state.privacy();
    let selected = state.selected();
    state
        .monitored()
        .iter()
        .enumerate()
        .map(|(order, target)| {
            let device = state.device_for(target);
            let snapshot = state.snapshots.get(target);
            let level = state.indicator(target);
            let online = device.is_some_and(|d| d.online) && !state.is_stale(target);
            let summary = state.host_summary(target).filter(|s| s.has_data);
            let live = online && device.is_some_and(|d| d.supports_metrics) && summary.is_some();
            let info = snapshot.and_then(|s| s.host.as_ref());

            let raw_error = state
                .fetch_errors
                .get(target)
                .cloned()
                .or_else(|| snapshot.map(|s| s.error.clone()))
                .filter(|e| !e.is_empty());
            let error = raw_error.as_deref().map(|e| health::display_error(&health::plain(e), privacy));

            let (mut cpu, mut mem, mut disk) = (None, None, None);
            let (mut cpu_frac, mut mem_frac, mut disk_frac) = (None, None, None);
            let (mut containers, mut vms) = (0, 0);
            let mut uptime = String::new();
            if let (true, Some(s), Some(info)) = (live, summary.as_ref(), info) {
                let per_core = health::cpu_load_frac(info);
                cpu = Some(Metric::new(s.cpu_frac, s.cpu_state, format!("load {} / core", health::to_fixed(per_core, 2))));
                mem = Some(Metric::new(s.mem_frac, s.mem_state, mem_caption(info.mem_total_bytes, info.mem_available_bytes)));
                let worst = s.disk_mount.as_deref().and_then(|m| info.disks.iter().rev().find(|d| d.mount == m));
                if let Some(d) = worst {
                    let more = d.shared_mounts.as_ref().map_or(0, Vec::len);
                    disk = Some(Metric::new(s.disk_frac, s.disk_state, display_mount(&d.mount, more, privacy)));
                    disk_frac = Some(s.disk_frac);
                }
                cpu_frac = Some(s.cpu_frac);
                mem_frac = Some(s.mem_frac);
                containers = s.containers;
                vms = s.vms;
                uptime = s.uptime_text.clone();
            }

            let ip = device.map(health::primary_ip).filter(|ip| !ip.is_empty());
            let mut address = match ip {
                Some(ip) => state.display_ip(&ip),
                None => "no tailnet address".into(),
            };
            if !uptime.is_empty() {
                address.push_str(&format!(" · up {uptime}"));
            }

            let alerts = if matches!(level, Level::Warn | Level::Fail) {
                state.issues(target).iter().filter(|i| matches!(i.state, Level::Warn | Level::Fail)).count()
            } else {
                0
            };

            FleetRow {
                target: target.clone(),
                order,
                name: state.display_host(target),
                level,
                is_self: device.is_some_and(|d| d.is_self),
                muted: state.config.mutes.is_host_muted(target),
                selected: selected == Some(target.as_str()),
                address,
                dns: state.display_dns(target),
                link: link_info(state, target, device),
                live,
                na_reason: na_reason(state, target, device, raw_error.is_some()),
                cpu,
                mem,
                disk,
                cpu_frac,
                mem_frac,
                disk_frac,
                containers,
                vms,
                alerts,
                error,
                ssh_ok: state.can_ssh(target),
                can_refresh: state.can_fetch(target),
            }
        })
        .collect()
}

/// Alerts rank: fail (0) < warn (1) < unknown (2) < pass (3); idle and
/// running (never host roll-ups) last.
pub fn alert_rank(level: Level) -> u8 {
    match level {
        Level::Fail => 0,
        Level::Warn => 1,
        Level::Unknown => 2,
        Level::Pass => 3,
        Level::Idle | Level::Running => 4,
    }
}

fn by_name(a: &FleetRow, b: &FleetRow) -> Ordering {
    a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name))
}

/// Descending on `key` (missing values sort as −1, i.e. last), then name.
fn by_desc(a: Option<f64>, b: Option<f64>) -> Ordering {
    b.unwrap_or(-1.0).total_cmp(&a.unwrap_or(-1.0))
}

/// Sort rows in place for `mode`; `Order` restores the custom order.
pub fn sort_rows(rows: &mut [FleetRow], mode: SortMode) {
    match mode {
        SortMode::Order => rows.sort_by_key(|r| r.order),
        SortMode::Alerts => rows.sort_by(|a, b| alert_rank(a.level).cmp(&alert_rank(b.level)).then_with(|| by_name(a, b))),
        SortMode::Cpu => rows.sort_by(|a, b| by_desc(a.cpu_frac, b.cpu_frac).then_with(|| by_name(a, b))),
        SortMode::Ram => rows.sort_by(|a, b| by_desc(a.mem_frac, b.mem_frac).then_with(|| by_name(a, b))),
        SortMode::Disk => rows.sort_by(|a, b| by_desc(a.disk_frac, b.disk_frac).then_with(|| by_name(a, b))),
    }
}

/// Move `target` one place up (`up`) or down in the custom order.
/// Returns false (and leaves `hosts` unchanged) at the edges or when absent.
pub fn move_target(hosts: &mut [String], target: &str, up: bool) -> bool {
    let Some(at) = hosts.iter().position(|h| h == target) else { return false };
    let to = if up { at.checked_sub(1) } else { Some(at + 1).filter(|i| *i < hosts.len()) };
    match to {
        Some(to) => {
            hosts.swap(at, to);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use thm_core::config::AppConfig;
    use thm_core::{DiskMetrics, HostMetrics, ServerSnapshot, TailnetDevice, TailnetSnapshot};

    fn row(name: &str, order: usize, level: Level, cpu: Option<f64>) -> FleetRow {
        FleetRow {
            target: name.into(),
            order,
            name: name.into(),
            level,
            is_self: false,
            muted: false,
            selected: false,
            address: String::new(),
            dns: String::new(),
            link: Link { text: String::new(), sub: String::new(), level: Level::Pass },
            live: cpu.is_some(),
            na_reason: String::new(),
            cpu: None,
            mem: None,
            disk: None,
            cpu_frac: cpu,
            mem_frac: cpu.map(|c| 1.0 - c),
            disk_frac: cpu,
            containers: 2,
            vms: 1,
            alerts: 0,
            error: None,
            ssh_ok: true,
            can_refresh: true,
        }
    }

    fn names(rows: &[FleetRow]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn alerts_sort_ranks_fail_warn_unknown_pass_then_name() {
        let mut rows = vec![
            row("pass-b", 0, Level::Pass, None),
            row("unk", 1, Level::Unknown, None),
            row("Warn-z", 2, Level::Warn, None),
            row("fail", 3, Level::Fail, None),
            row("pass-a", 4, Level::Pass, None),
            row("warn-a", 5, Level::Warn, None),
        ];
        sort_rows(&mut rows, SortMode::Alerts);
        assert_eq!(names(&rows), ["fail", "warn-a", "Warn-z", "unk", "pass-a", "pass-b"]);
        sort_rows(&mut rows, SortMode::Order);
        assert_eq!(names(&rows), ["pass-b", "unk", "Warn-z", "fail", "pass-a", "warn-a"]);
    }

    #[test]
    fn metric_sorts_are_descending_with_missing_last_and_name_ties() {
        let mut rows = vec![
            row("none", 0, Level::Pass, None),
            row("low", 1, Level::Pass, Some(0.1)),
            row("tie-b", 2, Level::Pass, Some(0.5)),
            row("high", 3, Level::Pass, Some(0.9)),
            row("tie-a", 4, Level::Pass, Some(0.5)),
        ];
        sort_rows(&mut rows, SortMode::Cpu);
        assert_eq!(names(&rows), ["high", "tie-a", "tie-b", "low", "none"]);
        sort_rows(&mut rows, SortMode::Disk);
        assert_eq!(names(&rows), ["high", "tie-a", "tie-b", "low", "none"]);
        // mem_frac = 1 - cpu: low (0.9) first, high (0.1) last before none.
        sort_rows(&mut rows, SortMode::Ram);
        assert_eq!(names(&rows), ["low", "tie-a", "tie-b", "high", "none"]);
    }

    #[test]
    fn move_target_swaps_neighbours_and_stops_at_edges() {
        let mut hosts: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert!(move_target(&mut hosts, "b", true));
        assert_eq!(hosts, ["b", "a", "c"]);
        assert!(move_target(&mut hosts, "a", false));
        assert_eq!(hosts, ["b", "c", "a"]);
        assert!(!move_target(&mut hosts, "b", true));
        assert!(!move_target(&mut hosts, "a", false));
        assert!(!move_target(&mut hosts, "ghost", true));
        assert_eq!(hosts, ["b", "c", "a"]);
    }

    #[test]
    fn captions_and_masks() {
        assert_eq!(display_mount("/srv/media", 0, false), "/srv/media");
        assert_eq!(display_mount("/srv/media", 2, false), "/srv/media +2");
        assert_eq!(display_mount("/srv/media", 2, true), "Disk volume +2");
        assert_eq!(display_mount("/", 0, true), "Disk volume");
        let gib = 1024 * 1024 * 1024;
        assert_eq!(mem_caption(16 * gib, 12 * gib), "4.0 / 16 GiB");
        assert_eq!(mem_caption(64 * gib, 64 * gib - gib * 412 / 10), "41.2 / 64 GiB");
        assert_eq!(mem_caption(gib * 37 / 10, gib * 31 / 10), "0.6 / 3.7 GiB");
        assert_eq!(Metric::new(0.426, Level::Pass, String::new()).value(), "43%");
        assert_eq!(Metric::new(f64::NAN, Level::Pass, String::new()).pct, 0.0);
        assert_eq!(Metric::new(1.7, Level::Fail, String::new()).pct, 100.0);
    }

    #[test]
    fn totals_count_levels_and_live_workloads() {
        let rows = vec![
            row("a", 0, Level::Fail, Some(0.5)),
            row("b", 1, Level::Pass, Some(0.5)),
            row("c", 2, Level::Pass, None),
            row("d", 3, Level::Unknown, None),
        ];
        let t = Totals::of(&rows);
        assert_eq!((t.fail, t.warn, t.unknown, t.pass), (1, 0, 1, 2));
        assert_eq!((t.containers, t.vms), (4, 2));
        assert_eq!(t.levels(), [(Level::Fail, 1), (Level::Unknown, 1), (Level::Pass, 2)]);
    }

    #[test]
    fn workload_note_reads_like_the_artboard() {
        let mut r = row("a", 0, Level::Warn, Some(0.2));
        assert_eq!(r.workload_note(), "clean");
        r.alerts = 1;
        assert_eq!(r.workload_note(), "1 alert");
        r.alerts = 3;
        assert_eq!(r.workload_note(), "3 alerts");
        r.alerts = 0;
        r.muted = true;
        assert_eq!(r.workload_note(), "muted");
        r.muted = false;
        r.live = false;
        assert_eq!(r.workload_note(), "");
    }

    // ---- build_rows against a real AppState ----

    fn device(name: &str, ip: &str, online: bool, linux: bool) -> TailnetDevice {
        TailnetDevice {
            id: name.into(),
            name: name.into(),
            host_name: name.into(),
            dns_name: format!("{name}.example.ts.net."),
            os: if linux { "linux".into() } else { "macOS".into() },
            kind: if linux { "Linux server".into() } else { "macOS".into() },
            online,
            ips: vec![ip.into()],
            tags: vec![],
            last_seen: String::new(),
            active: online,
            is_self: false,
            ssh_host: format!("{name}.example.ts.net"),
            supports_metrics: linux,
            relay: None,
            cur_addr: None,
            connection_type: None,
            exit_node: None,
            exit_node_option: None,
            key_expiry: None,
            key_expired: None,
            rx_bytes: None,
            tx_bytes: None,
        }
    }

    fn snapshot(host: &str, load5: f64, mount: &str, error: &str) -> ServerSnapshot {
        let gib = 1024 * 1024 * 1024;
        ServerSnapshot {
            schema_version: 1,
            generated_at: "2026-12-11T10:00:00Z".into(),
            ssh_host: host.into(),
            host: Some(HostMetrics {
                hostname: host.into(),
                cpu_count: 4,
                load1: load5,
                load5,
                load15: load5,
                uptime_seconds: 3 * 86_400 + 4 * 3600,
                mem_total_bytes: 16 * gib,
                mem_used_bytes: 4 * gib,
                mem_available_bytes: 12 * gib,
                swap_total_bytes: 0,
                swap_used_bytes: 0,
                disks: vec![DiskMetrics {
                    mount: mount.into(),
                    total_bytes: 100 * gib,
                    used_bytes: 85 * gib,
                    avail_bytes: 15 * gib,
                    source: None,
                    fstype: None,
                    shared_mounts: Some(vec!["/srv/a".into()]),
                }],
                net_rx_bytes: 0,
                net_tx_bytes: 0,
                cpu_ticks_total: None,
                cpu_ticks_idle: None,
                os_name: None,
                kernel: None,
                cpu_temp_c: None,
                failed_units: None,
            }),
            containers: vec![],
            error: error.into(),
            rtt_ms: Some(42),
            partial: None,
        }
    }

    fn state(privacy: bool) -> AppState {
        let nas = "nas.example.ts.net".to_owned();
        let mac = "studio.example.ts.net".to_owned();
        let gone = "gone.example.ts.net".to_owned();
        let config = AppConfig {
            monitored_hosts: vec![nas.clone(), mac, gone],
            privacy_mode: privacy,
            ..AppConfig::default()
        };
        let mut snaps = BTreeMap::new();
        snaps.insert(nas.clone(), snapshot(&nas, 2.0, "/srv/secret-media", "permission denied on nas"));
        let mut state = AppState::new(config, None, None, snaps);
        state.tailnet = Some(TailnetSnapshot {
            schema_version: 1,
            generated_at: String::new(),
            backend_state: "Running".into(),
            devices: vec![device("nas", "100.101.1.2", true, true), device("studio", "100.101.1.3", true, false)],
            error: String::new(),
            version: None,
        });
        state.initial_scan_complete = true;
        state
    }

    #[test]
    fn rows_carry_live_metrics_link_and_reasons() {
        let s = state(false);
        let rows = build_rows(&s);
        assert_eq!(rows.len(), 3);
        let nas = &rows[0];
        assert_eq!(nas.name, "nas");
        assert!(nas.live);
        assert_eq!(nas.address, "100.101.1.2 · up 3d 4h");
        assert_eq!(nas.link, Link { text: "Direct".into(), sub: "42 ms".into(), level: Level::Pass });
        let cpu = nas.cpu.as_ref().unwrap();
        assert_eq!((cpu.value(), cpu.level, cpu.sub.as_str()), ("50%".to_owned(), Level::Pass, "load 0.50 / core"));
        let disk = nas.disk.as_ref().unwrap();
        assert_eq!((disk.value(), disk.level, disk.sub.as_str()), ("85%".to_owned(), Level::Fail, "/srv/secret-media +1"));
        assert_eq!(nas.mem.as_ref().unwrap().sub, "4.0 / 16 GiB");
        assert_eq!(nas.error.as_deref(), Some("permission denied on nas"));

        let mac = &rows[1];
        assert!(!mac.live && mac.cpu.is_none());
        assert_eq!(mac.na_reason, "no metrics · macOS");

        let gone = &rows[2];
        assert_eq!(gone.na_reason, "not on tailnet");
        assert_eq!(gone.link.level, Level::Fail);
        assert_eq!(gone.address, "no tailnet address");
        assert!(!gone.ssh_ok && !gone.can_refresh);
    }

    #[test]
    fn privacy_masks_names_addresses_dns_mounts_and_errors() {
        let s = state(true);
        let rows = build_rows(&s);
        let all: String = rows
            .iter()
            .map(|r| {
                format!(
                    "{} {} {} {} {} {:?} {:?}",
                    r.name,
                    r.address,
                    r.dns,
                    r.link.text,
                    r.na_reason,
                    r.disk.as_ref().map(|d| &d.sub),
                    r.error
                )
            })
            .collect();
        for secret in ["nas", "studio", "gone", "100.101", "secret-media", "permission", "example.ts.net"] {
            assert!(!all.contains(secret), "{secret} leaked: {all}");
        }
        assert_eq!(rows[0].name, "host-01");
        assert_eq!(rows[0].address, "100.x.x.x · up 3d 4h");
        assert_eq!(rows[0].disk.as_ref().unwrap().sub, "Disk volume +1");
        assert_eq!(rows[0].error.as_deref(), Some(health::PRIVATE_ERROR));
        assert_eq!(rows[1].dns, "host-02.tailnet.example");
    }
}
