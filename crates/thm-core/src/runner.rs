//! Bounded child-process runner: a wall-clock timeout plus byte budgets on
//! stdout and stderr. Overflow and timeout kill the child; output is never
//! silently truncated.
//!
//! The child runs in its own process group, and timeout, overflow, or a
//! descendant still holding the output open after the child exited kill the
//! whole group. Output arrives over socketpairs with a read timeout, so each
//! reader thread re-checks an abort flag at least every [`READ_TICK`]:
//! [`run_bounded_with`] never returns before both reader threads ended, even
//! when a process outside the group (a daemonized ControlPersist master, or a
//! concurrent spawn that inherited the descriptor) keeps a write end open.

use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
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
    let (stdout_ours, stdout_child) = output_channel()?;
    let (stderr_ours, stderr_child) = output_channel()?;
    let mut child = {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(OwnedFd::from(stdout_child)))
            .stderr(Stdio::from(OwnedFd::from(stderr_child)))
            .process_group(0);
        command.spawn()?
        // `command` drops here and closes our copies of the child's ends, so
        // EOF arrives once the child and its descendants close theirs.
    };

    let overflow = Arc::new(AtomicBool::new(false));
    let abort = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<(bool, BoundedText)>();
    let mut readers: Vec<JoinHandle<()>> = Vec::with_capacity(2);
    for (is_stdout, stream, max_bytes) in [(true, stdout_ours, limits.max_stdout), (false, stderr_ours, limits.max_stderr)] {
        let spawned = spawn_reader(stream, is_stdout, max_bytes, Arc::clone(&overflow), Arc::clone(&abort), tx.clone());
        match spawned {
            Ok(handle) => readers.push(handle),
            Err(error) => {
                kill_process_group(&mut child);
                reap(&mut child, KILL_GRACE);
                abort.store(true, Ordering::SeqCst);
                join_all(readers);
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
            kill_process_group(&mut child);
            break (reap(&mut child, KILL_GRACE), false);
        }
        match child.try_wait() {
            Ok(Some(status)) => break (Some(status), true),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                kill_process_group(&mut child);
                break (reap(&mut child, KILL_GRACE), false);
            }
            Ok(None) => outputs.wait(&rx, POLL_INTERVAL),
            Err(_) => {
                kill_process_group(&mut child);
                break (reap(&mut child, KILL_GRACE), false);
            }
        }
    };

    if exited && !outputs.wait_all(&rx, EXIT_GRACE) {
        // A descendant (ProxyCommand, background job) still holds a stream.
        // The child is already reaped; while any member of its group lives
        // the kernel keeps the group id reserved, so this reaches exactly
        // those descendants. (If the holder is outside the group and the
        // group is empty, the id could in theory be reused in the
        // milliseconds since reaping; pids are allocated sequentially, so
        // that window is accepted.)
        kill_process_group(&mut child);
    }
    if !outputs.wait_all(&rx, KILL_GRACE) {
        // Held open from outside the group: stop reading; every reader sees
        // the flag within one READ_TICK.
        abort.store(true, Ordering::SeqCst);
        outputs.wait_until_disconnected(&rx);
    }
    join_all(readers);

    Ok(BoundedRun {
        stdout: outputs.stdout.unwrap_or_default(),
        stderr: outputs.stderr.unwrap_or_default(),
        timed_out,
        status,
    })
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
    let group = format!("-{}", child.id());
    for kill in KILL_PROGRAMS {
        let status = Command::new(kill)
            .args(["-s", "KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match status {
            Ok(status) if status.success() => return,
            Ok(_) => break,
            Err(_) => continue,
        }
    }
    let _ = child.kill();
}

/// Reap a killed child, waiting at most `grace`.
fn reap(child: &mut Child, grace: Duration) -> Option<ExitStatus> {
    let until = Instant::now() + grace;
    loop {
        match child.try_wait() {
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
    fn spawn_failure_never_leaks_a_path() {
        let missing = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(spawn_failure("ssh", &missing, "Install it"), "ssh was not found on PATH. Install it.");
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "permission denied");
        assert_eq!(spawn_failure("ssh", &denied, "x"), "Could not start ssh: permission denied");
    }
}
