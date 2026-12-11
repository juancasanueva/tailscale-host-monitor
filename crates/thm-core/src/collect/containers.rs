//! Workloads: Docker, Podman, KVM/libvirt, and Proxmox `qm` / `pct` guests.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::js;
use crate::model::{ContainerMetrics, ContainerRuntime};

use super::host::parse_size;
use super::sections::Sections;
use super::MAX_CONTAINERS;

/// Parse one JSON document per line, tolerating stray non-JSON output.
fn parse_json_lines(lines: &[String]) -> Vec<Value> {
    lines.iter().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

fn blank(name: String, runtime: ContainerRuntime, image: String, status: String, state: String) -> ContainerMetrics {
    ContainerMetrics {
        name,
        runtime: Some(runtime),
        image,
        status,
        state,
        health: "none".to_owned(),
        restarts: 0,
        started_at: String::new(),
        oom_killed: false,
        cpu_percent: None,
        mem_usage_bytes: None,
        mem_limit_bytes: None,
        mem_percent: None,
        net_io: String::new(),
        block_io: String::new(),
        pids: None,
        vcpus: None,
    }
}

fn finite(n: f64) -> Option<f64> {
    n.is_finite().then_some(n)
}

fn percent_of(usage: Option<f64>, limit: Option<f64>) -> Option<f64> {
    match (usage, limit) {
        (Some(u), Some(l)) if l > 0.0 => Some(js::round(u / l * 1000.0) / 10.0),
        _ => None,
    }
}

fn ps_name(row: &Value) -> String {
    match js::get(row, "Names") {
        Some(Value::Array(names)) => js::string_or(names.first(), ""),
        other => js::string_or(other, ""),
    }
}

fn percent_text(value: &Value) -> f64 {
    js::number_str(&js::string(value).replacen('%', "", 1))
}

fn cpu_percent_from_stats(stat: Option<&Value>) -> Option<f64> {
    let stat = stat?;
    if js::present(js::get(stat, "CPUPerc")) {
        return finite(percent_text(js::get(stat, "CPUPerc")?));
    }
    if js::present(js::get(stat, "CPU")) {
        return finite(js::number(js::get(stat, "CPU"))).map(js::round1);
    }
    None
}

fn mem_from_stats(stat: Option<&Value>) -> (Option<f64>, Option<f64>, Option<f64>) {
    let Some(stat) = stat else { return (None, None, None) };
    let (usage, limit) = match js::get(stat, "MemUsage") {
        Some(Value::Number(n)) => (
            n.as_f64(),
            match js::get(stat, "MemLimit") {
                Some(Value::Number(l)) => l.as_f64(),
                _ => None,
            },
        ),
        other => {
            let text = js::string_or(other, "");
            let parts: Vec<&str> = text.split('/').collect();
            if parts.len() == 2 {
                (parse_size(parts[0]).map(|v| v as f64), parse_size(parts[1]).map(|v| v as f64))
            } else {
                (None, None)
            }
        }
    };

    let mut percent = None;
    if let Some(perc) = js::get(stat, "MemPerc").filter(|v| js::present(Some(v))) {
        percent = finite(percent_text(perc)).map(js::round1);
    }
    if percent.is_none() {
        percent = percent_of(usage, limit);
    }
    (usage, limit, percent)
}

fn to_bytes(n: Option<f64>) -> Option<u64> {
    n.filter(|v| v.is_finite()).map(|v| v as u64)
}

fn parse_engine(sections: &Sections, prefix: &str, runtime: ContainerRuntime) -> Vec<ContainerMetrics> {
    let ps = parse_json_lines(sections.get(&format!("{prefix}_PS")));
    let stats = parse_json_lines(sections.get(&format!("{prefix}_STATS")));
    let inspect = parse_json_lines(sections.get(&format!("{prefix}_INSPECT")));

    let stats_by_name: HashMap<String, &Value> =
        stats.iter().map(|row| (js::string_or(js::get(row, "Name"), ""), row)).collect();
    let inspect_by_name: HashMap<String, &Value> = inspect
        .iter()
        .map(|row| {
            let name = js::string_or(js::get(row, "Name"), "");
            (name.strip_prefix('/').map(str::to_owned).unwrap_or(name), row)
        })
        .collect();

    ps.iter()
        .map(|row| {
            let name = ps_name(row);
            let stat = stats_by_name.get(&name).copied();
            let info = inspect_by_name.get(&name).copied();
            let info_field = |key: &str| info.and_then(|i| js::get(i, key));
            let stat_field = |key: &str| stat.and_then(|s| js::get(s, key));
            let (usage, limit, percent) = mem_from_stats(stat);
            let restarts = match info_field("Restarts") {
                None | Some(Value::Null) => 0.0,
                some => js::number(some),
            };
            let pids = js::present(stat_field("PIDs"))
                .then(|| js::number(stat_field("PIDs")))
                .filter(|n| n.is_finite())
                .map(|n| n as u64);

            ContainerMetrics {
                image: js::string_or(js::get(row, "Image"), ""),
                status: js::first_truthy(&[js::get(row, "Status"), js::get(row, "State")], ""),
                state: js::first_truthy(&[info_field("Status"), js::get(row, "State")], ""),
                health: js::string_or(info_field("Health"), "none"),
                restarts: restarts as u32,
                started_at: js::string_or(info_field("StartedAt"), ""),
                oom_killed: js::truthy(info_field("OOM")),
                cpu_percent: cpu_percent_from_stats(stat),
                mem_usage_bytes: to_bytes(usage),
                mem_limit_bytes: to_bytes(limit),
                mem_percent: percent,
                net_io: js::string_or(stat_field("NetIO"), ""),
                block_io: js::string_or(stat_field("BlockIO"), ""),
                pids,
                vcpus: None,
                ..blank(name, runtime, String::new(), String::new(), String::new())
            }
        })
        .collect()
}

fn kvm_state(raw: &str) -> String {
    let state = raw.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    match state.as_str() {
        "1" | "running" | "2" | "blocked" => "running".to_owned(),
        "3" | "paused" | "7" | "pmsuspended" => "paused".to_owned(),
        "4" | "shutdown" | "5" | "shut off" | "shutoff" => "exited".to_owned(),
        "6" | "crashed" | "dying" => "dead".to_owned(),
        "" => "unknown".to_owned(),
        _ => state,
    }
}

fn kvm_status_description(raw_state: &str, normalized: &str) -> String {
    match raw_state {
        "1" => "running",
        "2" => "blocked",
        "3" => "paused",
        "4" => "shutdown",
        "5" => "shut off",
        "6" => "crashed",
        "7" => "pmsuspended",
        "" => normalized,
        other => other,
    }
    .to_owned()
}

fn kvm_image(uri: &str) -> String {
    if uri.is_empty() { "kvm".to_owned() } else { format!("kvm {uri}") }
}

#[derive(Default)]
struct Domain {
    name: String,
    state: Option<String>,
    cpus: Option<f64>,
    used_kib: Option<f64>,
    max_kib: Option<f64>,
}

/// `Domain: 'name'` / `Domain: name` from `virsh domstats`.
fn domain_name(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("Domain:")?.trim_start();
    let rest = rest.strip_prefix(['\'', '"']).unwrap_or(rest);
    let end = rest.find(['\'', '"']).unwrap_or(rest.len());
    let (name, tail) = rest.split_at(end);
    (!name.is_empty() && (tail.is_empty() || tail == "'" || tail == "\"")).then_some(name)
}

fn kvm_row(name: String, uri: &str, raw_state: &str, status: String, used_kib: Option<f64>, max_kib: Option<f64>) -> ContainerMetrics {
    let usage = used_kib.filter(|n| n.is_finite()).map(|n| js::round(n * 1024.0));
    let limit = max_kib.filter(|n| n.is_finite()).map(|n| js::round(n * 1024.0));
    ContainerMetrics {
        mem_usage_bytes: to_bytes(usage),
        mem_limit_bytes: to_bytes(limit),
        mem_percent: percent_of(usage, limit),
        ..blank(name, ContainerRuntime::Kvm, kvm_image(uri), status, kvm_state(raw_state))
    }
}

fn flush_domain(domain: Option<Domain>, uri: &str, seen: &mut HashSet<String>, rows: &mut Vec<ContainerMetrics>) {
    let Some(domain) = domain else { return };
    let name = domain.name.trim().to_owned();
    if name.is_empty() || !seen.insert(name.to_lowercase()) {
        return;
    }
    let raw_state = domain.state.unwrap_or_default();
    let status = kvm_status_description(&raw_state, &kvm_state(&raw_state));
    let mut row = kvm_row(name, uri, &raw_state, status, domain.used_kib, domain.max_kib);
    row.vcpus = domain.cpus.map(|n| n as u32);
    rows.push(row);
}

fn parse_kvm(sections: &Sections) -> Vec<ContainerMetrics> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let mut current_uri = String::new();
    let mut current: Option<Domain> = None;

    for raw_line in sections.get("KVM") {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if line.starts_with('{') {
            let Ok(row) = serde_json::from_str::<Value>(line) else { continue };
            let name = js::string_or(js::get(&row, "Name"), "").trim().to_owned();
            if name.is_empty() || !seen.insert(name.to_lowercase()) {
                continue;
            }
            let uri = js::string_or(js::get(&row, "Uri"), "");
            let raw_state = js::string_or(js::get(&row, "State"), "");
            let state = kvm_state(&raw_state);
            let status = if raw_state.is_empty() { state } else { raw_state.clone() };
            let cpus = js::number(js::get(&row, "Cpus"));
            let mut out = kvm_row(
                name,
                &uri,
                &raw_state,
                status,
                Some(js::number(js::get(&row, "UsedMemKib"))),
                Some(js::number(js::get(&row, "MaxMemKib"))),
            );
            out.vcpus = (cpus.is_finite() && cpus > 0.0).then_some(cpus as u32);
            rows.push(out);
            continue;
        }

        if let Some(uri) = line.strip_prefix("URI:") {
            current_uri = uri.trim().to_owned();
            continue;
        }

        if let Some(name) = domain_name(line) {
            flush_domain(current.take(), &current_uri, &mut seen, &mut rows);
            current = Some(Domain { name: name.trim().to_owned(), ..Domain::default() });
            continue;
        }

        let Some(domain) = current.as_mut() else { continue };
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        let n = finite(js::number_str(value));
        match key {
            "state.state" => domain.state = Some(value.to_owned()),
            "balloon.current" if n.is_some() => domain.used_kib = n,
            "balloon.maximum" if n.is_some() => domain.max_kib = n,
            "vcpu.current" if n.is_some() => domain.cpus = n,
            _ => {}
        }
    }

    flush_domain(current.take(), &current_uri, &mut seen, &mut rows);
    rows
}

