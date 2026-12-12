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

/// mtime of config.json right after we wrote `config` to it, but only while
/// the file still holds `config` (as a reload would read it). The stat comes
/// first, so an external edit that landed between our rename and the stat
/// reads back as different content and is not taken for our write: its mtime
/// stays unknown and the next check reloads it.
fn written_mtime(path: &Path, config: &AppConfig) -> Option<SystemTime> {
    let modified = mtime(path)?;
    let ours = AppConfig::from_value(config.clone().into());
    (AppConfig::load(path) == ours).then_some(modified)
}

/// Config persistence bookkeeping (pure): at most one write in flight; an
/// edit made while writing is written afterwards with the latest config;
/// the mtime of the last write that landed is ours, so the external-edit
/// check never reloads (and undoes) our own save.
#[derive(Debug, Default)]
pub struct SaveState {
    /// Bumped on every config change.
    requested: u64,
    /// Version being written, if a write is in flight.
    writing: Option<u64>,
    /// mtime of config.json as we last wrote or reloaded it.
    known_mtime: Option<SystemTime>,
}

impl SaveState {
    /// Bookkeeping for a config file whose current mtime is `known_mtime`.
    pub fn new(known_mtime: Option<SystemTime>) -> Self {
        Self { known_mtime, ..Self::default() }
    }

    /// Record a config change; returns the version to write now, or `None`
    /// when a write is in flight (it is followed by another one).
    pub fn request(&mut self) -> Option<u64> {
        self.requested += 1;
        if self.writing.is_some() {
            return None;
        }
        self.writing = Some(self.requested);
        self.writing
    }

    /// The write of `version` ended; `written` is the file's mtime after a
    /// successful write (`None` when it failed or could not be read).
    /// Returns the next version to write when the config changed meanwhile.
    pub fn finished(&mut self, version: u64, written: Option<SystemTime>) -> Option<u64> {
        if written.is_some() {
            self.known_mtime = written;
        }
        if self.requested > version {
            self.writing = Some(self.requested);
        } else {
            self.writing = None;
        }
        self.writing
    }

    /// Where to write the version in flight: `path`, passed through. Without
    /// one (no `HOME`) the write is given up and the in-flight marker is
    /// cleared, so an abandoned write never blocks later saves or reloads.
    pub fn target<P>(&mut self, path: Option<P>) -> Option<P> {
        if path.is_none() {
            self.writing = None;
        }
        path
    }

    pub fn busy(&self) -> bool {
        self.writing.is_some()
    }

    /// Whether config.json at mtime `modified` is an external edit to reload
    /// (never while our own write is in flight); remembers it when so.
    pub fn reload_due(&mut self, modified: Option<SystemTime>) -> bool {
        if self.busy() || modified.is_none() || modified == self.known_mtime {
            return false;
        }
        self.known_mtime = modified;
        true
    }
}

