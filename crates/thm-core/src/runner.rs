//! Bounded child-process runner: a wall-clock timeout plus byte budgets on
//! stdout and stderr. Overflow and timeout kill the child; output is never
//! silently truncated.
//!
//! The child runs in its own process group, and timeout, overflow, or a
//! descendant still holding the output open after the child exited kill the
//! whole group. The group kill is re-sent (a member forked while the first
//! one was delivered can miss it): unconditionally while the direct child is
//! still unreaped (its pid keeps the group id reserved), and afterwards only
//! while `ps` proves a member keeps the id reserved. When no `ps` can answer
//! after the reap, nothing is signalled and [`unverified_group_skips`] counts
//! it. A killed child that is not reaped within the grace is handed to one
//! shared, lazily started reaper thread so it never stays a zombie
//! ([`stuck_children`] counts them). Output arrives over socketpairs with a
//! read timeout, so each reader thread re-checks an abort flag at least every
//! [`READ_TICK`]: [`run_bounded_with`] never returns before both reader
//! threads ended, even when a process outside the group (a daemonized
//! ControlPersist master, or a concurrent spawn that inherited the
//! descriptor) keeps a write end open.
//!
//! If the reaper thread cannot be started, the stuck child is parked in a
//! backlog instead ([`backlogged_children`] counts them): every later run
//! retries the backlog and the next reaper that starts takes it over, so
//! the caller never blocks on a stuck child. A child the reaper cannot poll
//! (`try_wait` fails) is waited for on the reaper thread
//! ([`reap_wait_fallbacks`]).
//!
//! Every child stays registered by its process group from spawn until it is
//! reaped (or handed to the reaper), so [`kill_all_in_flight`] can kill every
//! running group when the app quits; registration and reaping share one
//! lock, so a group is never signalled after its leader was reaped. Once
//! that kill ran the registry stays closed: a later run is refused before it
//! spawns, and a child spawned while the kill ran is killed as soon as it
//! registers, so nothing started around quit outlives it.
//!
//! Every entry point blocks for up to the timeout plus graces: call it from
//! a background thread, never the UI thread.

use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(15);
/// Upper bound on how long a reader blocks before re-checking its abort flag.
pub const READ_TICK: Duration = Duration::from_millis(50);
/// After the direct child exited: how long its output may keep draining
/// before the rest of its process group is killed.
const EXIT_GRACE: Duration = Duration::from_millis(300);
/// After a group kill: how long the streams may take to reach EOF before the
/// readers are aborted (a holder outside the group).
const KILL_GRACE: Duration = Duration::from_millis(500);
/// `kill(1)` locations; std has no `killpg` and thm-core takes no libc dep.
const KILL_PROGRAMS: [&str; 2] = ["/bin/kill", "/usr/bin/kill"];
/// `ps(1)` locations, used to prove a process group still has members.
const PS_PROGRAMS: [&str; 2] = ["/bin/ps", "/usr/bin/ps"];
/// Stack of the shared reaper thread; it only loops over `try_wait`.
const REAPER_STACK: usize = 64 * 1024;
/// How often the reaper re-polls the stuck children it holds.
const REAPER_TICK: Duration = Duration::from_millis(250);

static STUCK_CHILDREN: AtomicUsize = AtomicUsize::new(0);
static UNVERIFIED_GROUP_SKIPS: AtomicUsize = AtomicUsize::new(0);
static REAPER_SPAWNS: AtomicUsize = AtomicUsize::new(0);
static BACKLOGGED_CHILDREN: AtomicUsize = AtomicUsize::new(0);
static REAP_WAIT_FALLBACKS: AtomicUsize = AtomicUsize::new(0);
/// Sender to the shared reaper thread; `None` until first needed, or after
/// the thread could not be started (the next hand-off retries).
static REAPER: Mutex<Option<mpsc::Sender<Child>>> = Mutex::new(None);
/// Stuck children parked while no reaper thread could be started.
static REAPER_BACKLOG: Mutex<Vec<Child>> = Mutex::new(Vec::new());
/// Process groups of the children [`run_bounded_with`] is running.
static IN_FLIGHT: Groups = Groups::new();

/// SIGKILL the process group of every child a bounded run is still running
/// (e.g. an `ssh` fetch when the app quits). Returns how many groups were
/// signalled. The runs themselves then return as killed children. From then
/// on the process is quitting: every later run fails with
/// [`io::ErrorKind::Other`] ("the app is quitting", deliberately not a
/// retryable kind) without starting a child, and a child that
/// was being spawned meanwhile is killed as soon as it registers.
pub fn kill_all_in_flight() -> usize {
    IN_FLIGHT.kill_all()
}

/// True once [`kill_all_in_flight`] ran: the process is quitting, so results
/// that arrive now (refused or killed runs) must not be reported as outages.
pub fn is_quitting() -> bool {
    IN_FLIGHT.closed()
}

/// Registry of the process groups of unreaped children (each group id is the
/// leader's pid, reserved until that leader is reaped). Closed for good by
/// [`Groups::kill_all`].
struct Groups(Mutex<Registry>);

struct Registry {
    pgids: Vec<u32>,
    /// `kill_all` ran: no new group may be registered.
    closed: bool,
}

impl Groups {
    const fn new() -> Self {
        Self(Mutex::new(Registry { pgids: Vec::new(), closed: false }))
    }

    /// Register `pgid`; `false` (and not registered) once closed.
    fn insert(&self, pgid: u32) -> bool {
        let mut registry = lock(&self.0);
        if registry.closed {
            return false;
        }
        registry.pgids.push(pgid);
        true
    }

