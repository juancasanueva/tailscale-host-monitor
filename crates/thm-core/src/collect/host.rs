//! Host vitals: load, memory, CPU ticks, OS/kernel/temperature, failed
//! units, network counters, and storage pools.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::js;
use crate::model::{DiskMetrics, HostMetrics};

use super::sections::Sections;
use super::{MAX_DISKS, MAX_FAILED_UNITS};

/// "142.3MiB" -> bytes. Accepts B, kB/KiB through PB/PiB (case-insensitive).
pub fn parse_size(value: &str) -> Option<u64> {
    let text = value.trim();
    let digits_end = text
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.'))
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    if digits_end == 0 {
        return None;
    }
    let (number, rest) = text.split_at(digits_end);
    let unit = rest.trim_start().to_ascii_lowercase();
    let factor: f64 = match unit.as_str() {
        "b" => 1.0,
        "kb" => 1e3,
        "kib" => 1024.0,
        "mb" => 1e6,
        "mib" => 1024f64.powi(2),
        "gb" => 1e9,
        "gib" => 1024f64.powi(3),
        "tb" => 1e12,
        "tib" => 1024f64.powi(4),
        "pb" => 1e15,
        "pib" => 1024f64.powi(5),
        _ => return None,
    };
    let n = js::number_str(number);
    n.is_finite().then(|| js::round(n * factor) as u64)
}

/// One parsed `df` row before grouping.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskRow {
    pub source: String,
    pub fstype: String,
    pub mount: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub avail_bytes: u64,
}

const IGNORED_FSTYPES: [&str; 9] = [
    "efivarfs",
    "fuse.lxcfs",
    "autofs",
    "devpts",
    "squashfs",
    "iso9660",
    "tmpfs",
    "devtmpfs",
    "overlay",
];

const MAX_LOCAL_DISK_BYTES: f64 = 50.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0; // 50 TiB

/// df rows are `source fstype target size used avail`. Parsed from both ends
/// so a mount point containing spaces stays intact.
pub fn parse_disk_rows<S: AsRef<str>>(lines: &[S]) -> Vec<DiskRow> {
    let mut rows = Vec::new();
    for line in lines {
        let parts = js::split_ws(line.as_ref());
        if parts.len() < 6 {
            continue;
        }
        let n = parts.len();
        let total = js::number_str(parts[n - 3]);
        let used = js::number_str(parts[n - 2]);
        let avail = js::number_str(parts[n - 1]);
        if !total.is_finite() || !used.is_finite() || !avail.is_finite() {
            continue;
        }

        let source = parts[0];
        let fstype = parts[1];
        let mount = parts[2..n - 3].join(" ");
        if !mount.starts_with('/') {
            continue;
        }

        // Pseudo filesystems (cloud object-store mounts report hundreds of TB,
        // efivarfs and Proxmox /etc/pve are not user storage).
        if total <= 0.0 || total >= MAX_LOCAL_DISK_BYTES {
            continue;
        }
        let fstype_lower = fstype.to_lowercase();
        if IGNORED_FSTYPES.contains(&fstype_lower.as_str()) {
            continue;
        }
        if source == "/dev/fuse" && fstype_lower == "fuse" {
            continue;
        }
        if ["/sys/", "/proc/", "/dev/", "/run/"].iter().any(|p| mount.starts_with(p)) || mount == "/etc/pve" {
            continue;
        }

        rows.push(DiskRow {
            source: source.to_owned(),
            fstype: fstype.to_owned(),
            mount,
            total_bytes: total as u64,
            used_bytes: used as u64,
            avail_bytes: avail as u64,
        });
    }
    rows
}

fn mount_depth(mount: &str) -> usize {
    mount.split('/').filter(|s| !s.is_empty()).count()
}

/// Prefer `/`, then the shallowest path, so a group's primary mount is stable.
fn compare_mount_priority(a: &DiskRow, b: &DiskRow) -> Ordering {
    let a_root = a.mount == "/";
    let b_root = b.mount == "/";
    b_root
        .cmp(&a_root)
        .then_with(|| mount_depth(&a.mount).cmp(&mount_depth(&b.mount)))
        .then_with(|| js::js_len(&a.mount).cmp(&js::js_len(&b.mount)))
        .then_with(|| js::locale_compare(&a.mount, &b.mount))
}

fn disk_group_key(row: &DiskRow) -> String {
    if row.source.is_empty() || row.source == "-" {
        return format!("mount:{}", row.mount);
    }
    // ZFS datasets on one pool share one allocation pool like btrfs subvolumes.
    if row.fstype.to_lowercase() == "zfs" {
        let pool = row.source.split('/').next().unwrap_or("");
        if !pool.is_empty() {
            return format!("zfs:{pool}");
        }
    }
    row.source.clone()
}