impl AppView {
    /// Start the 1 s scheduler loop; keep the returned task alive.
    pub(crate) fn start_scheduler(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.config_save = SaveState::new(self.state.config_path.as_deref().and_then(mtime));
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
        self.state.apply_tailnet(snapshot);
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
        // A fetch refused or killed by quitting is not an outage: never store
        // it or notify about it.
        if thm_core::runner::is_quitting() {
            return;
        }
        let monitored = self.state.is_monitored(&host);
        let note = self.state.store_snapshot(host.clone(), snapshot, Instant::now());
        if !monitored {
            return;
        }
        if let Some(note) = note
            && self.state.dedupe.should_send(&host, note.state, &note.body)
        {
            system::notify(&note.title, &note.body);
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

    /// Persist the config (atomic write on the background executor). Writes
    /// are serialized: while one is in flight, further edits are written by
    /// the same task once it lands, always with the latest config. Every
    /// exit clears the in-flight marker ([`SaveState::target`] when there is
    /// no path, [`SaveState::finished`] after a write); the task only stops
    /// without doing so once the view itself has been released.
    pub(crate) fn save_config(&mut self, cx: &mut Context<Self>) {
        if self.state.config_path.is_none() {
            return;
        }
        let Some(first) = self.config_save.request() else { return };
        self.config_task = Some(cx.spawn(async move |this, cx| {
            let mut version = first;
            loop {
                let Ok(Some((path, config))) = this.update(cx, |view, _| {
                    let path = view.config_save.target(view.state.config_path.clone());
                    path.map(|p| (p, view.state.config.clone()))
                }) else {
                    return;
                };
                let result =
                    cx.background_spawn(async move { config.save(&path).map(|()| written_mtime(&path, &config)) }).await;
                let next = this.update(cx, |view, cx| {
                    let written = match result {
                        Ok(modified) => {
                            view.state.config_error = None;
                            modified
                        }
                        Err(error) => {
                            view.state.config_error = Some(format!("Could not save config: {error}"));
                            None
                        }
                    };
                    cx.notify();
                    view.config_save.finished(version, written)
                });
                match next {
                    Ok(Some(again)) => version = again,
                    _ => return,
                }
            }
        }));
    }

    /// Re-read config.json after an external edit (e.g. the `e` shortcut).
    fn check_config_file(&mut self) {
        let Some(path) = self.state.config_path.clone() else { return };
        if !self.config_save.reload_due(mtime(&path)) {
            return;
        }
        let config = AppConfig::load(&path);
        if config != self.state.config {
            self.state.config = config;
            self.state.prune_unmonitored(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_due, mtime, written_mtime, SaveState};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use thm_core::config::AppConfig;

    fn at(secs: u64) -> Option<SystemTime> {
        Some(UNIX_EPOCH + Duration::from_secs(secs))
    }

    /// A private scratch directory, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let dir = std::env::temp_dir().join(format!("thm-app-{tag}-{}-{nanos}", std::process::id()));
            std::fs::create_dir(&dir).expect("scratch dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_failed_write_with_pending_edits_writes_again_and_keeps_the_old_mtime() {
        let mut saves = SaveState::new(at(1));
        assert_eq!(saves.request(), Some(1));
        assert_eq!(saves.request(), None);
        assert_eq!(saves.finished(1, None), Some(2), "pending edit is written after a failed write");
        assert!(!saves.reload_due(at(5)), "no reload while the retry is in flight");
        assert_eq!(saves.finished(2, at(3)), None);
        assert!(!saves.reload_due(at(3)));
        assert!(saves.reload_due(at(5)));
    }

    #[test]
    fn a_write_that_cannot_start_clears_the_in_flight_marker() {
        let mut saves = SaveState::new(at(1));
        assert_eq!(saves.request(), Some(1));
        assert_eq!(saves.request(), None, "an edit made while the write is in flight");
        assert_eq!(saves.target(None::<PathBuf>), None, "no config path to write to");
        assert!(!saves.busy(), "the abandoned write stayed in flight and blocked every later save");
        assert!(saves.reload_due(at(2)), "the abandoned write blocked external-edit reloads");
        assert_eq!(saves.request(), Some(3), "the next edit starts a write again");
        assert_eq!(saves.target(Some("config.json")), Some("config.json"));
        assert!(saves.busy(), "a write that has a path stays in flight until it finishes");
    }

    #[test]
    fn an_external_edit_landing_before_our_stat_is_not_taken_for_our_write() {
        let scratch = Scratch::new("save");
        let path = scratch.path().join("config.json");
        let ours = AppConfig { monitored_hosts: vec!["alpha".into()], ..AppConfig::default() };
        ours.save(&path).expect("save");
        assert!(mtime(&path).is_some());
        assert_eq!(written_mtime(&path, &ours), mtime(&path), "our own write is ours");

        let external = AppConfig { monitored_hosts: vec!["alpha".into(), "beta".into()], ..ours.clone() };
        external.save(&path).expect("external edit");
        assert_eq!(written_mtime(&path, &ours), None, "an external edit was recorded as our write and never reloaded");

        // A config the reload would normalize (no active host) is still ours.
        let unnormalized = AppConfig { active_host: String::new(), ..ours.clone() };
        unnormalized.save(&path).expect("save");
        assert_eq!(AppConfig::load(&path).active_host, "alpha", "the reload normalizes the active host");
        assert_eq!(written_mtime(&path, &unnormalized), mtime(&path));
    }

    #[test]
    fn edits_during_a_write_are_written_once_more_with_the_latest_config() {
        let mut saves = SaveState::new(at(1));
        assert_eq!(saves.request(), Some(1), "the first edit starts a write");
        assert!(saves.busy());
        assert_eq!(saves.request(), None, "a second edit waits for the write in flight");
        assert_eq!(saves.request(), None);
        assert!(!saves.reload_due(at(2)), "no reload while our write is in flight");
        assert_eq!(saves.finished(1, at(2)), Some(3), "the latest config is written next");
        assert!(saves.busy());
        assert_eq!(saves.finished(3, at(3)), None);
        assert!(!saves.busy());
        assert!(!saves.reload_due(at(3)), "our own final write is not reloaded");
        assert!(saves.reload_due(at(4)), "an external edit is reloaded");
        assert!(!saves.reload_due(at(4)), "once");
        assert!(!saves.reload_due(None), "a missing file is not a change");
    }

    #[test]
    fn a_failed_write_keeps_the_mtime_of_the_last_write_that_landed() {
        let mut saves = SaveState::new(None);
        assert!(saves.reload_due(at(1)), "a file that appears is an external edit");
        assert_eq!(saves.request(), Some(1));
        assert_eq!(saves.finished(1, at(2)), None);
        assert_eq!(saves.request(), Some(2));
        assert_eq!(saves.finished(2, None), None, "a failed write is not retried on its own");
        assert!(!saves.busy());
        assert!(!saves.reload_due(at(2)));
        assert_eq!(saves.request(), Some(3), "the next edit writes again");
    }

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
