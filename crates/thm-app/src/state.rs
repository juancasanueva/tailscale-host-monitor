//! Application state owned by the root view ([`crate::app_view::AppView`]).
//!
//! Plain data plus read-only derived queries the shell and the views share.
//! Mutation happens through `AppView` commands (`app_view.rs`) and the
//! scheduler (`scheduler.rs`), which keep config persistence, the fetch
//! queue and notifications consistent.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

pub use crate::queue::{FetchQueue, Sweep};

use thm_core::config::AppConfig;
use thm_core::health::{
    self, HostContext, HostNotification, Issue, Level, NotificationDedupe, TailnetScan,
};
use thm_core::rates::{self, History, HostSummary};
use thm_core::{ServerSnapshot, TailnetDevice, TailnetSnapshot};

use crate::privacy;

/// Main-pane views, in Left/Right cycling order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    Host,
    Fleet,
    Nodes,
    About,
}

impl View {
    pub const ALL: [View; 4] = [View::Host, View::Fleet, View::Nodes, View::About];

    pub fn label(self) -> &'static str {
        match self {
            View::Host => "Host",
            View::Fleet => "Fleet",
            View::Nodes => "Nodes",
            View::About => "About",
        }
    }

    fn index(self) -> usize {
        View::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }

    /// Next view, wrapping (`Right`).
    pub fn next(self) -> View {
        View::ALL[(self.index() + 1) % View::ALL.len()]
    }

    /// Previous view, wrapping (`Left`).
    pub fn prev(self) -> View {
        View::ALL[(self.index() + View::ALL.len() - 1) % View::ALL.len()]
    }
}

/// Does tailnet `device` answer to monitored `target`? Matches the SSH
/// target, MagicDNS name (with or without the trailing dot), short name,
/// OS hostname (case-insensitive) or any Tailscale IP.
pub fn device_matches(device: &TailnetDevice, target: &str) -> bool {
    let target = target.trim().trim_end_matches('.');
    if target.is_empty() {
        return false;
    }
    let names = [&device.ssh_host, &device.dns_name, &device.name, &device.host_name];
    names.iter().any(|n| {
        let n = n.trim_end_matches('.');
        !n.is_empty() && n.eq_ignore_ascii_case(target)
    }) || device.ips.iter().any(|ip| ip == target)
}

/// Everything the UI renders from.
pub struct AppState {
    pub config: AppConfig,
    /// `None` without `HOME`; config is then in-memory only.
    pub config_path: Option<PathBuf>,
    pub cache_path: Option<PathBuf>,
    /// Last config load/save problem, shown in the status text.
    pub config_error: Option<String>,

    /// Latest `tailscale status --json` result.
    pub tailnet: Option<TailnetSnapshot>,
    /// Last scan error; empty when the scan succeeded.
    pub tailnet_error: String,
    pub initial_scan_complete: bool,
    pub tailnet_scanning: bool,
    pub tailnet_scanned_at: Option<SystemTime>,
    pub tailnet_scan_started: Option<Instant>,

    /// Latest snapshot per monitored target (seeded from the cache).
    pub snapshots: BTreeMap<String, ServerSnapshot>,
    /// Snapshot before the latest one, for rates.
    pub previous: BTreeMap<String, ServerSnapshot>,
    pub history: HashMap<String, History>,
    /// Fetches that failed outright (task error); snapshot errors live in the snapshot.
    pub fetch_errors: HashMap<String, String>,
    /// When this session last fetched each host.
    pub fetched_at: HashMap<String, Instant>,
    /// Wall-clock time of the last fetch per host (display).
    pub fetched_wall: HashMap<String, SystemTime>,
    pub in_flight: Option<String>,
    pub queue: FetchQueue,
    pub sweep: Sweep,
    /// Last all-hosts sweep (or sweep completion).
    pub last_all_hosts: Option<Instant>,

    pub view: View,
    pub dedupe: NotificationDedupe,
}

