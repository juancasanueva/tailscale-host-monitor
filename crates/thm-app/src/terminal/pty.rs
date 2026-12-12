//! The local pseudo-terminal running `ssh -t -- <host> [command]`.
//!
//! A reader thread moves program output into an [`Inbox`] the UI task
//! awaits in bounded batches; a writer thread drains keyboard bytes into
//! the PTY; a waiter thread reaps the child, reports its exit status and,
//! when the session is dropped, kills it. The UI thread never blocks on
//! the PTY or the child.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::time::Duration;

use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};

use crate::system::valid_ssh_host;

/// Output the reader thread buffers before it waits for the UI to catch up.
const MAX_PENDING: usize = 4 << 20;
/// How often the waiter thread checks whether the child exited.
const WAIT_POLL: Duration = Duration::from_millis(50);

/// Environment for the remote program: remote hosts lack Ghostty's
/// `xterm-ghostty` terminfo, so advertise the common xterm one.
pub const TERMINAL_ENV: [(&str, &str); 2] = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")];

/// `ssh` arguments for a session; refuses hosts `valid_ssh_host` rejects.
pub fn ssh_args(host: &str, command: Option<&str>) -> Result<Vec<String>, String> {
    if !valid_ssh_host(host) {
        return Err("Refusing an unsafe SSH target".to_owned());
    }
    let mut args = vec!["-t".to_owned(), "--".to_owned(), host.to_owned()];
    args.extend(command.map(str::to_owned));
    Ok(args)
}

/// The `ssh` command line with the terminal environment.
pub fn ssh_command(host: &str, command: Option<&str>) -> Result<CommandBuilder, String> {
    let mut cmd = CommandBuilder::new("ssh");
    cmd.args(ssh_args(host, command)?);
    for (key, value) in TERMINAL_ENV {
        cmd.env(key, value);
    }
    if let Some(home) = std::env::var_os("HOME") {
        cmd.cwd(home);
    }
    Ok(cmd)
}

/// How the program ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exit {
    /// Exit code, when the child could be reaped.
    pub code: Option<u32>,
    /// The signal that ended it, if any.
    pub signal: Option<String>,
}

impl Exit {
    fn from_status(status: &ExitStatus) -> Self {
        Self { code: Some(status.exit_code()), signal: status.signal().map(str::to_owned) }
    }

    /// The line the session prints under the final screen.
    pub fn note(&self) -> String {
        match (&self.signal, self.code) {
            (Some(signal), _) => format!("[process exited: {signal}]"),
            (None, Some(code)) if code != 0 => format!("[process exited: {code}]"),
            _ => "[process exited]".to_owned(),
        }
    }
}

/// One batch of program output for the UI task.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub bytes: Vec<u8>,
    /// Set once every byte has been delivered and the program has exited.
    pub exit: Option<Exit>,
}

#[derive(Default)]
struct Pending {
    data: VecDeque<u8>,
    reader_done: bool,
    exit: Option<Exit>,
    /// The session is gone; the reader must not wait for room.
    released: bool,
    waker: Option<Waker>,
}

impl Pending {
    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }
}

/// Program output waiting for the UI thread.
#[derive(Default)]
pub struct Inbox {
    pending: Mutex<Pending>,
    room: Condvar,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queue program output; dropped once the session is gone (nobody reads it).
    fn push(&self, bytes: &[u8]) {
        let mut p = self.lock();
        while p.data.len() >= MAX_PENDING && !p.released {
            p = self.room.wait(p).unwrap_or_else(PoisonError::into_inner);
        }
        if p.released {
            return;
        }
        p.data.extend(bytes);
        p.wake();
    }

    fn close_reader(&self) {
        let mut p = self.lock();
        p.reader_done = true;
        p.wake();
    }

    fn set_exit(&self, exit: Exit) {
        let mut p = self.lock();
        p.exit = Some(exit);
        p.wake();
    }

    fn release(&self) {
        self.lock().released = true;
        self.room.notify_all();
    }

