//! Bounded runner behavior against real child processes: process-group
//! kills, pipe holders, partial output on timeout, and read errors.

use std::io::{self, Read};
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use thm_core::runner::{read_bounded, run_bounded_with, BoundedRun, RunLimits};

fn limits(timeout_ms: u64) -> RunLimits {
    RunLimits { timeout: Duration::from_millis(timeout_ms), max_stdout: 4096, max_stderr: 4096 }
}

fn sh(script: &str, limits: &RunLimits) -> (BoundedRun, Duration) {
    let started = Instant::now();
    let run = run_bounded_with(Path::new("/bin/sh"), &["-c", script], limits).expect("spawn sh");
    (run, started.elapsed())
}

fn alive(pid: u32) -> bool {
    Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// SIGKILL delivery is asynchronous; give the kernel a moment to reap.
fn eventually_dead(pid: u32) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if !alive(pid) {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

fn first_pid(text: &str) -> u32 {
    text.lines().next().and_then(|l| l.trim().parse().ok()).unwrap_or_else(|| panic!("no pid in {text:?}"))
}

struct FailingReader {
    served: bool,
}

impl Read for FailingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.served {
            return Err(io::Error::other("boom"));
        }
        self.served = true;
        buf[..3].copy_from_slice(b"abc");
        Ok(3)
    }
}

#[test]
fn a_read_error_is_reported_not_returned_as_complete_text() {
    let result = read_bounded(FailingReader { served: false }, 64, || {});
    assert!(!result.overflow);
    assert_eq!(result.text, "abc");
    assert_eq!(result.read_error.as_deref(), Some("boom"));
}

#[test]
fn a_background_child_holding_both_pipes_does_not_turn_a_finished_run_into_a_timeout() {
    let (run, elapsed) = sh("sleep 30 & echo $!; exit 0", &limits(5_000));
    assert!(!run.timed_out, "{run:?}");
    assert!(run.success());
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    // The holder shares the child's process group and is killed with it.
    assert!(eventually_dead(first_pid(&run.stdout.text)), "pipe holder survived");
}

#[test]
fn a_background_child_holding_only_stderr_keeps_the_complete_stdout() {
    let (run, elapsed) = sh("sleep 30 >/dev/null & echo out; exit 0", &limits(5_000));
    assert!(!run.timed_out);
    assert_eq!(run.stdout.text, "out\n");
    assert_eq!(run.stdout.read_error, None);
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
}

#[test]
fn a_timeout_keeps_partial_stdout_and_kills_the_whole_process_group() {
    let (run, elapsed) = sh("sleep 30 & echo $!; echo partial; sleep 30", &limits(300));
    assert!(run.timed_out);
    assert!(!run.success());
    assert!(run.stdout.text.ends_with("partial\n"), "{:?}", run.stdout.text);
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    assert!(eventually_dead(first_pid(&run.stdout.text)), "background sleep survived the timeout");
}

#[test]
fn an_overflow_kills_the_whole_process_group() {
    let limits = RunLimits { timeout: Duration::from_secs(5), max_stdout: 1024, max_stderr: 1024 };
    let (run, elapsed) = sh("sleep 30 & echo $! >&2; head -c 5000 /dev/zero; sleep 30", &limits);
    assert!(run.stdout.overflow);
    assert!(!run.timed_out);
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    assert!(eventually_dead(first_pid(&run.stderr.text)), "background sleep survived the overflow");
}

#[test]
fn an_overflow_leaves_no_group_member_forked_during_the_kill() {
    let lim = RunLimits { timeout: Duration::from_secs(5), max_stdout: 1024, max_stderr: 4096 };
    let handles: Vec<_> = (0..20)
        .map(|_| thread::spawn(move || sh("head -c 50000 /dev/zero; sleep 39.321", &lim).0.stdout.overflow))
        .collect();
    assert!(handles.into_iter().all(|h| h.join().unwrap()));
    thread::sleep(Duration::from_millis(300));
    let ps = Command::new("/bin/ps").args(["-axo", "pid=,command="]).output().unwrap();
    let left: Vec<String> = String::from_utf8_lossy(&ps.stdout).lines()
        .filter(|l| l.contains("sleep 39.321")).map(|l| l.split_whitespace().next().unwrap().to_owned()).collect();
    for pid in &left { let _ = Command::new("/bin/kill").args(["-KILL", pid]).status(); }
    assert!(left.is_empty(), "group members survived the overflow kill: {left:?}");
}

#[test]
fn readers_are_released_even_when_a_holder_escapes_the_process_group() {
    if !Path::new("/usr/bin/perl").is_file() {
        eprintln!("skipped: /usr/bin/perl is unavailable to call setsid()");
        return;
    }
    // The holder leaves the group (setsid), so a group kill cannot reach it.
    let (run, elapsed) =
        sh("/usr/bin/perl -MPOSIX -e 'POSIX::setsid(); sleep 30' & echo $!; exit 0", &limits(5_000));
    let holder = first_pid(&run.stdout.text);
    let _ = Command::new("/bin/kill").args(["-KILL", &holder.to_string()]).status();
    assert!(!run.timed_out);
    assert!(run.success());
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
}

#[test]
fn a_quick_successful_child_is_collected_in_full() {
    let (run, _) = sh("echo out; echo err >&2", &limits(5_000));
    assert!(!run.timed_out);
    assert_eq!(run.stdout.text, "out\n");
    assert_eq!(run.stderr.text, "err\n");
    assert_eq!(run.exit_label(), "0");
}

#[test]
fn an_ordinary_timeout_leaves_the_stuck_and_unverified_counters_alone() {
    use thm_core::runner::{stuck_children, unverified_group_skips};
    let (stuck, skips) = (stuck_children(), unverified_group_skips());
    let (run, _) = sh("sleep 30 & echo $!; sleep 30", &limits(300));
    assert!(run.timed_out);
    assert!(eventually_dead(first_pid(&run.stdout.text)));
    assert_eq!((stuck_children(), unverified_group_skips()), (stuck, skips));
}
