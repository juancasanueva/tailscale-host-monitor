//! Agentless host telemetry over one read-only SSH round trip.

mod containers;
mod host;
mod sections;

use std::path::Path;
use std::time::{Duration, Instant};

use crate::clock::now_iso8601;
use crate::js;
use crate::model::ServerSnapshot;
use crate::runner::{run_bounded_with, spawn_failure, RunLimits};

pub use containers::parse_containers;
pub use host::{group_disks_by_source, is_virtual_net_iface, parse_disk_rows, parse_host, parse_size, DiskRow};
pub use sections::{split_sections, Sections};

pub const SSH_TIMEOUT: Duration = Duration::from_secs(15);
pub const MAX_SSH_STDOUT_BYTES: usize = 1_048_576; // 1 MiB
pub const MAX_SSH_STDERR_BYTES: usize = 16_384;
pub const MAX_CONTAINERS: usize = 256;
pub const MAX_DISKS: usize = 64;
pub const MAX_FAILED_UNITS: usize = 16;

/// Production budgets for one SSH round trip.
pub const SSH_LIMITS: RunLimits =
    RunLimits { timeout: SSH_TIMEOUT, max_stdout: MAX_SSH_STDOUT_BYTES, max_stderr: MAX_SSH_STDERR_BYTES };

/// Tail of every `partial` message.
const INCOMPLETE: &str = "workloads may be incomplete";

const SSH_INSTALL_HINT: &str = "Install an OpenSSH client to collect host metrics";

/// One read-only remote script per refresh (the reference script, plus a `t`
/// helper that bounds every container/VM probe with `timeout -k 2 5`, or
/// `timeout 5` where `-k` is unsupported, when the host has a working
/// `timeout`). A probe cut off by that timeout prints `@@TIMEOUT <probe>@@`
/// (`docker`, `podman`, `kvm`, `qm`, `pct`) on the script's real stdout
/// (fd 3, so it also escapes `$(...)` and pipes), and its `sudo -n` retry
/// is skipped so a hung probe never costs two timeouts. Cut-off statuses
/// count only when `t` applied a timeout: 124 (GNU `timeout`), 137 (the
/// `-k` SIGKILL), and 143 (busybox `timeout`, whose SIGTERM the shell sees
/// directly). A probe that was OOM-killed (137) or terminated by someone
/// else (143) inside that window is labelled a timeout too; both are
/// accepted, since the probe produced no usable answer either way.
///
/// The script is plain POSIX `sh`, robust under dash (`pipefail` only where
/// supported) and without filename globs, but sshd hands the remote command
/// to the user's login shell (zsh, fish, ...), so it is always sent through
/// [`remote_command`] to run under `sh`.
///
/// Collects kernel telemetry (/proc/loadavg, /proc/uptime, /proc/stat,
/// /proc/meminfo, /proc/net/dev, hwmon/thermal, failed systemd units),
/// storage pools (df with hang protection), Docker and Podman independently,
/// KVM/libvirt domains across system and session URIs, and Proxmox VE
/// QEMU/LXC guests. Unprivileged access is attempted before `sudo -n`;
/// `inspect` / `domstats` stay narrow so environment variables and domain XML
/// never leave the host.
pub const REMOTE_SCRIPT: &str = include_str!("../remote_script.sh");

/// The remote command sent after the host: [`REMOTE_SCRIPT`] as one
/// single-quoted `sh -c` argument, so the login shell only parses a quoted
/// word and the script itself always runs under POSIX `sh`.
pub fn remote_command() -> String {
    format!("sh -c {}", sh_single_quote(REMOTE_SCRIPT))
}

