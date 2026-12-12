//! The local pseudo-terminal running `ssh -t -- <host> [command]`.
//!
//! A reader thread moves program output into an [`Inbox`] the UI task
//! awaits; a writer thread drains keyboard bytes into the PTY, so the UI
//! thread never blocks on the PTY.

use std::future::poll_fn;
use std::io::{ErrorKind, Read, Write};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::system::valid_ssh_host;

/// Output the reader thread buffers before it waits for the UI to catch up.
const MAX_PENDING: usize = 4 << 20;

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

#[derive(Default)]
struct Pending {
    data: Vec<u8>,
    closed: bool,
    waker: Option<Waker>,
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

    fn push(&self, bytes: &[u8]) {
        let mut p = self.lock();
        while p.data.len() >= MAX_PENDING && !p.closed {
            p = self.room.wait(p).unwrap_or_else(PoisonError::into_inner);
        }
        p.data.extend_from_slice(bytes);
        if let Some(waker) = p.waker.take() {
            waker.wake();
        }
    }

    fn close(&self) {
        let mut p = self.lock();
        p.closed = true;
        if let Some(waker) = p.waker.take() {
            waker.wake();
        }
        self.room.notify_all();
    }

    /// Wait for output: everything buffered so far, and whether the program
    /// side is closed (no more output will follow).
    pub async fn next(&self) -> (Vec<u8>, bool) {
        poll_fn(|cx| {
            let mut p = self.lock();
            if p.data.is_empty() && !p.closed {
                p.waker = Some(cx.waker().clone());
                return Poll::Pending;
            }
            let data = std::mem::take(&mut p.data);
            self.room.notify_all();
            Poll::Ready((data, p.closed))
        })
        .await
    }
}

/// A running `ssh` on a PTY. Dropping it kills the child.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
    input: Sender<Vec<u8>>,
    inbox: Arc<Inbox>,
}

fn pty_size(cols: u16, rows: u16, cell_w: u16, cell_h: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: cols.saturating_mul(cell_w), pixel_height: rows.saturating_mul(cell_h) }
}

impl Pty {
    /// Start `ssh -t -- <host> [command]` on a `cols` × `rows` PTY.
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

        let inbox = Arc::new(Inbox::default());
        let sink = inbox.clone();
        let (input, keys) = mpsc::channel::<Vec<u8>>();
        let pty = Self { master: pair.master, child: Some(child), input, inbox };
        std::thread::Builder::new()
            .name("thm-pty-read".into())
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => sink.push(&buf[..n]),
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                sink.close();
            })
            .map_err(|e| format!("Could not start the terminal reader: {e}"))?;
        std::thread::Builder::new()
            .name("thm-pty-write".into())
            .spawn(move || {
                for bytes in keys {
                    if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("Could not start the terminal writer: {e}"))?;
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
    pub fn resize(&self, cols: u16, rows: u16, cell_w: u16, cell_h: u16) {
        let _ = self.master.resize(pty_size(cols, rows, cell_w, cell_h));
    }

    /// Exit code once the child has been reaped.
    pub fn exit_code(&mut self) -> Option<u32> {
        self.child.as_mut()?.try_wait().ok().flatten().map(|status| status.exit_code())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.inbox.close();
        if let Some(mut child) = self.child.take() {
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
            // Reap off the UI thread so no zombie is left behind.
            let _ = std::thread::Builder::new().name("thm-pty-reap".into()).spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::BTOP_COMMAND;

    #[test]
    fn ssh_argv_is_tty_separator_host_and_optional_command() {
        assert_eq!(ssh_args("nas.tail.ts.net", None).expect("ssh"), ["-t", "--", "nas.tail.ts.net"]);
        assert_eq!(ssh_args("100.64.0.1", Some(BTOP_COMMAND)).expect("btop"), ["-t", "--", "100.64.0.1", BTOP_COMMAND]);
    }

    #[test]
    fn unsafe_hosts_are_refused() {
        for host in ["", "-oProxyCommand=x", "a b", "a\nb"] {
            assert_eq!(ssh_args(host, None), Err("Refusing an unsafe SSH target".to_owned()), "{host:?}");
            assert!(ssh_command(host, Some(BTOP_COMMAND)).is_err(), "{host:?}");
        }
    }

    #[test]
    fn inbox_coalesces_output_until_closed() {
        let inbox = Inbox::default();
        inbox.push(b"ab");
        inbox.push(b"c");
        assert_eq!(gpui_kit::block_on(inbox.next()), (b"abc".to_vec(), false));
        inbox.push(b"d");
        inbox.close();
        assert_eq!(gpui_kit::block_on(inbox.next()), (b"d".to_vec(), true));
        assert_eq!(gpui_kit::block_on(inbox.next()), (Vec::new(), true));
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
