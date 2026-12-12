//! Fetch queue and startup sweep bookkeeping (pure, no gpui).

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// Deduplicated FIFO of hosts waiting for their one SSH fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchQueue {
    items: VecDeque<String>,
}

impl FetchQueue {
    /// Append `host` unless it is already queued or is `in_flight`.
    /// Returns whether it was added.
    pub fn push_back(&mut self, host: &str, in_flight: Option<&str>) -> bool {
        if in_flight == Some(host) || self.contains(host) {
            return false;
        }
        self.items.push_back(host.to_owned());
        true
    }

    /// Put `host` first (manual refresh), moving it if already queued;
    /// no-op when it is `in_flight`. Returns whether the queue changed.
    pub fn push_front(&mut self, host: &str, in_flight: Option<&str>) -> bool {
        if in_flight == Some(host) {
            return false;
        }
        if self.items.front().is_some_and(|h| h == host) {
            return false;
        }
        self.items.retain(|h| h != host);
        self.items.push_front(host.to_owned());
        true
    }

    pub fn pop(&mut self) -> Option<String> {
        self.items.pop_front()
    }

    pub fn contains(&self, host: &str) -> bool {
        self.items.iter().any(|h| h == host)
    }

    /// Drop queued hosts that no longer pass `keep`.
    pub fn retain(&mut self, keep: impl FnMut(&String) -> bool) {
        self.items.retain(keep);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Startup sweep: after config and the first tailnet scan, every online
/// Linux monitored host is fetched once, paced 2 s apart.
#[derive(Debug, Clone, Default)]
pub struct Sweep {
    /// Set once the sweep began (targets fixed).
    pub started: bool,
    /// Every target has been fetched (or there were none).
    pub done: bool,
    /// The sweep began with no targets at all (not emptied later by
    /// [`Sweep::remove`]).
    pub began_empty: bool,
    pub targets: Vec<String>,
    /// Targets handed to the queue so far.
    pub dispatched: usize,
    pub finished: HashSet<String>,
    /// When the last target was dispatched (pacing).
    pub last_dispatch: Option<Instant>,
}

impl Sweep {
    /// Fix the targets (first occurrence of each, so a duplicate never costs
    /// a second fetch); an empty sweep is immediately done.
    pub fn begin(&mut self, mut targets: Vec<String>) {
        let mut seen = HashSet::new();
        targets.retain(|t| seen.insert(t.clone()));
        self.started = true;
        self.done = targets.is_empty();
        self.began_empty = targets.is_empty();
        self.targets = targets;
        self.dispatched = 0;
        self.finished.clear();
        self.last_dispatch = None;
    }

    /// The next target if pacing allows dispatching it at `now`.
    pub fn next_due(&self, now: Instant, pacing: Duration) -> Option<&str> {
        if !self.started || self.done {
            return None;
        }
        let paced = self.last_dispatch.is_none_or(|last| now.duration_since(last) >= pacing);
        self.targets.get(self.dispatched).filter(|_| paced).map(String::as_str)
    }

    pub fn mark_dispatched(&mut self, now: Instant) {
        self.dispatched += 1;
        self.last_dispatch = Some(now);
    }

    /// Record a finished fetch; completes the sweep after the last target.
    pub fn mark_finished(&mut self, host: &str) {
        if self.started && !self.done && self.targets.iter().any(|t| t == host) {
            self.finished.insert(host.to_owned());
            if self.targets.iter().all(|t| self.finished.contains(t)) {
                self.done = true;
            }
        }
    }

    /// Drop a target that is no longer monitored: it is never dispatched,
    /// and the sweep completes once every remaining target has finished.
    pub fn remove(&mut self, host: &str) {
        if !self.started || self.done {
            return;
        }
        let Some(index) = self.targets.iter().position(|t| t == host) else { return };
        self.targets.remove(index);
        if index < self.dispatched {
            self.dispatched -= 1;
        }
        self.finished.remove(host);
        self.done = self.targets.iter().all(|t| self.finished.contains(t));
    }

    /// `Startup scan n/N` while running.
    pub fn progress_text(&self) -> Option<String> {
        (self.started && !self.done)
            .then(|| format!("Startup scan {}/{}", self.dispatched.max(1), self.targets.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_dedupes_and_skips_the_in_flight_host() {
        let mut q = FetchQueue::default();
        assert!(q.push_back("a", None));
        assert!(!q.push_back("a", None), "already queued");
        assert!(!q.push_back("b", Some("b")), "in flight");
        assert!(q.push_back("c", Some("b")));
        assert_eq!(q.len(), 2);
        assert_eq!(q.pop().as_deref(), Some("a"));
        assert_eq!(q.pop().as_deref(), Some("c"));
        assert!(q.is_empty());
    }

    #[test]
    fn push_front_moves_a_queued_host_first_without_duplicating() {
        let mut q = FetchQueue::default();
        q.push_back("a", None);
        q.push_back("b", None);
        assert!(q.push_front("b", None));
        assert!(!q.push_front("b", None), "already first");
        assert!(!q.push_front("x", Some("x")), "in flight");
        assert_eq!(q.len(), 2);
        assert_eq!(q.pop().as_deref(), Some("b"));
        assert_eq!(q.pop().as_deref(), Some("a"));
    }

    #[test]
    fn sweep_paces_targets_and_reports_progress() {
        let mut sweep = Sweep::default();
        let t0 = Instant::now();
        let pacing = Duration::from_secs(2);
        assert_eq!(sweep.next_due(t0, pacing), None, "not started");
        sweep.begin(vec!["a".into(), "b".into()]);
        assert_eq!(sweep.next_due(t0, pacing), Some("a"));
        sweep.mark_dispatched(t0);
        assert_eq!(sweep.progress_text().as_deref(), Some("Startup scan 1/2"));
        assert_eq!(sweep.next_due(t0 + Duration::from_secs(1), pacing), None, "paced");
        assert_eq!(sweep.next_due(t0 + pacing, pacing), Some("b"));
        sweep.mark_dispatched(t0 + pacing);
        assert_eq!(sweep.progress_text().as_deref(), Some("Startup scan 2/2"));
        sweep.mark_finished("a");
        assert!(!sweep.done);
        sweep.mark_finished("zzz");
        sweep.mark_finished("b");
        assert!(sweep.done);
        assert_eq!(sweep.progress_text(), None);
    }

    #[test]
    fn sweep_with_duplicate_targets_still_completes() {
        let mut sweep = Sweep::default();
        let pacing = Duration::from_secs(2);
        let mut now = Instant::now();
        sweep.begin(vec!["a".into(), "a".into(), "b".into()]);
        let mut dispatched = Vec::new();
        while let Some(host) = sweep.next_due(now, pacing).map(str::to_owned) {
            sweep.mark_dispatched(now);
            sweep.mark_finished(&host);
            dispatched.push(host);
            now += pacing;
        }
        assert!(sweep.done);
        assert_eq!(dispatched, ["a", "b"], "a duplicate target cost a second SSH round trip");
    }

    #[test]
    fn sweep_waits_for_pacing_even_after_fast_finish() {
        let mut sweep = Sweep::default();
        let t0 = Instant::now();
        let pacing = Duration::from_secs(2);
        sweep.begin(vec!["a".into(), "b".into()]);
        assert_eq!(sweep.next_due(t0, pacing), Some("a"));
        sweep.mark_dispatched(t0);
        sweep.mark_finished("a");
        assert!(!sweep.done);
        assert_eq!(sweep.next_due(t0 + Duration::from_millis(500), pacing), None);
        assert_eq!(sweep.next_due(t0 + pacing, pacing), Some("b"));
    }

    #[test]
    fn a_removed_target_is_skipped_and_can_complete_the_sweep() {
        let mut sweep = Sweep::default();
        let t0 = Instant::now();
        let pacing = Duration::from_secs(2);
        sweep.begin(vec!["a".into(), "b".into(), "c".into()]);
        sweep.mark_dispatched(t0);
        sweep.remove("b");
        assert_eq!(sweep.next_due(t0 + pacing, pacing), Some("c"));
        assert_eq!(sweep.progress_text().as_deref(), Some("Startup scan 1/2"));
        sweep.mark_finished("a");
        assert!(!sweep.done);
        sweep.remove("c");
        assert!(sweep.done, "only finished targets are left");
        assert_eq!(sweep.next_due(t0 + pacing, pacing), None);

        // Removing an already dispatched target keeps the next one due.
        let mut sweep = Sweep::default();
        sweep.begin(vec!["a".into(), "b".into()]);
        sweep.mark_dispatched(t0);
        sweep.remove("a");
        assert_eq!(sweep.next_due(t0 + pacing, pacing), Some("b"));
        assert!(!sweep.done);
        sweep.remove("zzz");
        assert_eq!(sweep.targets, ["b"]);
    }

    #[test]
    fn a_late_finish_of_a_removed_in_flight_target_is_ignored() {
        let mut sweep = Sweep::default();
        let t0 = Instant::now();
        let pacing = Duration::from_secs(2);
        sweep.begin(vec!["a".into(), "b".into()]);
        sweep.mark_dispatched(t0);
        sweep.remove("a");
        sweep.mark_finished("a");
        assert!(!sweep.done);
        assert_eq!(sweep.next_due(t0 + pacing, pacing), Some("b"));
        sweep.mark_dispatched(t0 + pacing);
        sweep.mark_finished("b");
        assert!(sweep.done);
    }

    #[test]
    fn empty_sweep_is_done_at_once() {
        let mut sweep = Sweep::default();
        sweep.begin(Vec::new());
        assert!(sweep.done);
        assert!(sweep.began_empty);
        assert_eq!(sweep.progress_text(), None);
    }
}