fn fullness(row: &DiskRow) -> f64 {
    if row.total_bytes > 0 { row.used_bytes as f64 / row.total_bytes as f64 } else { 0.0 }
}

/// Group btrfs subvolumes, ZFS datasets, and bind mounts that share one pool
/// so a shared pool counts once; report its fullest member.
pub fn group_disks_by_source(rows: &[DiskRow]) -> Vec<DiskMetrics> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<&DiskRow>> = HashMap::new();
    for row in rows {
        let key = disk_group_key(row);
        groups
            .entry(key.clone())
            .or_insert_with(|| {
                order.push(key);
                Vec::new()
            })
            .push(row);
    }

    let mut disks: Vec<DiskMetrics> = order
        .iter()
        .map(|key| {
            let group = &groups[key];
            let mut by_priority = group.clone();
            by_priority.sort_by(|a, b| compare_mount_priority(a, b));
            let primary = by_priority[0];
            let fullest = group[1..].iter().fold(group[0], |worst, row| {
                let (worst_frac, row_frac) = (fullness(worst), fullness(row));
                if row_frac != worst_frac {
                    if row_frac > worst_frac { row } else { worst }
                } else if row.used_bytes > worst.used_bytes {
                    row
                } else {
                    worst
                }
            });
            let mut shared: Vec<String> = group
                .iter()
                .map(|row| row.mount.clone())
                .filter(|mount| *mount != primary.mount)
                .collect();
            shared.sort();
            DiskMetrics {
                mount: primary.mount.clone(),
                total_bytes: fullest.total_bytes,
                used_bytes: fullest.used_bytes,
                avail_bytes: fullest.avail_bytes,
                source: Some(primary.source.clone()),
                fstype: Some(primary.fstype.clone()),
                shared_mounts: Some(shared),
            }
        })
        .collect();
    disks.sort_by(|a, b| js::locale_compare(&a.mount, &b.mount));
    disks
}

struct Memory {
    total: u64,
    used: u64,
    available: u64,
    swap_total: u64,
    swap_used: u64,
}

fn meminfo_entry(line: &str) -> Option<(&str, f64)> {
    let (key, rest) = line.split_once(':')?;
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '(' | ')')) {
        return None;
    }
    let value = rest.trim_start();
    if value.len() == rest.len() {
        return None; // the regex requires at least one whitespace after ':'
    }
    let digits: &str = &value[..value.bytes().take_while(u8::is_ascii_digit).count()];
    if digits.is_empty() {
        return None;
    }
    Some((key, js::number_str(digits)))
}

fn parse_meminfo(lines: &[String]) -> Option<Memory> {
    if lines.is_empty() {
        return None;
    }
    let kib: HashMap<&str, f64> = lines.iter().filter_map(|l| meminfo_entry(l)).collect();
    let total_kib = *kib.get("MemTotal")?;
    if total_kib <= 0.0 {
        return None;
    }
    let get = |k: &str| kib.get(k).copied().unwrap_or(0.0);
    let avail_kib = kib
        .get("MemAvailable")
        .copied()
        .unwrap_or_else(|| get("MemFree") + get("Buffers") + get("Cached") + get("SReclaimable"));
    let swap_total_kib = get("SwapTotal");
    let swap_free_kib = kib.get("SwapFree").copied().unwrap_or(swap_total_kib);

    let total = total_kib * 1024.0;
    let available = total.min((avail_kib * 1024.0).max(0.0));
    Some(Memory {
        total: total as u64,
        used: (total - available).max(0.0) as u64,
        available: available as u64,
        swap_total: (swap_total_kib * 1024.0) as u64,
        swap_used: ((swap_total_kib - swap_free_kib) * 1024.0).max(0.0) as u64,
    })
}

fn parse_cpu_stat(lines: &[String]) -> Option<(u64, u64)> {
    let first = lines.first().map(|l| l.trim()).unwrap_or("");
    let rest = first.strip_prefix("cpu ")?;
    let nums: Vec<f64> = js::split_ws(rest)
        .into_iter()
        .map(js::number_str)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let total: f64 = nums.iter().sum();
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0.0);
    (total > 0.0).then_some((total as u64, idle as u64))
}

#[derive(Default)]
struct SysInfo {
    os_name: Option<String>,
    kernel: Option<String>,
    cpu_temp_c: Option<f64>,
    failed_units: Vec<String>,
}