impl AppState {
    /// Load config and the snapshot cache from their default paths, first
    /// moving a config written by 1.0.x from `~/Library/Application Support` to
    /// `~/.config`. If that move fails the old file stays in use (and is
    /// saved in place) for this session, and the error is shown.
    pub fn load() -> Self {
        use thm_core::config::{default_config_path, legacy_config_path, migrate_legacy_config};
        let mut config_path = default_config_path();
        let mut migration_error = None;
        if let (Some(new), Some(old)) = (config_path.clone(), legacy_config_path())
            && let Err(error) = migrate_legacy_config(&old, &new)
        {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
            let shown = new.strip_prefix(&home).map_or_else(|_| new.display().to_string(), |p| format!("~/{}", p.display()));
            migration_error = Some(format!("Could not move config.json to {shown}: {error}"));
            config_path = Some(old);
        }
        let cache_path = thm_core::config::default_cache_path();
        let config = config_path.as_deref().map(AppConfig::load).unwrap_or_default();
        let snapshots = cache_path.as_deref().map(thm_core::config::load_cache).unwrap_or_default();
        let mut state = Self::new(config, config_path, cache_path, snapshots);
        if migration_error.is_some() {
            state.config_error = migration_error;
        }
        state
    }

    /// State from explicit parts; history is seeded from cached snapshots.
    pub fn new(
        config: AppConfig,
        config_path: Option<PathBuf>,
        cache_path: Option<PathBuf>,
        snapshots: BTreeMap<String, ServerSnapshot>,
    ) -> Self {
        let history = snapshots.iter().map(|(host, snap)| (host.clone(), History::seeded(snap))).collect();
        Self {
            config,
            config_path,
            cache_path,
            config_error: None,
            tailnet: None,
            tailnet_error: String::new(),
            initial_scan_complete: false,
            tailnet_scanning: false,
            tailnet_scanned_at: None,
            tailnet_scan_started: None,
            snapshots,
            previous: BTreeMap::new(),
            history,
            fetch_errors: HashMap::new(),
            fetched_at: HashMap::new(),
            fetched_wall: HashMap::new(),
            in_flight: None,
            queue: FetchQueue::default(),
            sweep: Sweep::default(),
            last_all_hosts: None,
            view: View::Host,
            dedupe: NotificationDedupe::default(),
        }
    }

    // ---- config shortcuts ----

    /// Monitored targets in the user's custom order.
    pub fn monitored(&self) -> &[String] {
        &self.config.monitored_hosts
    }

    pub fn is_monitored(&self, target: &str) -> bool {
        self.monitored().iter().any(|h| h == target)
    }

    /// Selected host for the Host view, if it is still monitored.
    pub fn selected(&self) -> Option<&str> {
        let active = self.config.active_host.as_str();
        (!active.is_empty() && self.is_monitored(active)).then_some(active)
    }

    pub fn privacy(&self) -> bool {
        self.config.privacy_mode
    }

    // ---- tailnet ----

    /// Store a `tailscale status --json` result and drop queued hosts that
    /// are no longer fetchable. When a failed or empty scan is followed by a
    /// clean one and the startup sweep began with no targets (Tailscale was
    /// down at launch), the sweep is reset so the next tick runs it again
    /// instead of waiting for the all-hosts cadence. A sweep whose targets
    /// were all pruned later already ran and is left alone.
    pub fn apply_tailnet(&mut self, snapshot: TailnetSnapshot) {
        let was_unusable = !self.tailnet_error.is_empty() || self.devices().is_empty();
        self.tailnet_error = snapshot.error.clone();
        self.tailnet = Some(snapshot);
        self.tailnet_scanning = false;
        self.initial_scan_complete = true;
        self.tailnet_scanned_at = Some(SystemTime::now());
        let clean = self.tailnet_error.is_empty() && !self.devices().is_empty();
        if was_unusable && clean && self.sweep.started && self.sweep.began_empty {
            self.sweep = Sweep::default();
        }
        let fetchable = self.fetchable_hosts();
        self.queue.retain(|h| fetchable.contains(h));
    }

    /// Forget hosts that are no longer monitored: drop them (and anything no
    /// longer fetchable) from the queue, and from the startup sweep, which
    /// may complete at `now` as a result.
    pub fn prune_unmonitored(&mut self, now: Instant) {
        let fetchable = self.fetchable_hosts();
        self.queue.retain(|h| fetchable.contains(h));
        let was_done = self.sweep.done;
        let gone: Vec<String> = self.sweep.targets.iter().filter(|t| !self.is_monitored(t)).cloned().collect();
        for target in &gone {
            self.sweep.remove(target);
        }
        if !was_done && self.sweep.done {
            self.last_all_hosts = Some(now);
        }
    }

    pub fn devices(&self) -> &[TailnetDevice] {
        self.tailnet.as_ref().map(|t| t.devices.as_slice()).unwrap_or(&[])
    }