    /// Wait for at most `max` bytes of output. The batch that empties the
    /// inbox after the reader closed and the child exited carries the exit.
    pub async fn next(&self, max: usize) -> Output {
        poll_fn(|cx| {
            let mut p = self.lock();
            let finished = |p: &Pending| if p.data.is_empty() && p.reader_done { p.exit.clone() } else { None };
            if !p.data.is_empty() {
                let n = max.max(1).min(p.data.len());
                let bytes: Vec<u8> = p.data.drain(..n).collect();
                self.room.notify_all();
                return Poll::Ready(Output { bytes, exit: finished(&p) });
            }
            if let Some(exit) = finished(&p) {
                return Poll::Ready(Output { bytes: Vec::new(), exit: Some(exit) });
            }
            p.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

type Killer = Box<dyn ChildKiller + Send + Sync>;

/// Killers of the children still running, for [`kill_all`] at quit.
static LIVE: Mutex<Vec<(u64, Killer)>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn live() -> MutexGuard<'static, Vec<(u64, Killer)>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn register(killer: Killer) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    live().push((id, killer));
    id
}

fn unregister(id: u64) {
    live().retain(|(live_id, _)| *live_id != id);
}

type ChildBox = Box<dyn Child + Send + Sync>;

/// Wait for `child` on the waiter thread and return how it ended.
///
/// It polls `try_wait` with the registry lock held, so reaping the child and
/// removing its registry entry are one step: [`kill_all`] can never signal a
/// reaped (and possibly reused) PID. A blocking `wait()` would reap inside
/// the call, before the entry could be removed. When asked to `kill`, it
/// leaves the registry first, then hangs up (SIGHUP, then SIGKILL if the
/// child lingers) and reaps; only this thread signals the PID from then on.
fn wait_for(mut child: ChildBox, id: u64, kill: &AtomicBool) -> Option<ExitStatus> {
    loop {
        if kill.load(Ordering::Relaxed) {
            unregister(id);
            let _ = child.kill();
            return child.wait().ok();
        }
        {
            let mut live = live();
            match child.try_wait() {
                Ok(None) => {}
                done => {
                    live.retain(|(live_id, _)| *live_id != id);
                    return done.ok().flatten();
                }
            }
        }
        std::thread::sleep(WAIT_POLL);
    }
}

/// Hang up every terminal session's `ssh` (app quit). Only sends SIGHUP, so
/// it never blocks.
pub fn kill_all() {
    for (_, killer) in live().iter_mut() {
        let _ = killer.kill();
    }
}

/// A running `ssh` on a PTY. Dropping it kills the child off the UI thread.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    input: Sender<Vec<u8>>,
    inbox: Arc<Inbox>,
    /// Asks the waiter thread to kill the child.
    kill: Arc<AtomicBool>,
}

fn pty_size(cols: u16, rows: u16, cell_w: u16, cell_h: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: cols.saturating_mul(cell_w), pixel_height: rows.saturating_mul(cell_h) }
}

fn thread(name: &str, body: impl FnOnce() + Send + 'static) -> Result<(), String> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(body)
        .map(drop)
        .map_err(|e| format!("Could not start the terminal ({name}): {e}"))
}

impl Pty {
    /// Start `ssh -t -- <host> [command]` on a `cols` x `rows` PTY.
    pub fn spawn(host: &str, command: Option<&str>, cols: u16, rows: u16) -> Result<Self, String> {
        let cmd = ssh_command(host, command)?;
        let pair = native_pty_system()
            .openpty(pty_size(cols, rows, 0, 0))
            .map_err(|e| format!("Could not open a terminal: {e}"))?;
        let mut reader = pair.master.try_clone_reader().map_err(|e| format!("Could not read the terminal: {e}"))?;
        let mut writer = pair.master.take_writer().map_err(|e| format!("Could not write the terminal: {e}"))?;
        let child = pair.slave.spawn_command(cmd).map_err(|e| format!("Could not start ssh: {e}"))?;
        // Only the child keeps the slave open, so its exit ends the reader.
        drop(pair.slave);
        let id = register(child.clone_killer());

        let inbox = Arc::new(Inbox::default());
        let kill = Arc::new(AtomicBool::new(false));
        let (input, keys) = mpsc::channel::<Vec<u8>>();
        let pty = Self { master: pair.master, input, inbox: inbox.clone(), kill: kill.clone() };

        // The waiter takes the child from this slot; if it cannot start,
        // the child is still here to be killed and reaped.
        let slot = Arc::new(Mutex::new(Some(child)));
        let (waiter_slot, waiter_inbox) = (slot.clone(), inbox.clone());
        let waited = thread("thm-pty-wait", move || {
            let child = waiter_slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            let status = child.and_then(|child| wait_for(child, id, &kill));
            waiter_inbox.set_exit(status.as_ref().map(Exit::from_status).unwrap_or_default());
        });
        if let Err(error) = waited {
            // No waiter: kill and reap here (blocks at most for the SIGHUP
            // grace period), so neither a running ssh nor a zombie remains.
            if let Some(mut child) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                unregister(id);
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(error);
        }
        let sink = inbox;
        thread("thm-pty-read", move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => sink.push(&buf[..n]),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            sink.close_reader();
        })?;
        thread("thm-pty-write", move || {
            for bytes in keys {
                if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
        })?;
        Ok(pty)
    }