    fn closed(&self) -> bool {
        lock(&self.0).closed
    }

    fn forget(&self, pgid: u32) {
        lock(&self.0).pgids.retain(|g| *g != pgid);
    }

    /// `try_wait` under the registry lock; a reaped child leaves the
    /// registry before anyone could signal its (now reusable) group id.
    fn try_reap(&self, child: &mut Child) -> io::Result<Option<ExitStatus>> {
        let mut registry = lock(&self.0);
        let result = child.try_wait();
        if matches!(result, Ok(Some(_))) {
            let pgid = child.id();
            registry.pgids.retain(|g| *g != pgid);
        }
        result
    }

    /// Close the registry and kill every registered group; the lock is held
    /// so none is reaped or registered meanwhile.
    fn kill_all(&self) -> usize {
        let mut registry = lock(&self.0);
        registry.closed = true;
        for pgid in registry.pgids.iter() {
            signal_group(*pgid);
        }
        registry.pgids.len()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        lock(&self.0).pgids.len()
    }
}

/// Why a run was refused or cut short: [`kill_all_in_flight`] already ran.
fn quitting() -> io::Error {
    io::Error::other("the app is quitting")
}

/// Children that were still unreaped after their kill grace (stuck in an
/// uninterruptible wait) and were handed to the shared reaper, since start.
pub fn stuck_children() -> usize {
    STUCK_CHILDREN.load(Ordering::SeqCst)
}

/// Group re-kills skipped because the direct child was already reaped and
/// no `ps` could tell whether the group still had members (so its id might
/// have been reused), since start. Each one may have left a descendant
/// alive.
pub fn unverified_group_skips() -> usize {
    UNVERIFIED_GROUP_SKIPS.load(Ordering::SeqCst)
}

/// Stuck children parked in the backlog because no reaper thread could be
/// started, since start. Each is retried on every later run and moves to
/// the reaper once one starts.
pub fn backlogged_children() -> usize {
    BACKLOGGED_CHILDREN.load(Ordering::SeqCst)
}

/// Children whose non-blocking reap failed in the reaper thread and were
/// waited for (blocking, on that thread) instead, since start.
pub fn reap_wait_fallbacks() -> usize {
    REAP_WAIT_FALLBACKS.load(Ordering::SeqCst)
}

/// Text collected under a byte budget.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoundedText {
    pub text: String,
    pub overflow: bool,
    /// A read failure other than `Interrupted`; `text` holds what was read
    /// before it and must not be treated as complete.
    pub read_error: Option<String>,
}

/// Wall-clock and byte budgets for [`run_bounded_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunLimits {
    pub timeout: Duration,
    pub max_stdout: usize,
    pub max_stderr: usize,
}

/// Collect a blocking stream under a byte budget. Overflow calls
/// `on_overflow` (which kills the producer) and is reported with empty text
/// rather than truncated; a read error is reported in `read_error`.
pub fn read_bounded<R: Read>(reader: R, max_bytes: usize, on_overflow: impl FnOnce()) -> BoundedText {
    read_until_aborted(reader, max_bytes, &AtomicBool::new(false), on_overflow)
}