    /// Tailnet device for a monitored target.
    pub fn device_for(&self, target: &str) -> Option<&TailnetDevice> {
        let devices = self.devices();
        devices
            .iter()
            .find(|d| d.ssh_host == target)
            .or_else(|| devices.iter().find(|d| device_matches(d, target)))
    }

    /// This machine's device.
    pub fn self_device(&self) -> Option<&TailnetDevice> {
        self.devices().iter().find(|d| d.is_self)
    }

    /// MagicDNS suffix (e.g. `tail1234.ts.net`) from this machine's DNS name.
    pub fn tailnet_name(&self) -> Option<String> {
        let dns = self.self_device()?.dns_name.trim_end_matches('.');
        dns.split_once('.').map(|(_, suffix)| suffix.to_owned()).filter(|s| !s.is_empty())
    }

    /// Monitored targets with no matching device after a clean scan.
    pub fn is_stale(&self, target: &str) -> bool {
        self.initial_scan_complete && self.tailnet_error.is_empty() && self.device_for(target).is_none()
    }

    // ---- capabilities ----

    /// Online on the tailnet (SSH reachable in principle).
    pub fn can_ssh(&self, target: &str) -> bool {
        self.device_for(target).is_some_and(|d| d.online)
    }

    /// Online Linux host (btop, SSH vitals).
    pub fn can_btop(&self, target: &str) -> bool {
        self.device_for(target).is_some_and(|d| d.online && d.supports_metrics)
    }

    /// Eligible for an SSH snapshot fetch: still monitored, online Linux.
    pub fn can_fetch(&self, target: &str) -> bool {
        self.is_monitored(target) && self.can_btop(target)
    }

    /// Monitored hosts eligible for a fetch, in custom order.
    pub fn fetchable_hosts(&self) -> Vec<String> {
        self.monitored().iter().filter(|h| self.can_fetch(h)).cloned().collect()
    }

    // ---- judgements ----