/// `text` as one single-quoted shell word (`'` becomes `'\''`).
fn sh_single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `ssh` argv for a host. `--` terminates options so a discovered or
/// configured host can never be parsed as an ssh option.
///
/// Keepalives (`ServerAliveInterval=10`, `ServerAliveCountMax=3`) make an
/// `ssh` whose peer went silent exit on its own within about 30 s. A live
/// run is already bounded by [`SSH_TIMEOUT`]; the keepalive only matters
/// for an `ssh` orphaned by the app (e.g. a crash). Command-line `-o` wins
/// over `~/.ssh/config`, so these two cannot be overridden there.
pub fn ssh_command_for_host(ssh_host: &str) -> Vec<String> {
    [
        "ssh",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "ServerAliveInterval=10",
        "-o",
        "ServerAliveCountMax=3",
        "--",
        ssh_host,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Raw script output, or an error message for the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshOutput {
    pub stdout: String,
    pub error: String,
}

/// Run the remote script on `ssh_host` with the `ssh` found on PATH.
pub fn run_ssh(ssh_host: &str) -> SshOutput {
    run_ssh_with(Path::new("ssh"), ssh_host)
}

/// [`run_ssh`] with an explicit ssh executable.
pub fn run_ssh_with(program: &Path, ssh_host: &str) -> SshOutput {
    run_ssh_with_limits(program, ssh_host, &SSH_LIMITS)
}

/// [`run_ssh_with`] with explicit budgets (tests use short timeouts).
pub fn run_ssh_with_limits(program: &Path, ssh_host: &str, limits: &RunLimits) -> SshOutput {
    run_ssh_inner(program, ssh_host, limits).0
}

/// [`run_ssh_with_limits`] plus whether the SSH run timed out after the
/// vitals arrived (the output is kept, but the workloads may be incomplete).
fn run_ssh_inner(program: &Path, ssh_host: &str, limits: &RunLimits) -> (SshOutput, bool) {
    let argv = ssh_command_for_host(ssh_host);
    let remote = remote_command();
    let mut args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    args.push(&remote);
    let failed = |error: String| (SshOutput { stdout: String::new(), error }, false);

    let run = match run_bounded_with(program, &args, limits) {
        Ok(run) => run,
        Err(error) => return failed(spawn_failure("ssh", &error, SSH_INSTALL_HINT)),
    };

    if run.stdout.overflow {
        return failed(format!("ssh {ssh_host} stdout exceeded {} bytes", limits.max_stdout));
    }
    if run.stderr.overflow {
        return failed(format!("ssh {ssh_host} stderr exceeded {} bytes", limits.max_stderr));
    }
    for (stream, text) in [("stdout", &run.stdout), ("stderr", &run.stderr)] {
        if let Some(error) = &text.read_error {
            return failed(format!("ssh {ssh_host} {stream} read failed: {}", js::squash(error, 160)));
        }
    }
    if run.timed_out {
        // Keep the vitals that arrived before a slow workload probe stalled,
        // but only once all of them did: `@@NET@@` follows the last vitals
        // section (memory and disks), so a host that hung earlier (in
        // `systemctl --failed`, `df`) is a timeout, not a host with zero
        // memory and no disks.
        let sections = split_sections(&run.stdout.text);
        if sections.contains("NET") && parse_host(&sections).is_some() {
            return (SshOutput { stdout: run.stdout.text, error: String::new() }, true);
        }
        return failed(format!("ssh {ssh_host} timed out"));
    }
    if !run.success() && !run.stdout.text.contains("@@HOST@@") {
        let detail = js::squash(&run.stderr.text, 240);
        return failed(if detail.is_empty() { format!("ssh exited {}", run.exit_label()) } else { detail });
    }
    (SshOutput { stdout: run.stdout.text, error: String::new() }, false)
}

/// Collect one host snapshot (blocking). Never panics; failures become an
/// error string with `host: None`.
pub fn collect_snapshot(ssh_host: &str) -> ServerSnapshot {
    collect_snapshot_with(Path::new("ssh"), ssh_host)
}

/// [`collect_snapshot`] with an explicit ssh executable.
pub fn collect_snapshot_with(program: &Path, ssh_host: &str) -> ServerSnapshot {
    collect_snapshot_with_limits(program, ssh_host, &SSH_LIMITS)
}

/// [`collect_snapshot_with`] with explicit budgets (tests use short timeouts).
///
/// A run cut off by the SSH timeout after the vitals arrived, or one whose
/// script reported `@@TIMEOUT <probe>@@`, keeps its data with an empty
/// `error` and sets `partial`. The cut-off run has no `rtt_ms`: its elapsed
/// time is the timeout, not a round trip.
pub fn collect_snapshot_with_limits(program: &Path, ssh_host: &str, limits: &RunLimits) -> ServerSnapshot {
    let started = Instant::now();
    let (SshOutput { stdout, error }, cut_off) = run_ssh_inner(program, ssh_host, limits);
    let rtt_ms = Some((js::round(started.elapsed().as_secs_f64() * 1000.0) as u64).max(1));
    if !error.is_empty() {
        return ServerSnapshot {
            schema_version: 1,
            generated_at: now_iso8601(),
            ssh_host: ssh_host.to_owned(),
            host: None,
            containers: Vec::new(),
            error,
            rtt_ms,
            partial: None,
        };
    }
    let sections = split_sections(&stdout);
    let partial = if cut_off {
        Some(format!("ssh {ssh_host} timed out; {INCOMPLETE}"))
    } else if !sections.timeouts().is_empty() {
        Some(format!("{} timed out; {INCOMPLETE}", sections.timeouts().join(", ")))
    } else {
        None
    };
    ServerSnapshot {
        schema_version: 1,
        generated_at: now_iso8601(),
        ssh_host: ssh_host.to_owned(),
        host: parse_host(&sections),
        containers: parse_containers(&sections),
        error: String::new(),
        rtt_ms: if cut_off { None } else { rtt_ms },
        partial,
    }
}