/// [`read_bounded`] that also stops (keeping what it read) once `abort` is
/// set. A read timeout (`WouldBlock` / `TimedOut`) only re-checks `abort`.
fn read_until_aborted<R: Read>(
    mut reader: R,
    max_bytes: usize,
    abort: &AtomicBool,
    on_overflow: impl FnOnce(),
) -> BoundedText {
    let mut collected = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut read_error = None;
    while !abort.load(Ordering::SeqCst) {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if collected.len() + n > max_bytes {
                    on_overflow();
                    return BoundedText { text: String::new(), overflow: true, read_error: None };
                }
                collected.extend_from_slice(&chunk[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
            Err(error) => {
                read_error = Some(error.to_string());
                break;
            }
        }
    }
    BoundedText { text: String::from_utf8_lossy(&collected).into_owned(), overflow: false, read_error }
}

/// Result of [`run_bounded`].
#[derive(Debug)]
pub struct BoundedRun {
    pub stdout: BoundedText,
    pub stderr: BoundedText,
    /// The direct child outlived the deadline and was killed. Output it wrote
    /// before that is kept in `stdout` / `stderr`.
    pub timed_out: bool,
    pub status: Option<ExitStatus>,
}

impl BoundedRun {
    pub fn success(&self) -> bool {
        self.status.is_some_and(|s| s.success())
    }

    /// Exit code for messages such as `ssh exited 255`.
    pub fn exit_label(&self) -> String {
        match self.status.and_then(|s| s.code()) {
            Some(code) => code.to_string(),
            None => "by signal".to_owned(),
        }
    }
}

/// Spawn `program args...` with stdin closed and collect bounded output.
/// Returns the spawn error unchanged so callers can map it with
/// [`spawn_failure`].
pub fn run_bounded(
    program: &Path,
    args: &[&str],
    timeout: Duration,
    max_stdout: usize,
    max_stderr: usize,
) -> io::Result<BoundedRun> {
    run_bounded_with(program, args, &RunLimits { timeout, max_stdout, max_stderr })
}

/// [`run_bounded`] with the budgets in one struct.
///
/// Worst-case wall time is `timeout + KILL_GRACE + READ_TICK` (killed child)
/// or child runtime `+ EXIT_GRACE + KILL_GRACE + READ_TICK` (exited child
/// whose output is held open). Once the direct child exited on its own the
/// run is never a timeout: everything it wrote has been read.
pub fn run_bounded_with(program: &Path, args: &[&str], limits: &RunLimits) -> io::Result<BoundedRun> {
    run_bounded_env(program, args, &[], limits)
}

/// [`run_bounded_with`] with extra environment variables for the child
/// (added to the inherited environment).
pub fn run_bounded_env(
    program: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    limits: &RunLimits,
) -> io::Result<BoundedRun> {
    run_bounded_in(program, args, env, limits, group_membership, &IN_FLIGHT)
}

/// [`run_bounded_with`] with the group membership check and the in-flight
/// registry injected (tests).
fn run_bounded_in(
    program: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    limits: &RunLimits,
    probe: MembershipProbe,
    groups: &Groups,
) -> io::Result<BoundedRun> {
    if groups.closed() {
        return Err(quitting());
    }
    retry_backlog(&REAPER_BACKLOG);
    let (stdout_ours, stdout_child) = output_channel()?;
    let (stderr_ours, stderr_child) = output_channel()?;
    let child = {
        let mut command = Command::new(program);
        command
            .args(args)
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::from(OwnedFd::from(stdout_child)))
            .stderr(Stdio::from(OwnedFd::from(stderr_child)))
            .process_group(0);
        command.spawn()?
        // `command` drops here and closes our copies of the child's ends, so
        // EOF arrives once the child and its descendants close theirs.
    };
    let mut child = register(child, groups)?;

    let overflow = Arc::new(AtomicBool::new(false));
    let abort = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<(bool, BoundedText)>();
    let mut readers: Vec<JoinHandle<()>> = Vec::with_capacity(2);
    for (is_stdout, stream, max_bytes) in [(true, stdout_ours, limits.max_stdout), (false, stderr_ours, limits.max_stderr)] {
        let spawned = spawn_reader(stream, is_stdout, max_bytes, Arc::clone(&overflow), Arc::clone(&abort), tx.clone());
        match spawned {
            Ok(handle) => readers.push(handle),
            Err(error) => {
                let status = kill_and_reap(&mut child, groups);
                abort.store(true, Ordering::SeqCst);
                join_all(readers);
                finish_reaping(child, status, groups);
                return Err(error);
            }
        }
    }
    drop(tx);

    let mut outputs = Outputs::default();
    let deadline = Instant::now() + limits.timeout;
    let mut timed_out = false;
    let (status, exited) = loop {
        if overflow.load(Ordering::SeqCst) {
            break (kill_and_reap(&mut child, groups), false);
        }
        match groups.try_reap(&mut child) {
            Ok(Some(status)) => break (Some(status), true),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                break (kill_and_reap(&mut child, groups), false);
            }
            Ok(None) => outputs.wait(&rx, POLL_INTERVAL),
            Err(_) => break (kill_and_reap(&mut child, groups), false),
        }
    };

    let reaped = status.is_some();
    if exited {
        if !outputs.wait_all(&rx, EXIT_GRACE) {
            // A descendant (ProxyCommand, background job) still holds a
            // stream. The child is already reaped, so its group id is only
            // ours to signal while a member keeps it reserved.
            kill_group_again(&mut child, reaped, probe);
        }
    } else {
        // A member forked during the two kills before the reap can miss
        // them; once reaped, re-killing needs proof of membership.
        kill_group_again(&mut child, reaped, probe);
    }
    if !outputs.wait_all(&rx, KILL_GRACE) {
        // One last kill for a member forked during the previous one, then
        // stop reading: what is left holds a stream from outside the group.
        // Every reader sees the flag within one READ_TICK.
        kill_group_again(&mut child, reaped, probe);
        abort.store(true, Ordering::SeqCst);
        outputs.wait_until_disconnected(&rx);
    }
    join_all(readers);
    let status = finish_reaping(child, status, groups);

    Ok(BoundedRun {
        stdout: outputs.stdout.unwrap_or_default(),
        stderr: outputs.stderr.unwrap_or_default(),
        timed_out,
        status,
    })
}

/// Register a freshly spawned child's process group in `groups`. When
/// `kill_all` ran since the pre-spawn check, the group is killed and reaped
/// right away instead, so it cannot outlive the quit.
fn register(mut child: Child, groups: &Groups) -> io::Result<Child> {
    if groups.insert(child.id()) {
        return Ok(child);
    }
    let status = kill_and_reap(&mut child, groups);
    finish_reaping(child, status, groups);
    Err(quitting())
}

/// Our read end (with a read timeout) and the child's write end.
fn output_channel() -> io::Result<(UnixStream, UnixStream)> {
    let (ours, child) = UnixStream::pair()?;
    ours.set_read_timeout(Some(READ_TICK))?;
    Ok((ours, child))
}

#[derive(Default)]
struct Outputs {
    stdout: Option<BoundedText>,
    stderr: Option<BoundedText>,
}

impl Outputs {
    fn done(&self) -> bool {
        self.stdout.is_some() && self.stderr.is_some()
    }

    fn store(&mut self, (is_stdout, text): (bool, BoundedText)) {
        if is_stdout {
            self.stdout = Some(text);
        } else {
            self.stderr = Some(text);
        }
    }

    /// Sleep up to `wait`, storing any reader result that arrives.
    fn wait(&mut self, rx: &mpsc::Receiver<(bool, BoundedText)>, wait: Duration) {
        if self.done() {
            thread::sleep(wait);
            return;
        }
        match rx.recv_timeout(wait) {
            Ok(result) => self.store(result),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // Every reader is gone (one panicked): nothing more will arrive.
            Err(mpsc::RecvTimeoutError::Disconnected) => thread::sleep(wait),
        }
    }