    /// Program output, for the UI task to await.
    pub fn inbox(&self) -> Arc<Inbox> {
        self.inbox.clone()
    }

    /// Queue bytes for the program (keys, terminal replies).
    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.input.send(bytes);
        }
    }

    /// Tell the kernel (and so the program, via SIGWINCH) the new size.
    pub fn resize(&self, cols: u16, rows: u16, cell_w: u16, cell_h: u16) -> Result<(), String> {
        self.master.resize(pty_size(cols, rows, cell_w, cell_h)).map_err(|e| e.to_string())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // Both only flip flags; the waiter thread kills and reaps.
        self.inbox.release();
        self.kill.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::BTOP_COMMAND;
    use std::pin::pin;
    use std::task::Context;

    #[test]
    fn ssh_argv_is_tty_separator_host_and_optional_command() {
        assert_eq!(ssh_args("nas.tail.ts.net", None).expect("ssh"), ["-t", "--", "nas.tail.ts.net"]);
        assert_eq!(ssh_args("100.64.0.1", Some(BTOP_COMMAND)).expect("btop"), ["-t", "--", "100.64.0.1", BTOP_COMMAND]);
    }

    #[test]
    fn unsafe_hosts_are_refused() {
        for host in ["", "-", "-x", "-oProxyCommand=x", " ", "a b", "a\tb", "a\u{a0}b", "a\u{0}b", "a\nb", "h\r"] {
            assert_eq!(ssh_args(host, None), Err("Refusing an unsafe SSH target".to_owned()), "{host:?}");
            assert!(ssh_command(host, Some(BTOP_COMMAND)).is_err(), "{host:?}");
        }
    }

    #[test]
    fn shell_metacharacters_stay_one_argv_item() {
        let host = "a;touch$(id)'x\"";
        assert_eq!(ssh_args(host, None).expect("argv-only host"), ["-t", "--", host]);
    }

    #[test]
    fn exit_notes_report_failures() {
        assert_eq!(Exit { code: Some(0), signal: None }.note(), "[process exited]");
        assert_eq!(Exit { code: Some(255), signal: None }.note(), "[process exited: 255]");
        assert_eq!(Exit { code: Some(1), signal: Some("Hangup".into()) }.note(), "[process exited: Hangup]");
        assert_eq!(Exit::default().note(), "[process exited]");
    }

    fn poll_now(inbox: &Inbox, max: usize) -> Poll<Output> {
        let mut next = pin!(inbox.next(max));
        next.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn inbox_hands_out_bounded_batches_then_the_exit() {
        let inbox = Inbox::default();
        assert_eq!(poll_now(&inbox, 4), Poll::Pending);
        inbox.push(b"abcdefghij");
        assert_eq!(poll_now(&inbox, 4), Poll::Ready(Output { bytes: b"abcd".to_vec(), exit: None }));
        inbox.close_reader();
        // The reader closed but the child has not been reaped yet.
        assert_eq!(poll_now(&inbox, 4), Poll::Ready(Output { bytes: b"efgh".to_vec(), exit: None }));
        assert_eq!(poll_now(&inbox, 4), Poll::Ready(Output { bytes: b"ij".to_vec(), exit: None }));
        assert_eq!(poll_now(&inbox, 4), Poll::Pending);
        let failed = Exit { code: Some(255), signal: None };
        inbox.set_exit(failed.clone());
        assert_eq!(poll_now(&inbox, 4), Poll::Ready(Output { bytes: Vec::new(), exit: Some(failed) }));
    }

    #[test]
    fn a_released_inbox_discards_output() {
        let inbox = Inbox::default();
        inbox.push(b"kept");
        inbox.release();
        inbox.push(&vec![b'x'; MAX_PENDING * 2]);
        assert_eq!(poll_now(&inbox, 64), Poll::Ready(Output { bytes: b"kept".to_vec(), exit: None }));
        assert_eq!(poll_now(&inbox, 64), Poll::Pending);
    }

    #[test]
    fn the_last_batch_carries_the_exit() {
        let inbox = Inbox::default();
        inbox.push(b"bye");
        inbox.close_reader();
        inbox.set_exit(Exit { code: Some(0), signal: None });
        let Poll::Ready(out) = poll_now(&inbox, 64) else { panic!("the exit is already set") };
        assert_eq!((out.bytes.as_slice(), out.exit.is_some()), (&b"bye"[..], true));
    }

    #[derive(Debug, Default, Clone)]
    struct FakeKiller(Arc<AtomicBool>);

    impl ChildKiller for FakeKiller {
        fn kill(&mut self) -> std::io::Result<()> {
            self.0.store(true, Ordering::Relaxed);
            Ok(())
        }

        fn clone_killer(&self) -> Killer {
            Box::new(self.clone())
        }
    }

    /// A child that checks the registry rules while it is waited for.
    #[derive(Debug)]
    struct FakeChild {
        id: u64,
        polls: u32,
    }

    impl ChildKiller for FakeChild {
        fn kill(&mut self) -> std::io::Result<()> {
            assert!(!live().iter().any(|(id, _)| *id == self.id), "signalled while kill_all could still reach it");
            Ok(())
        }

        fn clone_killer(&self) -> Killer {
            Box::new(FakeKiller::default())
        }
    }

    impl Child for FakeChild {
        fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
            // The registry lock must be held while the child may be reaped.
            assert!(LIVE.try_lock().is_err(), "reaped without the registry lock");
            self.polls += 1;
            Ok((self.polls >= 2).then(|| ExitStatus::with_exit_code(3)))
        }

        fn wait(&mut self) -> std::io::Result<ExitStatus> {
            Ok(ExitStatus::with_exit_code(9))
        }

        fn process_id(&self) -> Option<u32> {
            None
        }
    }

    #[test]
    fn reaping_and_unregistering_are_one_step() {
        let id = register(Box::new(FakeKiller::default()));
        let status = wait_for(Box::new(FakeChild { id, polls: 0 }), id, &AtomicBool::new(false));
        assert_eq!(status.map(|s| s.exit_code()), Some(3));
        assert!(!live().iter().any(|(live_id, _)| *live_id == id));
    }

    #[test]
    fn a_killed_child_leaves_the_registry_before_it_is_signalled() {
        let id = register(Box::new(FakeKiller::default()));
        let status = wait_for(Box::new(FakeChild { id, polls: 0 }), id, &AtomicBool::new(true));
        assert_eq!(status.map(|s| s.exit_code()), Some(9));
        assert!(!live().iter().any(|(live_id, _)| *live_id == id));
    }

    #[test]
    fn kill_all_hangs_up_live_children_only() {
        let (alive, gone) = (FakeKiller::default(), FakeKiller::default());
        let alive_id = register(Box::new(alive.clone()));
        let gone_id = register(Box::new(gone.clone()));
        unregister(gone_id);
        kill_all();
        unregister(alive_id);
        assert!(alive.0.load(Ordering::Relaxed));
        assert!(!gone.0.load(Ordering::Relaxed));
    }

    #[test]
    fn command_runs_ssh_with_xterm_terminfo() {
        let cmd = ssh_command("nas", Some(BTOP_COMMAND)).expect("command");
        let argv: Vec<String> = cmd.get_argv().iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(argv, ["ssh", "-t", "--", "nas", BTOP_COMMAND]);
        assert_eq!(cmd.get_env("TERM").and_then(|v| v.to_str()), Some("xterm-256color"));
        assert_eq!(cmd.get_env("COLORTERM").and_then(|v| v.to_str()), Some("truecolor"));
    }
}
