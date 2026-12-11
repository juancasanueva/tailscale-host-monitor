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
    /// Load config and the snapshot cache from their default paths.
    pub fn load() -> Self {
        let config_path = thm_core::config::default_config_path();
        let cache_path = thm_core::config::default_cache_path();
        let config = config_path.as_deref().map(AppConfig::load).unwrap_or_default();
        let snapshots = cache_path.as_deref().map(thm_core::config::load_cache).unwrap_or_default();
        Self::new(config, config_path, cache_path, snapshots)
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

    /// Eligible for an SSH snapshot fetch.
    pub fn can_fetch(&self, target: &str) -> bool {
        self.can_btop(target)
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

    #[test]
    fn views_cycle_both_ways() {
        assert_eq!(View::Host.next(), View::Fleet);
        assert_eq!(View::About.next(), View::Host);
        assert_eq!(View::Host.prev(), View::About);
        assert_eq!(View::Nodes.prev(), View::Fleet);
    }
}