    /// Wait up to `grace` for both readers; `true` when none is still reading.
    fn wait_all(&mut self, rx: &mpsc::Receiver<(bool, BoundedText)>, grace: Duration) -> bool {
        let until = Instant::now() + grace;
        while !self.done() {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(result) => self.store(result),
                Err(mpsc::RecvTimeoutError::Timeout) => return false,
                Err(mpsc::RecvTimeoutError::Disconnected) => return true,
            }
        }
        true
    }

    /// Block until every reader has finished (only after `abort` is set,
    /// which bounds this by one READ_TICK).
    fn wait_until_disconnected(&mut self, rx: &mpsc::Receiver<(bool, BoundedText)>) {
        while let Ok(result) = rx.recv() {
            self.store(result);
        }
    }
}

fn spawn_reader(
    stream: UnixStream,
    is_stdout: bool,
    max_bytes: usize,
    overflow: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
    tx: mpsc::Sender<(bool, BoundedText)>,
) -> io::Result<JoinHandle<()>> {
    let name = if is_stdout { "thm-runner-stdout" } else { "thm-runner-stderr" };
    thread::Builder::new().name(name.to_owned()).spawn(move || {
        // Overflow returns early and drops `stream`, closing our read end.
        let text = read_until_aborted(stream, max_bytes, &abort, || overflow.store(true, Ordering::SeqCst));
        let _ = tx.send((is_stdout, text));
    })
}

fn join_all(readers: Vec<JoinHandle<()>>) {
    for reader in readers {
        let _ = reader.join();
    }
}

/// SIGKILL the child's whole process group (its id is the child's pid, see
/// `process_group(0)`); falls back to killing the direct child alone.
fn kill_process_group(child: &mut Child) {
    if !signal_group(child.id()) {
        let _ = child.kill();
    }
}

/// SIGKILL process group `pgid` with the first [`KILL_PROGRAMS`] entry that
/// starts; `true` when it reported success.
fn signal_group(pgid: u32) -> bool {
    let group = format!("-{pgid}");
    for kill in KILL_PROGRAMS {
        let status = Command::new(kill)
            .args(["-s", "KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match status {
            Ok(status) => return status.success(),
            Err(_) => continue,
        }
    }
    false
}

/// Kill the group, re-send the kill once (a member forked while the first
/// was delivered can miss it), then reap. Both kills go out before the reap,
/// while the direct child's pid still reserves the group id, so they can
/// only reach our group and need no `ps` proof.
fn kill_and_reap(child: &mut Child, groups: &Groups) -> Option<ExitStatus> {
    kill_process_group(child);
    thread::sleep(POLL_INTERVAL);
    kill_process_group(child);
    reap(child, KILL_GRACE, groups)
}

/// Whether a process group still has members, per `ps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Membership {
    /// At least one process (zombies included) is in the group.
    Members,
    /// A `ps` listed every process and none is in the group.
    Empty,
    /// No `ps` could be run successfully.
    Unknown,
}

/// The membership check, injectable so tests can drive every outcome.
type MembershipProbe = fn(u32) -> Membership;

/// What [`kill_group_again`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupKill {
    Send,
    /// The reaped child's group is proven empty: its id may be reused.
    Skip,
    /// The child is reaped and membership is unknown: not signalled, counted.
    SkipUnverified,
}

/// Before the direct child is reaped its pid keeps the group id reserved,
/// so the kill is always safe and `probe` is not consulted. Afterwards the
/// id may be reused once the group is empty, so the kill is only sent while
/// `probe` shows a member (which keeps the id reserved).
fn group_kill_decision(reaped: bool, probe: impl FnOnce() -> Membership) -> GroupKill {
    if !reaped {
        return GroupKill::Send;
    }
    match probe() {
        Membership::Members => GroupKill::Send,
        Membership::Empty => GroupKill::Skip,
        Membership::Unknown => GroupKill::SkipUnverified,
    }
}

