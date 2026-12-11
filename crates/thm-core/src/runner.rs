//! Bounded child-process runner: a wall-clock timeout plus byte budgets on
//! stdout and stderr. Overflow and timeout kill the child; output is never
//! silently truncated.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(15);
/// How long to wait for the pipes to drain after the child was killed.
const KILL_GRACE: Duration = Duration::from_secs(1);

/// Text collected under a byte budget.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoundedText {
    pub text: String,
    pub overflow: bool,
}

/// Collect a stream under a byte budget. Overflow calls `on_overflow` (which
/// kills the producer) and is reported with empty text rather than truncated.
pub fn read_bounded<R: Read>(mut reader: R, max_bytes: usize, on_overflow: impl FnOnce()) -> BoundedText {
    let mut collected = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if collected.len() + n > max_bytes {
                    on_overflow();
                    return BoundedText { text: String::new(), overflow: true };
                }
                collected.extend_from_slice(&chunk[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    BoundedText { text: String::from_utf8_lossy(&collected).into_owned(), overflow: false }
}

/// Result of [`run_bounded`].
#[derive(Debug)]
pub struct BoundedRun {
    pub stdout: BoundedText,
    pub stderr: BoundedText,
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
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let overflow = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<(bool, BoundedText)>();
    let mut readers = 0;
    if let Some(stdout) = child.stdout.take() {
        readers += 1;
        spawn_reader(stdout, true, max_stdout, Arc::clone(&overflow), tx.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        readers += 1;
        spawn_reader(stderr, false, max_stderr, Arc::clone(&overflow), tx.clone());
    }
    drop(tx);

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let mut killed = false;
    let status = loop {
        if overflow.load(Ordering::SeqCst) {
            let _ = child.kill();
            killed = true;
            break child.wait().ok();
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                killed = true;
                let _ = child.kill();
                break child.wait().ok();
            }
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(_) => {
                let _ = child.kill();
                killed = true;
                break child.wait().ok();
            }
        }
    };

    let mut stdout = BoundedText::default();
    let mut stderr = BoundedText::default();
    for _ in 0..readers {
        let wait = if killed {
            KILL_GRACE
        } else {
            deadline.saturating_duration_since(Instant::now())
        };
        match rx.recv_timeout(wait) {
            Ok((true, text)) => stdout = text,
            Ok((false, text)) => stderr = text,
            Err(_) => {
                // A grandchild still holds the pipe open past the deadline.
                timed_out = true;
                break;
            }
        }
    }

    Ok(BoundedRun { stdout, stderr, timed_out, status })
}

fn spawn_reader<R: Read + Send + 'static>(
    reader: R,
    is_stdout: bool,
    max_bytes: usize,
    overflow: Arc<AtomicBool>,
    tx: mpsc::Sender<(bool, BoundedText)>,
) {
    thread::spawn(move || {
        let text = read_bounded(reader, max_bytes, || overflow.store(true, Ordering::SeqCst));
        let _ = tx.send((is_stdout, text));
    });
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
        assert_eq!(result, BoundedText { text: "hello world".into(), overflow: false });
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