fn parse_sys_section(lines: &[String]) -> SysInfo {
    let mut sys = SysInfo::default();
    let mut seen = HashSet::new();
    for line in lines {
        if let Some(v) = line.strip_prefix("OS=") {
            let v = v.trim();
            if !v.is_empty() {
                sys.os_name = Some(v.to_owned());
            }
        } else if let Some(v) = line.strip_prefix("KERNEL=") {
            let v = v.trim();
            if !v.is_empty() {
                sys.kernel = Some(v.to_owned());
            }
        } else if let Some(raw) = line.strip_prefix("TEMP=") {
            let raw = raw.trim();
            if !raw.is_empty() {
                let milli = js::number_str(raw);
                if milli.is_finite() {
                    let c = if milli > 1000.0 { milli / 1000.0 } else { milli };
                    if c > -20.0 && c < 150.0 {
                        sys.cpu_temp_c = Some(js::round1(c));
                    }
                }
            }
        } else if let Some(unit) = line.strip_prefix("FAILED=") {
            let unit = unit.trim();
            if !unit.is_empty() && !seen.contains(unit) && sys.failed_units.len() < MAX_FAILED_UNITS {
                seen.insert(unit.to_owned());
                sys.failed_units.push(unit.to_owned());
            }
        }
    }
    sys
}

/// Interfaces excluded from host traffic totals (loopback, bridges, guests).
pub fn is_virtual_net_iface(iface: &str) -> bool {
    const PREFIXES: [&str; 11] =
        ["br-", "veth", "virbr", "vnet", "tap", "fwbr", "fwpr", "fwln", "cni", "flannel", "cali"];
    iface == "lo" || iface == "docker0" || iface == "podman0" || PREFIXES.iter().any(|p| iface.starts_with(p))
}

fn parse_net(lines: &[String]) -> (u64, u64) {
    let (mut rx, mut tx) = (0.0, 0.0);
    for line in lines {
        // Split on the first colon so counters touching it never shift columns.
        let Some((iface, rest)) = line.split_once(':') else { continue };
        let iface = iface.trim();
        if iface.is_empty() || is_virtual_net_iface(iface) {
            continue;
        }
        let counters = js::split_ws(rest);
        if counters.len() < 9 {
            continue;
        }
        rx += js::or_zero(js::number_str(counters[0]));
        tx += js::or_zero(js::number_str(counters[8]));
    }
    (rx as u64, tx as u64)
}

fn column(parts: &[&str], index: usize) -> f64 {
    parts.get(index).map(|p| js::or_zero(js::number_str(p))).unwrap_or(0.0)
}

/// Host metrics from the HOST, STAT, SYS, MEMINFO, MEM, DISK, and NET sections.
pub fn parse_host(sections: &Sections) -> Option<HostMetrics> {
    let host_lines = sections.get("HOST");
    if host_lines.len() < 4 {
        return None;
    }
    let (hostname, cpu_raw, load_raw, uptime_raw) = (&host_lines[0], &host_lines[1], &host_lines[2], &host_lines[3]);
    let load = js::split_ws(load_raw);

    let mem_lines = sections.get("MEM");
    let mem_row = js::split_ws(mem_lines.first().map(String::as_str).unwrap_or(""));
    let swap_row = js::split_ws(mem_lines.get(1).map(String::as_str).unwrap_or(""));
    let memory = parse_meminfo(sections.get("MEMINFO")).unwrap_or_else(|| Memory {
        total: column(&mem_row, 1) as u64,
        used: column(&mem_row, 2) as u64,
        available: column(&mem_row, 6) as u64,
        swap_total: column(&swap_row, 1) as u64,
        swap_used: column(&swap_row, 2) as u64,
    });

    // Cap after grouping: grouping decides how many disks there really are.
    let mut disks = group_disks_by_source(&parse_disk_rows(sections.get("DISK")));
    disks.truncate(MAX_DISKS);

    let (net_rx_bytes, net_tx_bytes) = parse_net(sections.get("NET"));
    let stat = parse_cpu_stat(sections.get("STAT"));
    let sys = parse_sys_section(sections.get("SYS"));
    let cpu_count = js::number_str(cpu_raw);
    let uptime = js::or_zero(js::round(js::number_str(js::split_ws(uptime_raw)[0])));

    Some(HostMetrics {
        hostname: hostname.trim().to_owned(),
        cpu_count: if cpu_count.is_nan() || cpu_count == 0.0 { 1 } else { cpu_count as u32 },
        load1: column(&load, 0),
        load5: column(&load, 1),
        load15: column(&load, 2),
        uptime_seconds: uptime as u64,
        mem_total_bytes: memory.total,
        mem_used_bytes: memory.used,
        mem_available_bytes: memory.available,
        swap_total_bytes: memory.swap_total,
        swap_used_bytes: memory.swap_used,
        disks,
        net_rx_bytes,
        net_tx_bytes,
        cpu_ticks_total: stat.map(|s| s.0),
        cpu_ticks_idle: stat.map(|s| s.1),
        os_name: sys.os_name,
        kernel: sys.kernel,
        cpu_temp_c: sys.cpu_temp_c,
        failed_units: (!sys.failed_units.is_empty()).then_some(sys.failed_units),
    })
}