/// Re-send the group kill per [`group_kill_decision`]. Without proof nothing
/// is signalled (the caller only aborts its readers) and an unverifiable
/// group is counted in [`unverified_group_skips`].
fn kill_group_again(child: &mut Child, reaped: bool, probe: MembershipProbe) {
    let pgid = child.id();
    match group_kill_decision(reaped, || probe(pgid)) {
        GroupKill::Send => kill_process_group(child),
        GroupKill::Skip => {}
        GroupKill::SkipUnverified => {
            UNVERIFIED_GROUP_SKIPS.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// Membership of group `pgid` per the first [`PS_PROGRAMS`] entry that runs
/// and exits zero.
fn group_membership(pgid: u32) -> Membership {
    group_membership_with(pgid, &PS_PROGRAMS)
}

/// [`group_membership`] over explicit `ps` candidates: one that cannot be
/// started or exits non-zero falls through to the next; when none answers
/// the result is [`Membership::Unknown`].
fn group_membership_with(pgid: u32, programs: &[&str]) -> Membership {
    let wanted = pgid.to_string();
    for ps in programs {
        let output = Command::new(ps).args(["-A", "-o", "pgid="]).stdin(Stdio::null()).stderr(Stdio::null()).output();
        if let Ok(output) = output
            && output.status.success()
        {
            let found = String::from_utf8_lossy(&output.stdout).lines().any(|line| line.trim() == wanted);
            return if found { Membership::Members } else { Membership::Empty };
        }
    }
    Membership::Unknown
}

/// Final status of the child. One still unreaped after the kill grace (stuck
/// in an uninterruptible wait) goes to the shared reaper thread, leaving the
/// in-flight registry first (the reaper reaps without its lock).
fn finish_reaping(mut child: Child, status: Option<ExitStatus>, groups: &Groups) -> Option<ExitStatus> {
    if status.is_some() {
        return status;
    }
    if let Ok(Some(status)) = groups.try_reap(&mut child) {
        return Some(status);
    }
    groups.forget(child.id());
    hand_to_reaper(child);
    None
}

/// Count a stuck child and pass it to the shared reaper thread, starting it
/// on first use. If no reaper thread can be started (or the running one has
/// gone and a new one cannot start), the child is parked in the backlog
/// instead: the caller never blocks on it. Parked children are retried on
/// every later run and handed to the next reaper that starts.
fn hand_to_reaper(child: Child) {
    STUCK_CHILDREN.fetch_add(1, Ordering::SeqCst);
    let mut slot = lock(&REAPER);
    hand_off(child, &mut slot, spawn_reaper, &REAPER_BACKLOG);
}

/// [`hand_to_reaper`] with the reaper slot, its starter, and the backlog
/// injected (tests).
fn hand_off(
    child: Child,
    slot: &mut Option<mpsc::Sender<Child>>,
    spawn: impl Fn() -> io::Result<mpsc::Sender<Child>>,
    backlog: &Mutex<Vec<Child>>,
) {
    let mut child = child;
    // The running reaper, then (if it had gone) one fresh start.
    for _ in 0..2 {
        let reaper = match slot.take() {
            Some(reaper) => reaper,
            None => match spawn() {
                Ok(reaper) => {
                    adopt_backlog(&reaper, backlog);
                    reaper
                }
                Err(_) => break,
            },
        };
        match reaper.send(child) {
            Ok(()) => {
                *slot = Some(reaper);
                return;
            }
            Err(mpsc::SendError(back)) => child = back,
        }
    }
    BACKLOGGED_CHILDREN.fetch_add(1, Ordering::SeqCst);
    lock(backlog).push(child);
}

/// Move every parked child to a reaper that just started.
fn adopt_backlog(reaper: &mpsc::Sender<Child>, backlog: &Mutex<Vec<Child>>) {
    let parked = std::mem::take(&mut *lock(backlog));
    for child in parked {
        if let Err(mpsc::SendError(child)) = reaper.send(child) {
            lock(backlog).push(child);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn spawn_reaper() -> io::Result<mpsc::Sender<Child>> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("thm-runner-reaper".to_owned())
        .stack_size(REAPER_STACK)
        .spawn(move || reap_forever(rx))?;
    REAPER_SPAWNS.fetch_add(1, Ordering::SeqCst);
    Ok(tx)
}

/// The reaper loop: hold every stuck child and poll them all, so one child
/// that never exits cannot delay reaping the others. Sleeps in `recv` while
/// it holds none.
fn reap_forever(rx: mpsc::Receiver<Child>) {
    let mut stuck: Vec<Child> = Vec::new();
    loop {
        let next = if stuck.is_empty() {
            match rx.recv() {
                Ok(child) => Some(child),
                Err(mpsc::RecvError) => return,
            }
        } else {
            match rx.recv_timeout(REAPER_TICK) {
                Ok(child) => Some(child),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    thread::sleep(REAPER_TICK);
                    None
                }
            }
        };
        stuck.extend(next);
        reap_pass(&mut stuck);
    }
}

/// What the reaper needs from a child (a trait so tests can fake failures).
trait Reapable {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;
    fn wait(&mut self) -> io::Result<ExitStatus>;
}

impl Reapable for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        Child::wait(self)
    }
}

/// One reaper poll: keep the children that are still running. One whose
/// `try_wait` fails is waited for here (blocking: this thread exists for
/// exactly that) and counted in [`reap_wait_fallbacks`], never dropped
/// unreaped.
fn reap_pass<C: Reapable>(stuck: &mut Vec<C>) {
    stuck.retain_mut(|child| match child.try_wait() {
        Ok(None) => true,
        Ok(Some(_)) => false,
        Err(_) => {
            REAP_WAIT_FALLBACKS.fetch_add(1, Ordering::SeqCst);
            let _ = child.wait();
            false
        }
    });
}

/// Reap the parked children that have exited; the rest (still running, or
/// whose `try_wait` fails) stay parked for the next run or reaper.
fn retry_backlog(backlog: &Mutex<Vec<Child>>) {
    lock(backlog).retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
}

/// Reap a killed child, waiting at most `grace`.
fn reap(child: &mut Child, grace: Duration, groups: &Groups) -> Option<ExitStatus> {
    let until = Instant::now() + grace;
    loop {
        match groups.try_reap(child) {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < until => thread::sleep(POLL_INTERVAL),
            _ => return None,
        }
    }
}

/// Readable error for a child process that could not be started at all. A
/// missing executable gets an actionable message; the message never includes
/// a path.
pub fn spawn_failure(command: &str, error: &io::Error, hint: &str) -> String {
    if error.kind() == io::ErrorKind::NotFound {
        return format!("{command} was not found on PATH. {hint}.");
    }
    let detail = crate::js::squash(&error.to_string(), 160);
    format!("Could not start {command}: {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::AtomicUsize;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn returns_the_full_text_under_the_byte_budget() {
        let reader = "hello ".as_bytes().chain("world".as_bytes());
        let result = read_bounded(reader, 64, || {});
        assert_eq!(result, BoundedText { text: "hello world".into(), overflow: false, read_error: None });
    }

    #[test]
    fn kills_the_producer_and_reports_overflow_past_the_budget() {
        let killed = Cell::new(false);
        let reader = "a".repeat(10).into_bytes();
        let more = "b".repeat(10).into_bytes();
        let result = read_bounded(reader.as_slice().chain(more.as_slice()), 15, || killed.set(true));
        assert!(result.overflow);
        assert_eq!(result.text, "");
        assert!(killed.get());
    }

    #[test]
    fn times_out_and_kills_a_slow_child() {
        let started = Instant::now();
        let run = run_bounded(Path::new("/bin/sleep"), &["5"], Duration::from_millis(200), 1024, 1024)
            .expect("spawn sleep");
        assert!(run.timed_out);
        assert!(!run.success());
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn reports_overflow_past_the_stdout_budget() {
        let run = run_bounded(
            Path::new("/bin/sh"),
            &["-c", "yes overflow | head -c 100000"],
            Duration::from_secs(5),
            1024,
            1024,
        )
        .expect("spawn sh");
        assert!(run.stdout.overflow);
        assert_eq!(run.stdout.text, "");
    }

    #[test]
    fn collects_stdout_stderr_and_exit_code() {
        let run = run_bounded(
            Path::new("/bin/sh"),
            &["-c", "echo out; echo err >&2; exit 3"],
            Duration::from_secs(5),
            1024,
            1024,
        )
        .expect("spawn sh");
        assert!(!run.timed_out);
        assert_eq!(run.stdout.text, "out\n");
        assert_eq!(run.stderr.text, "err\n");
        assert_eq!(run.exit_label(), "3");
    }

    #[test]
    fn a_group_counts_as_populated_only_while_a_member_exists() {
        let mut child = Command::new("/bin/sleep").arg("30").process_group(0).spawn().expect("spawn sleep");
        let pgid = child.id();
        let populated = group_membership(pgid);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(populated, Membership::Members, "a live leader was not seen in its group");
        assert_eq!(group_membership(pgid), Membership::Empty, "an empty group was reported populated");
    }

    #[test]
    fn a_failing_ps_falls_through_to_the_next_candidate_and_all_failing_is_unknown() {
        let mut child = Command::new("/bin/sleep").arg("30").process_group(0).spawn().expect("spawn sleep");
        let pgid = child.id();
        let live = group_membership_with(pgid, &["/usr/bin/false", "/nonexistent/ps", "/bin/ps"]);
        let none_work = group_membership_with(pgid, &["/nonexistent/ps", "/usr/bin/false"]);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(live, Membership::Members);
        assert_eq!(none_work, Membership::Unknown);
        assert_eq!(group_membership_with(pgid, &["/usr/bin/false", "/bin/ps"]), Membership::Empty);
    }

    #[test]
    fn the_second_group_kill_needs_no_proof_before_the_child_is_reaped() {
        let unprobed = || -> Membership { panic!("an unreaped child's group was probed") };
        assert_eq!(group_kill_decision(false, unprobed), GroupKill::Send);
        assert_eq!(group_kill_decision(true, || Membership::Members), GroupKill::Send);
        assert_eq!(group_kill_decision(true, || Membership::Empty), GroupKill::Skip);
        assert_eq!(group_kill_decision(true, || Membership::Unknown), GroupKill::SkipUnverified);
    }

    static EMPTY_PROBES: AtomicUsize = AtomicUsize::new(0);
    static UNKNOWN_PROBES: AtomicUsize = AtomicUsize::new(0);

    fn probe_empty(_: u32) -> Membership {
        EMPTY_PROBES.fetch_add(1, Ordering::SeqCst);
        Membership::Empty
    }

    fn probe_unknown(_: u32) -> Membership {
        UNKNOWN_PROBES.fetch_add(1, Ordering::SeqCst);
        Membership::Unknown
    }

    fn sh_probed(script: &str, timeout: Duration, probe: MembershipProbe) -> BoundedRun {
        let limits = RunLimits { timeout, max_stdout: 4096, max_stderr: 4096 };
        run_bounded_in(Path::new("/bin/sh"), &["-c", script], &[], &limits, probe, &IN_FLIGHT).expect("spawn sh")
    }

    fn holder(run: &BoundedRun) -> String {
        run.stdout.text.lines().next().expect("holder pid").trim().to_owned()
    }

    fn signal(sig: &str, pid: &str) -> bool {
        Command::new("/bin/kill").args([sig, pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    /// Alive now, or dead within 2 s (SIGKILL delivery is asynchronous).
    fn eventually_dead(pid: &str) -> bool {
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if !signal("-0", pid) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_reaped_child_whose_group_is_proven_empty_gets_no_further_signal() {
        // The holder keeps stdout open after the shell exits, so the runner
        // asks whether the (reaped) group still has members. The injected
        // probe says no, so nothing is signalled and the holder survives.
        let run = sh_probed("sleep 30 & echo $!; exit 0", Duration::from_secs(5), probe_empty);
        let pid = holder(&run);
        let survived = signal("-0", &pid);
        let _ = signal("-KILL", &pid);
        assert!(run.success() && !run.timed_out, "{run:?}");
        assert!(EMPTY_PROBES.load(Ordering::SeqCst) >= 1, "the reaped group was never probed");
        assert!(survived, "a group proven empty was signalled");
    }

    #[test]
    fn an_unverifiable_group_is_skipped_and_counted_once_the_child_is_reaped() {
        let before = unverified_group_skips();
        let run = sh_probed("sleep 30 & echo $!; exit 0", Duration::from_secs(5), probe_unknown);
        let pid = holder(&run);
        let survived = signal("-0", &pid);
        let _ = signal("-KILL", &pid);
        assert!(survived, "an unverified reaped group was signalled");
        assert!(unverified_group_skips() > before, "the unverified skip was not counted");
    }

    #[test]
    fn an_unknown_group_is_still_killed_while_the_child_is_unreaped() {
        // Timeout: both group kills go out before the child is reaped, so a
        // `ps` that cannot answer never spares the holder.
        let run = sh_probed("sleep 30 & echo $!; sleep 30", Duration::from_millis(300), probe_unknown);
        assert!(run.timed_out);
        assert!(eventually_dead(&holder(&run)), "the holder survived an unverifiable group");
    }

    #[test]
    fn stuck_children_share_one_small_reaper_thread_that_reaps_them() {
        let before = stuck_children();
        let pids: Vec<String> = (0..3)
            .map(|_| {
                let child = Command::new("/bin/sleep").arg("30").process_group(0).spawn().expect("spawn sleep");
                let pid = child.id().to_string();
                hand_to_reaper(child);
                pid
            })
            .collect();
        assert!(stuck_children() >= before + 3, "hand-offs were not counted");
        assert_eq!(REAPER_SPAWNS.load(Ordering::SeqCst), 1, "more than one reaper thread");
        for pid in &pids {
            let _ = signal("-KILL", pid);
        }
        // Reaped means no process at all, not even a zombie, under that pid.
        let gone = |pid: &str| {
            !Command::new("/bin/ps").args(["-p", pid]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
        };
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && !pids.iter().all(|pid| gone(pid)) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(pids.iter().all(|pid| gone(pid)), "a handed-off child stayed a zombie");
    }

    /// No process at all, not even a zombie, under `pid`.
    fn gone(pid: &str) -> bool {
        !Command::new("/bin/ps").args(["-p", pid]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    fn eventually_gone(pid: &str) -> bool {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && !gone(pid) {
            thread::sleep(Duration::from_millis(50));
        }
        gone(pid)
    }

    /// A child whose `try_wait` always fails; records whether it was waited for.
    struct FailingChild {
        waited: Arc<AtomicBool>,
    }

    impl Reapable for FailingChild {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            Err(io::Error::other("waitpid failed"))
        }

        fn wait(&mut self) -> io::Result<ExitStatus> {
            self.waited.store(true, Ordering::SeqCst);
            Err(io::Error::other("waitpid failed"))
        }
    }

    #[test]
    fn a_child_whose_try_wait_fails_is_still_waited_for_and_counted() {
        let before = reap_wait_fallbacks();
        let waited = Arc::new(AtomicBool::new(false));
        let mut stuck = vec![FailingChild { waited: Arc::clone(&waited) }];
        reap_pass(&mut stuck);
        assert!(waited.load(Ordering::SeqCst), "the failing child was dropped unwaited");
        assert!(stuck.is_empty(), "the failing child was kept for another poll");
        assert!(reap_wait_fallbacks() > before, "the blocking wait was not counted");
    }

    fn no_thread() -> io::Result<mpsc::Sender<Child>> {
        Err(io::Error::other("cannot start a thread"))
    }

    #[test]
    fn without_a_reaper_thread_a_stuck_child_is_parked_not_waited_for() {
        let before = backlogged_children();
        let backlog = Mutex::new(Vec::new());
        let mut slot = None;
        let child = Command::new("/bin/sleep").arg("2").process_group(0).spawn().expect("spawn sleep");
        let pid = child.id().to_string();
        let started = Instant::now();
        hand_off(child, &mut slot, no_thread, &backlog);
        let elapsed = started.elapsed();
        let parked = backlog.lock().unwrap().len();
        let _ = signal("-KILL", &pid);
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && !backlog.lock().unwrap().is_empty() {
            retry_backlog(&backlog);
            thread::sleep(Duration::from_millis(20));
        }
        assert!(elapsed < Duration::from_millis(500), "the caller blocked for {elapsed:?}");
        assert_eq!(parked, 1, "the child was not parked");
        assert!(backlogged_children() > before, "the parked child was not counted");
        assert!(slot.is_none());
        assert!(backlog.lock().unwrap().is_empty(), "a reaped child stayed in the backlog");
        assert!(gone(&pid), "the parked child stayed a zombie");
    }

    #[test]
    fn the_next_reaper_that_starts_takes_over_the_backlog() {
        let backlog = Mutex::new(Vec::new());
        let mut slot = None;
        let parked = Command::new("/bin/sleep").arg("30").process_group(0).spawn().expect("spawn sleep");
        let next = Command::new("/bin/sleep").arg("30").process_group(0).spawn().expect("spawn sleep");
        let pids = [parked.id(), next.id()];
        hand_off(parked, &mut slot, no_thread, &backlog);
        let (tx, rx) = mpsc::channel();
        hand_off(next, &mut slot, move || Ok(tx.clone()), &backlog);
        let mut received: Vec<Child> = rx.try_iter().collect();
        let received_pids: Vec<u32> = received.iter().map(Child::id).collect();
        let left = backlog.lock().unwrap().len();
        for child in received.iter_mut().chain(backlog.lock().unwrap().iter_mut()) {
            let _ = child.kill();
            let _ = child.wait();
        }
        assert_eq!(received_pids, pids, "the reaper did not get the backlog and the new child");
        assert_eq!(left, 0, "the backlog was not emptied");
        assert!(slot.is_some(), "the started reaper was not kept");
    }

    #[test]
    fn every_run_retries_the_parked_children() {
        let mut child = Command::new("/bin/sleep").arg("30").process_group(0).spawn().expect("spawn sleep");
        let pid = child.id();
        let _ = child.kill();
        thread::sleep(Duration::from_millis(100));
        REAPER_BACKLOG.lock().unwrap_or_else(PoisonError::into_inner).push(child);
        let run = run_bounded(Path::new("/bin/sh"), &["-c", "true"], Duration::from_secs(5), 64, 64).expect("spawn sh");
        assert!(run.success());
        let still_parked = REAPER_BACKLOG.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|c| c.id() == pid);
        assert!(!still_parked, "the run did not retry the backlog");
        assert!(eventually_gone(&pid.to_string()), "the parked child stayed a zombie");
    }

    fn sh_in(script: &str, timeout: Duration, groups: &Groups) -> (BoundedRun, Duration) {
        let limits = RunLimits { timeout, max_stdout: 4096, max_stderr: 4096 };
        let started = Instant::now();
        let run = run_bounded_in(Path::new("/bin/sh"), &["-c", script], &[], &limits, group_membership, groups)
            .expect("spawn sh");
        (run, started.elapsed())
    }

    #[test]
    fn kill_all_kills_every_in_flight_group_and_leaves_none_registered() {
        // A private registry: the global one may hold other tests' children.
        static GROUPS: Groups = Groups::new();
        let worker = thread::spawn(|| sh_in("sleep 30 & echo $!; sleep 30", Duration::from_secs(20), &GROUPS));
        let until = Instant::now() + Duration::from_secs(5);
        while GROUPS.len() == 0 && Instant::now() < until {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(GROUPS.len(), 1, "the running child was not registered");
        // Let the shell start its background holder before the kill.
        thread::sleep(Duration::from_millis(300));
        assert_eq!(GROUPS.kill_all(), 1);
        let (run, elapsed) = worker.join().expect("runner thread");
        assert!(!run.timed_out, "{run:?}");
        assert!(!run.success());
        assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
        assert!(eventually_dead(&holder(&run)), "a group member survived kill_all");
        assert_eq!(GROUPS.len(), 0, "a reaped child stayed registered");
        assert_eq!(GROUPS.kill_all(), 0);
    }

    #[test]
    fn after_kill_all_a_run_is_refused_without_spawning() {
        static GROUPS: Groups = Groups::new();
        assert_eq!(GROUPS.kill_all(), 0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let marker = std::env::temp_dir().join(format!("thm-quit-{}-{nanos}", std::process::id()));
        let limits = RunLimits { timeout: Duration::from_secs(5), max_stdout: 4096, max_stderr: 4096 };
        let script = format!("touch '{}'", marker.display());
        let result = run_bounded_in(Path::new("/bin/sh"), &["-c", &script], &[], &limits, group_membership, &GROUPS);
        let spawned = marker.exists();
        let _ = std::fs::remove_file(&marker);
        assert!(result.is_err(), "a run started after kill_all: {result:?}");
        assert!(!spawned, "a child was spawned after kill_all");
        assert_eq!(GROUPS.len(), 0);
        // A program that cannot exist proves the refusal happens before any
        // spawn attempt: a spawn would fail with NotFound instead.
        let missing = run_bounded_in(Path::new("/nonexistent/thm-never"), &[], &[], &limits, group_membership, &GROUPS);
        let error = missing.expect_err("refused after kill_all");
        assert_eq!(error.kind(), io::ErrorKind::Other, "not retryable: {error}");
        assert_eq!(error.to_string(), "the app is quitting");
    }

    #[test]
    fn a_child_registered_after_kill_all_is_killed_at_once() {
        // kill_all ran between the pre-spawn check and the registration.
        static GROUPS: Groups = Groups::new();
        let mut child = Command::new("/bin/sh")
            .args(["-c", "sleep 30 & echo $!; wait"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("spawn sh");
        let leader = child.id().to_string();
        let mut line = String::new();
        io::BufRead::read_line(&mut io::BufReader::new(child.stdout.take().expect("stdout")), &mut line)
            .expect("holder pid");
        let member = line.trim().to_owned();
        assert_eq!(GROUPS.kill_all(), 0);
        let registered = register(child, &GROUPS);
        let leader_dead = eventually_dead(&leader);
        let member_dead = eventually_dead(&member);
        if !member_dead {
            let _ = signal("-KILL", &member);
        }
        if let Ok(mut child) = registered {
            let _ = child.kill();
            let _ = child.wait();
            panic!("a child registered after kill_all was kept running");
        }
        assert!(leader_dead, "the late child survived kill_all");
        assert!(member_dead, "a member of the late child's group survived kill_all");
        assert_eq!(GROUPS.len(), 0, "the late child stayed registered");
    }

    #[test]
    fn finished_and_timed_out_runs_leave_no_group_registered() {
        static GROUPS: Groups = Groups::new();
        let (run, _) = sh_in("echo out", Duration::from_secs(5), &GROUPS);
        assert!(run.success());
        assert_eq!(GROUPS.len(), 0, "a completed run stayed registered");
        let (run, _) = sh_in("sleep 30", Duration::from_millis(200), &GROUPS);
        assert!(run.timed_out);
        assert_eq!(GROUPS.len(), 0, "a timed-out run stayed registered");
        let (run, _) = sh_in("sleep 30 & echo $!; exit 0", Duration::from_secs(5), &GROUPS);
        assert!(run.success());
        let _ = signal("-KILL", &holder(&run));
        assert_eq!(GROUPS.len(), 0, "a run with a pipe holder stayed registered");
    }

    #[test]
    fn spawn_failure_never_leaks_a_path() {
        let missing = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(spawn_failure("ssh", &missing, "Install it"), "ssh was not found on PATH. Install it.");
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "permission denied");
        assert_eq!(spawn_failure("ssh", &denied, "x"), "Could not start ssh: permission denied");
    }
}