fn normalize_proxmox_state(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    match s.as_str() {
        "running" => "running".to_owned(),
        "paused" | "suspended" => "paused".to_owned(),
        "stopped" => "exited".to_owned(),
        "" => "unknown".to_owned(),
        _ => s,
    }
}

fn is_vmid(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn parse_proxmox_qm(sections: &Sections) -> Vec<ContainerMetrics> {
    let mut rows = Vec::new();
    for raw_line in sections.get("PVE_QM") {
        let parts = js::split_ws(raw_line);
        if parts.len() < 4 || !is_vmid(parts[0]) {
            continue;
        }
        let (vmid, name, raw_status) = (parts[0], parts[1], parts[2]);
        let mem_mib = js::number_str(parts[3]);
        let pid = if parts.len() >= 6 { js::number_str(parts[5]) } else { 0.0 };
        let mut row = blank(
            name.to_owned(),
            ContainerRuntime::Pve,
            format!("pve vmid {vmid}"),
            raw_status.to_owned(),
            normalize_proxmox_state(raw_status),
        );
        row.mem_limit_bytes =
            (mem_mib.is_finite() && mem_mib > 0.0).then(|| js::round(mem_mib * 1024.0 * 1024.0) as u64);
        row.pids = (pid.is_finite() && pid > 0.0).then_some(pid as u64);
        rows.push(row);
    }
    rows
}

fn parse_proxmox_pct(sections: &Sections) -> Vec<ContainerMetrics> {
    let mut rows = Vec::new();
    for raw_line in sections.get("PVE_PCT") {
        let parts = js::split_ws(raw_line);
        if parts.len() < 3 || !is_vmid(parts[0]) {
            continue;
        }
        let (vmid, raw_status) = (parts[0], parts[1]);
        // Lock column is empty for unlocked LXCs (3 tokens) or populated (4 tokens).
        let lock = if parts.len() >= 4 { parts[2] } else { "" };
        let name = parts[parts.len() - 1];
        let status = if lock.is_empty() { raw_status.to_owned() } else { format!("{raw_status} ({lock})") };
        rows.push(blank(
            name.to_owned(),
            ContainerRuntime::Lxc,
            format!("lxc vmid {vmid}"),
            status,
            normalize_proxmox_state(raw_status),
        ));
    }
    rows
}

/// All workloads in reference order (Docker, Podman, LXC, KVM, QEMU VMs),
/// capped at [`MAX_CONTAINERS`].
pub fn parse_containers(sections: &Sections) -> Vec<ContainerMetrics> {
    let mut all = parse_engine(sections, "DOCKER", ContainerRuntime::Docker);
    all.extend(parse_engine(sections, "PODMAN", ContainerRuntime::Podman));
    all.extend(parse_proxmox_pct(sections));
    all.extend(parse_kvm(sections));
    all.extend(parse_proxmox_qm(sections));
    all.truncate(MAX_CONTAINERS);
    all
}
