//! Developer CLI mirroring the reference `server-status` backend entry point.

use std::process::ExitCode;

use serde::Serialize;
use thm_core::{collect_snapshot, collect_tailnet_snapshot};

fn usage() -> &'static str {
    "Usage: thm-probe <status|tailnet> [--host <ssh-host>] [--compact]

Collect host, Docker/Podman, KVM/libvirt, and Proxmox VE metrics from a remote
server over one read-only SSH round trip, or discover every node from the local
Tailscale network. Nothing is installed or written on any node.

--host is required for status and rejected for tailnet."
}

fn print_json<T: Serialize>(value: &T, compact: bool) -> ExitCode {
    let text = if compact { serde_json::to_string(value) } else { serde_json::to_string_pretty(value) };
    match text {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("could not serialize snapshot: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut command = "status";
    let mut ssh_host = String::new();
    let mut compact = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "status" => command = "status",
            "tailnet" => command = "tailnet",
            "help" | "--help" | "-h" => command = "help",
            "--compact" => compact = true,
            "--host" => {
                let Some(value) = args.get(index + 1).filter(|v| !v.is_empty()) else {
                    eprintln!("--host requires an ssh host alias");
                    return ExitCode::from(2);
                };
                ssh_host = value.clone();
                index += 1;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                eprintln!("{}", usage());
                return ExitCode::from(2);
            }
        }
        index += 1;
    }

    match command {
        "help" => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        "tailnet" if !ssh_host.is_empty() => {
            eprintln!("--host is only valid with status");
            ExitCode::from(2)
        }
        "tailnet" => print_json(&collect_tailnet_snapshot(), compact),
        _ if ssh_host.is_empty() => {
            eprintln!("--host is required");
            eprintln!("{}", usage());
            ExitCode::from(2)
        }
        _ => print_json(&collect_snapshot(&ssh_host), compact),
    }
}