    pub fn tailnet_scan(&self) -> TailnetScan<'_> {
        TailnetScan { initial_scan_complete: self.initial_scan_complete, error: &self.tailnet_error }
    }

    pub fn host_context(&self, target: &'_ str) -> HostContext<'_> {
        let target = self.monitored().iter().find(|h| *h == target).map(String::as_str).unwrap_or("");
        HostContext {
            host: target,
            device: self.device_for(target),
            tailnet: self.tailnet_scan(),
            snapshot: self.snapshots.get(target),
            fetch_failed: self.fetch_errors.contains_key(target),
            mutes: &self.config.mutes,
            now: SystemTime::now(),
        }
    }

    /// Host roll-up (`summaryFor`).
    pub fn summary(&self, target: &str) -> Level {
        if !self.is_monitored(target) {
            return Level::Unknown;
        }
        health::summarize_host_with(&self.host_context(target), self.previous.get(target))
    }

    /// Roll-up as shown on indicators: pass until the startup sweep completes.
    pub fn indicator(&self, target: &str) -> Level {
        health::indicator_level(self.sweep.done, self.summary(target))
    }

    /// Unmuted problems for the alert list, privacy-aware labels.
    pub fn issues(&self, target: &str) -> Vec<Issue> {
        if !self.is_monitored(target) {
            return Vec::new();
        }
        health::active_issues_with(&self.host_context(target), self.previous.get(target), self.privacy())
    }

    /// Fleet-wide worst state over monitored hosts.
    pub fn fleet_level(&self) -> Level {
        let levels: Vec<Level> = self.monitored().iter().map(|h| self.indicator(h)).collect();
        health::fleet_worst(levels, !self.tailnet_error.is_empty(), &self.config.mutes)
    }

    /// Count of monitored hosts at each indicator level.
    pub fn level_counts(&self) -> HashMap<Level, usize> {
        let mut counts = HashMap::new();
        for host in self.monitored() {
            *counts.entry(self.indicator(host)).or_insert(0) += 1;
        }
        counts
    }

    /// Monitored hosts online on the tailnet.
    pub fn online_count(&self) -> usize {
        self.monitored().iter().filter(|h| self.can_ssh(h)).count()
    }

    /// Fleet summary values for one host, when it has a snapshot.
    pub fn host_summary(&self, target: &str) -> Option<HostSummary> {
        let snap = self.snapshots.get(target)?;
        Some(rates::host_summary(target, self.previous.get(target), snap, &self.config.mutes))
    }

    /// Store a fetched snapshot of `host` finished at `now`: clear the
    /// in-flight slot, advance the sweep, and (for a monitored host) record
    /// fetch times, history and the previous snapshot for rates. Returns the
    /// transition notification it raises, before dedupe.
    pub fn store_snapshot(&mut self, host: String, snapshot: ServerSnapshot, now: Instant) -> Option<HostNotification> {
        self.in_flight = None;
        let was_done = self.sweep.done;
        self.sweep.mark_finished(&host);
        if !was_done && self.sweep.done {
            self.last_all_hosts = Some(now);
        }
        if !self.is_monitored(&host) {
            return None;
        }
        self.fetched_at.insert(host.clone(), now);
        self.fetched_wall.insert(host.clone(), SystemTime::now());
        self.fetch_errors.remove(&host);

        let note = self.notification_for(&host, &snapshot);
        self.history.entry(host.clone()).or_default().record(self.snapshots.get(&host), &snapshot);
        if let Some(previous) = self.snapshots.insert(host.clone(), snapshot) {
            self.previous.insert(host, previous);
        }
        note
    }

    /// The notification a new snapshot would raise (before dedupe).
    pub fn notification_for(&self, target: &str, next: &ServerSnapshot) -> Option<HostNotification> {
        health::notification_for_with(
            target,
            &self.display_host(target),
            health::Transition { before_previous: self.previous.get(target), previous: self.snapshots.get(target), next },
            self.sweep.done,
            &self.config.mutes,
            self.privacy(),
        )
    }

    // ---- privacy-aware display ----

    /// Display name for a monitored target or device `ssh_host`: the
    /// device's short name, the target itself when unknown, or a stable
    /// alias (`host-01`) in privacy mode.
    pub fn display_host(&self, target: &str) -> String {
        if self.privacy() {
            return privacy::mask_host(true, self.monitored(), self.devices(), target);
        }
        match self.device_for(target) {
            Some(d) if !d.name.is_empty() => d.name.clone(),
            _ => target.to_owned(),
        }
    }

    #[allow(dead_code, reason = "view API, called by T6–T9 views")]
    /// Display name for a tailnet device (Nodes view).
    pub fn display_device(&self, device: &TailnetDevice) -> String {
        if self.privacy() {
            let key = self.monitored().iter().find(|m| device_matches(device, m)).unwrap_or(&device.ssh_host);
            return privacy::mask_host(true, self.monitored(), self.devices(), key);
        }
        if device.name.is_empty() { device.ssh_host.clone() } else { device.name.clone() }
    }

    #[allow(dead_code, reason = "view API, called by T6–T9 views")]
    pub fn display_ip(&self, ip: &str) -> String {
        privacy::mask_ip(self.privacy(), ip)
    }

    /// MagicDNS name of `target`'s device, masked to its alias.
    pub fn display_dns(&self, target: &str) -> String {
        let dns = self.device_for(target).map(|d| d.dns_name.trim_end_matches('.')).unwrap_or("");
        privacy::mask_dns(self.privacy(), &self.display_host(target), dns)
    }

    pub fn display_tailnet_name(&self) -> String {
        match self.tailnet_name() {
            Some(_) if self.privacy() => privacy::MASKED_TAILNET.to_owned(),
            Some(name) => name,
            None => "Tailnet".to_owned(),
        }
    }

    // ---- status text ----

    /// One-line scheduler status for the toolbar.
    pub fn status_text(&self) -> String {
        if let Some(progress) = self.sweep.progress_text() {
            return progress;
        }
        let mut parts = Vec::new();
        if let Some(host) = &self.in_flight {
            parts.push(format!("Fetching {}…", self.display_host(host)));
        }
        if !self.queue.is_empty() {
            parts.push(format!("{} queued", self.queue.len()));
        }
        if self.tailnet_scanning {
            parts.push("Scanning tailnet…".to_owned());
        }
        if parts.is_empty() {
            if !self.initial_scan_complete {
                return "Reading tailnet…".to_owned();
            }
            if let Some(error) = &self.config_error {
                return error.clone();
            }
            return match self.tailnet_scanned_at {
                Some(at) => format!("Updated {}", crate::format::ago(at, SystemTime::now())),
                None => String::new(),
            };
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use thm_core::model::{DiskMetrics, HostMetrics};

    fn host_metrics() -> HostMetrics {
        HostMetrics {
            hostname: "alpha".into(),
            cpu_count: 4,
            load1: 0.1,
            load5: 0.1,
            load15: 0.1,
            uptime_seconds: 3 * 86_400,
            mem_total_bytes: 100,
            mem_used_bytes: 10,
            mem_available_bytes: 90,
            swap_total_bytes: 0,
            swap_used_bytes: 0,
            disks: vec![DiskMetrics {
                mount: "/".into(),
                total_bytes: 100,
                used_bytes: 10,
                avail_bytes: 90,
                source: None,
                fstype: None,
                shared_mounts: None,
            }],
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

    fn healthy() -> ServerSnapshot {
        ServerSnapshot {
            schema_version: 1,
            generated_at: "2027-01-15T08:00:00.000Z".into(),
            ssh_host: "alpha".into(),
            host: Some(host_metrics()),
            containers: Vec::new(),
            error: String::new(),
            rtt_ms: Some(20),
            partial: None,
        }
    }

    fn partial() -> ServerSnapshot {
        ServerSnapshot {
            partial: Some("ssh alpha timed out; workloads may be incomplete".into()),
            rtt_ms: None,
            ..healthy()
        }
    }

    fn device(name: &str, online: bool) -> TailnetDevice {
        TailnetDevice {
            id: format!("id-{name}"),
            name: name.into(),
            host_name: name.into(),
            dns_name: format!("{name}.example.ts.net."),
            os: "linux".into(),
            kind: "Linux host".into(),
            online,
            ips: Vec::new(),
            tags: Vec::new(),
            last_seen: String::new(),
            active: true,
            is_self: false,
            ssh_host: name.into(),
            supports_metrics: true,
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

    fn tailnet(devices: Vec<TailnetDevice>, error: &str) -> TailnetSnapshot {
        TailnetSnapshot {
            schema_version: 1,
            generated_at: "2027-01-15T08:00:00.000Z".into(),
            backend_state: if error.is_empty() { "Running".into() } else { String::new() },
            devices,
            error: error.into(),
            version: None,
        }
    }

    fn monitoring(hosts: &[&str]) -> AppState {
        let config = AppConfig {
            monitored_hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
            active_host: hosts.first().map(|h| (*h).to_owned()).unwrap_or_default(),
            ..AppConfig::default()
        };
        AppState::new(config, None, None, BTreeMap::new())
    }

    #[test]
    fn ok_partial_partial_ok_notifies_only_on_the_second_partial_and_the_recovery() {
        let mut s = monitoring(&["alpha"]);
        s.sweep.begin(Vec::new());
        assert!(s.sweep.done);
        let now = Instant::now();
        let states: Vec<Option<Level>> = [healthy(), partial(), partial(), healthy()]
            .into_iter()
            .map(|snapshot| s.store_snapshot("alpha".into(), snapshot, now).map(|note| note.state))
            .collect();
        assert_eq!(states, [None, None, Some(Level::Warn), Some(Level::Pass)]);
    }

    #[test]
    fn a_host_that_is_no_longer_monitored_cannot_be_fetched() {
        let mut s = monitoring(&["alpha", "beta"]);
        s.apply_tailnet(tailnet(vec![device("alpha", true), device("beta", true)], ""));
        assert!(s.can_fetch("beta"));
        s.config.monitored_hosts.retain(|h| h != "beta");
        assert!(!s.can_fetch("beta"), "an unmonitored host would still get an SSH round trip");
        assert!(s.can_fetch("alpha"));
        assert_eq!(s.fetchable_hosts(), ["alpha"]);
    }

    #[test]
    fn removing_a_host_mid_sweep_drops_it_from_the_queue_and_the_sweep() {
        let mut s = monitoring(&["alpha", "beta"]);
        s.apply_tailnet(tailnet(vec![device("alpha", true), device("beta", true)], ""));
        s.sweep.begin(s.fetchable_hosts());
        s.queue.push_back("beta", None);
        s.config.monitored_hosts.retain(|h| h != "beta");
        let now = Instant::now();
        s.prune_unmonitored(now);
        assert!(!s.queue.contains("beta"));
        assert_eq!(s.sweep.targets, ["alpha"]);
        assert_eq!(s.last_all_hosts, None);
        s.store_snapshot("alpha".into(), healthy(), now);
        assert!(s.sweep.done);
        assert_eq!(s.last_all_hosts, Some(now));
        // Removing the last unfinished target completes the sweep at once.
        let mut s = monitoring(&["alpha", "beta"]);
        s.apply_tailnet(tailnet(vec![device("alpha", true), device("beta", true)], ""));
        s.sweep.begin(s.fetchable_hosts());
        s.store_snapshot("alpha".into(), healthy(), now);
        s.config.monitored_hosts.retain(|h| h != "beta");
        s.prune_unmonitored(now);
        assert!(s.sweep.done);
        assert_eq!(s.last_all_hosts, Some(now));
    }

    #[test]
    fn a_clean_scan_after_a_failed_first_scan_restarts_an_empty_sweep() {
        let mut s = monitoring(&["alpha"]);
        s.apply_tailnet(tailnet(Vec::new(), "Tailscale is not running"));
        s.sweep.begin(s.fetchable_hosts());
        assert!(s.sweep.done, "no eligible targets while the tailnet is down");
        s.apply_tailnet(tailnet(Vec::new(), "Tailscale is not running"));
        assert!(s.sweep.started, "a second failed scan restarted the sweep");
        s.apply_tailnet(tailnet(vec![device("alpha", true)], ""));
        assert!(!s.sweep.started, "the empty sweep was not restarted: hosts would wait for the all-hosts cadence");
        s.sweep.begin(s.fetchable_hosts());
        assert_eq!(s.sweep.targets, ["alpha"]);
        assert!(!s.sweep.done);
    }

    #[test]
    fn a_clean_rescan_keeps_a_sweep_that_had_targets() {
        let mut s = monitoring(&["alpha"]);
        s.apply_tailnet(tailnet(vec![device("alpha", true)], ""));
        s.sweep.begin(s.fetchable_hosts());
        s.store_snapshot("alpha".into(), healthy(), Instant::now());
        assert!(s.sweep.done);
        s.apply_tailnet(tailnet(Vec::new(), "Tailscale is not running"));
        s.apply_tailnet(tailnet(vec![device("alpha", true)], ""));
        assert!(s.sweep.started && s.sweep.done, "a completed sweep with targets is not repeated");
        // An empty sweep after a clean scan (host offline) is also left alone.
        let mut s = monitoring(&["alpha"]);
        s.apply_tailnet(tailnet(vec![device("alpha", false)], ""));
        s.sweep.begin(s.fetchable_hosts());
        s.apply_tailnet(tailnet(vec![device("alpha", true)], ""));
        assert!(s.sweep.started && s.sweep.done);
    }

    #[test]
    fn a_sweep_whose_targets_were_all_pruned_is_not_restarted_by_a_recovered_tailnet() {
        let mut s = monitoring(&["alpha", "beta"]);
        s.apply_tailnet(tailnet(vec![device("alpha", true), device("beta", true)], ""));
        s.sweep.begin(s.fetchable_hosts());
        s.config.monitored_hosts.clear();
        s.prune_unmonitored(Instant::now());
        assert!(s.sweep.targets.is_empty() && s.sweep.done);
        s.apply_tailnet(tailnet(Vec::new(), "Tailscale is not running"));
        s.apply_tailnet(tailnet(vec![device("alpha", true), device("beta", true)], ""));
        assert!(s.sweep.started && s.sweep.done, "a sweep that had targets was run a second time");
    }

    #[test]
    fn views_cycle_both_ways() {
        assert_eq!(View::Host.next(), View::Fleet);
        assert_eq!(View::About.next(), View::Host);
        assert_eq!(View::Host.prev(), View::About);
        assert_eq!(View::Nodes.prev(), View::Fleet);
    }

    #[test]
    fn the_late_result_of_a_removed_in_flight_host_clears_the_slot_and_stores_nothing() {
        let mut s = monitoring(&["alpha", "beta"]);
        s.apply_tailnet(tailnet(vec![device("alpha", true), device("beta", true)], ""));
        s.sweep.begin(s.fetchable_hosts());
        s.in_flight = Some("beta".into());
        s.config.monitored_hosts.retain(|h| h != "beta");
        let now = Instant::now();
        s.prune_unmonitored(now);
        let note = s.store_snapshot("beta".into(), healthy(), now);
        assert!(note.is_none());
        assert_eq!(s.in_flight, None, "a removed host's result left the fetch slot busy");
        assert!(!s.snapshots.contains_key("beta"), "a removed host's late result was stored");
        assert!(!s.fetched_at.contains_key("beta"));
        assert_eq!(s.sweep.targets, ["alpha"]);
        assert!(!s.sweep.done, "a removed host's late result completed the sweep");
        assert_eq!(s.last_all_hosts, None);
    }
}
