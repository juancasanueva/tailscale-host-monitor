//! Refresh scheduler (S3i): tailnet scans, the startup sweep, per-host and
//! all-hosts cadences, one SSH fetch at a time through the deduplicated
//! queue, transition notifications, debounced snapshot cache writes and
//! config persistence/reload. Blocking work runs on the background executor.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::*;
use thm_core::config::{AppConfig, CACHE_WRITE_DEBOUNCE};
use thm_core::{ServerSnapshot, TailnetSnapshot};

use crate::app_view::AppView;
use crate::system;

/// Scheduler resolution.
pub const TICK: Duration = Duration::from_secs(1);
/// Spacing between startup-sweep fetches.
pub const SWEEP_PACING: Duration = Duration::from_secs(2);

/// Whether something last done at `last` is due again `every` later.
pub fn is_due(last: Option<Instant>, now: Instant, every: Duration) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= every)
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl AppView {
    /// Start the 1 s scheduler loop; keep the returned task alive.
    pub(crate) fn start_scheduler(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.config_mtime = self.state.config_path.as_deref().and_then(mtime);
        cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |view, cx| view.tick(cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(TICK).await;
            }
        })
    }

    /// One scheduler step: decide what is due, then start the next fetch.
    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let tailnet_every = Duration::from_secs(self.state.config.tailnet_scan_secs);
        if !self.state.tailnet_scanning && is_due(self.state.tailnet_scan_started, now, tailnet_every) {
            self.scan_tailnet(cx);
        }

        let s = &mut self.state;
        if s.initial_scan_complete {
            if !s.sweep.started {
                let targets = s.fetchable_hosts();
                s.sweep.begin(targets);
                if s.sweep.done {
                    s.last_all_hosts = Some(now);
                }
            }
            if !s.sweep.done {
                let idle = s.in_flight.is_none() && s.queue.is_empty();
                if let Some(host) = s.sweep.next_due(now, SWEEP_PACING).filter(|_| idle).map(str::to_owned) {
                    s.queue.push_back(&host, None);
                    s.sweep.mark_dispatched(now);
                }
            } else {
                let host_every = Duration::from_secs(s.config.host_scan_secs);
                if let Some(selected) = s.selected().map(str::to_owned)
                    && s.can_fetch(&selected)
                    && is_due(s.fetched_at.get(&selected).copied(), now, host_every)
                {
                    let in_flight = s.in_flight.clone();
                    s.queue.push_back(&selected, in_flight.as_deref());
                }
                let all_every = Duration::from_secs(s.config.all_hosts_scan_secs);
                if is_due(s.last_all_hosts, now, all_every) {
                    s.last_all_hosts = Some(now);
                    let in_flight = s.in_flight.clone();
                    for host in s.fetchable_hosts() {
                        s.queue.push_back(&host, in_flight.as_deref());
                    }
                }
            }
        }

        self.pump(cx);
        self.check_config_file();
        cx.notify();
    }

    /// Run `tailscale status --json` now unless a scan is running.
    pub(crate) fn scan_tailnet(&mut self, cx: &mut Context<Self>) {
        if self.state.tailnet_scanning {
            return;
        }
        self.state.tailnet_scanning = true;
        self.state.tailnet_scan_started = Some(Instant::now());
        self.tailnet_task = Some(cx.spawn(async move |this, cx| {
            let snapshot = cx.background_spawn(async move { thm_core::collect_tailnet_snapshot() }).await;
            let _ = this.update(cx, |view, cx| {
                view.apply_tailnet(snapshot);
                view.pump(cx);
                cx.notify();
            });
        }));
    }

    fn apply_tailnet(&mut self, snapshot: TailnetSnapshot) {
        let s = &mut self.state;
        s.tailnet_error = snapshot.error.clone();
        s.tailnet = Some(snapshot);
        s.tailnet_scanning = false;
        s.initial_scan_complete = true;
        s.tailnet_scanned_at = Some(SystemTime::now());
        let fetchable = s.fetchable_hosts();
        s.queue.retain(|h| fetchable.contains(h));
    }

    /// Start the next queued fetch when none is in flight.
    pub(crate) fn pump(&mut self, cx: &mut Context<Self>) {
        if self.state.in_flight.is_some() {
            return;
        }
        while let Some(host) = self.state.queue.pop() {
            if !self.state.can_fetch(&host) {
                self.state.sweep.mark_finished(&host);
                continue;
            }
            self.state.in_flight = Some(host.clone());
            self.fetch_task = Some(cx.spawn(async move |this, cx| {
                let target = host.clone();
                let snapshot = cx.background_spawn(async move { thm_core::collect_snapshot(&target) }).await;
                let _ = this.update(cx, |view, cx| {
                    view.apply_snapshot(host, snapshot, cx);
                    view.pump(cx);
                    cx.notify();
                });
            }));
            break;
        }
    }

    /// Store a fetched snapshot: notify on transitions, extend history,
    /// keep the previous snapshot for rates, advance the sweep, persist.
    fn apply_snapshot(&mut self, host: String, snapshot: ServerSnapshot, cx: &mut Context<Self>) {
        let now = Instant::now();
        let s = &mut self.state;
        s.in_flight = None;
        let was_done = s.sweep.done;
        s.sweep.mark_finished(&host);
        if !was_done && s.sweep.done {
            s.last_all_hosts = Some(now);
        }
        if !s.is_monitored(&host) {
            return;
        }
        s.fetched_at.insert(host.clone(), now);
        s.fetched_wall.insert(host.clone(), SystemTime::now());
        s.fetch_errors.remove(&host);

        if let Some(note) = s.notification_for(&host, &snapshot)
            && s.dedupe.should_send(&host, note.state, &note.body)
        {
            system::notify(&note.title, &note.body);
        }
        s.history.entry(host.clone()).or_default().record(s.snapshots.get(&host), &snapshot);
        if let Some(previous) = s.snapshots.insert(host.clone(), snapshot) {
            s.previous.insert(host, previous);
        }
        self.schedule_cache_save(cx);
    }

    /// Write the snapshot cache 500 ms after the last change (0600, atomic).
    pub(crate) fn schedule_cache_save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.state.cache_path.clone() else { return };
        self.cache_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CACHE_WRITE_DEBOUNCE).await;
            let Ok(snapshots) = this.update(cx, |view, _| view.state.snapshots.clone()) else { return };
            let result = cx.background_spawn(async move { thm_core::config::save_cache(&path, &snapshots) }).await;
            if let Err(error) = result {
                let _ = this.update(cx, |view, cx| {
                    view.state.config_error = Some(format!("Could not write the snapshot cache: {error}"));
                    cx.notify();
                });
            }
        }));
    }

    /// Persist the config (atomic write on the background executor).
    pub(crate) fn save_config(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.state.config_path.clone() else { return };
        let config = self.state.config.clone();
        self.config_saving = true;
        self.config_task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { config.save(&path).map(|()| mtime(&path)) }).await;
            let _ = this.update(cx, |view, cx| {
                view.config_saving = false;
                match result {
                    Ok(modified) => {
                        view.config_mtime = modified;
                        view.state.config_error = None;
                    }
                    Err(error) => view.state.config_error = Some(format!("Could not save config: {error}")),
                }
                cx.notify();
            });
        }));
    }

    /// Re-read config.json after an external edit (e.g. the `e` shortcut).
    fn check_config_file(&mut self) {
        if self.config_saving {
            return;
        }
        let Some(path) = self.state.config_path.clone() else { return };
        let modified = mtime(&path);
        if modified.is_none() || modified == self.config_mtime {
            return;
        }
        self.config_mtime = modified;
        let config = AppConfig::load(&path);
        if config != self.state.config {
            self.state.config = config;
            let fetchable = self.state.fetchable_hosts();
            self.state.queue.retain(|h| fetchable.contains(h));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_due;
    use std::time::{Duration, Instant};

    #[test]
    fn due_when_never_run_or_interval_elapsed() {
        let t0 = Instant::now();
        let every = Duration::from_secs(30);
        assert!(is_due(None, t0, every));
        assert!(!is_due(Some(t0), t0 + Duration::from_secs(29), every));
        assert!(is_due(Some(t0), t0 + every, every));
        // A clock that appears to run backwards is not due.
        assert!(!is_due(Some(t0 + every), t0, every));
    }
}
