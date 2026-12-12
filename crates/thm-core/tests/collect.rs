//! Port of the backend parsing/grouping tests in the reference
//! `tests/collect.test.ts` (fixtures kept verbatim).

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::RwLock;
use std::thread;
use std::time::{Duration, Instant};

use thm_core::collect::{
    collect_snapshot_with_limits, group_disks_by_source, parse_containers, parse_disk_rows, parse_host, run_ssh_with_limits,
    parse_size, split_sections, remote_command, ssh_command_for_host, Sections, MAX_DISKS, MAX_FAILED_UNITS, REMOTE_SCRIPT,
};
use thm_core::runner::{run_bounded_with, RunLimits};
use thm_core::{ContainerMetrics, ContainerRuntime, HostMetrics, ServerSnapshot};

const SAMPLE: &str = r#"@@HOST@@
demo-app-01
4
0.35 0.20 0.19 1/523 12345
563122.33 2100000.00
@@MEM@@
Mem:      7789748224  2670592000   245760000    41943040  4873356224  5119148032
Swap:     2147479552   536870912  1610608640
@@DISK@@
/dev/vda1 ext4 /               126692061184  21474836480 100086840320
efivarfs efivarfs /sys/firmware/efi/efivars 262144 212992 49152
/dev/vdb1 ext4 /lhcos-data  281474976710656            0 281474976710656
@@NET@@
    lo: 8000000    100    0    0    0     0          0         0  8000000    100    0    0    0     0       0          0
  eth0: 18579456000 200000    0    0    0     0          0         0 1073741824 150000    0    0    0     0       0          0
tailscale0: 52428800   9000    0    0    0     0          0         0 31457280   8000    0    0    0     0       0          0
docker0: 999999999   500    0    0    0     0          0         0 999999999   500    0    0    0     0       0          0
@@DOCKER_PS@@
{"Names":"web-1","Image":"example/web:sha-abc","Status":"Up 6 days (healthy)","State":"running"}
{"Names":"redis-1","Image":"redis:8.10-alpine","Status":"Up 6 days (healthy)","State":"running"}
@@DOCKER_STATS@@
{"Name":"web-1","CPUPerc":"9.39%","MemUsage":"1.254GiB / 4GiB","MemPerc":"31.34%","NetIO":"1.2GB / 300MB","BlockIO":"10MB / 5MB","PIDs":"58"}
{"Name":"redis-1","CPUPerc":"0.20%","MemUsage":"4.2MiB / 512MiB","MemPerc":"0.82%","NetIO":"100MB / 90MB","BlockIO":"1MB / 0B","PIDs":"6"}
@@DOCKER_INSPECT@@
{"Name":"/web-1","Restarts":0,"StartedAt":"2026-08-13T02:00:00Z","Status":"running","OOM":false,"Health":"healthy"}
{"Name":"/redis-1","Restarts":2,"StartedAt":"2026-08-13T02:00:00Z","Status":"running","OOM":false,"Health":"healthy"}
@@END@@
"#;

const PODMAN_SAMPLE: &str = r#"@@HOST@@
omarchy
4
0.10 0.10 0.10 1/200 1
100 0
@@MEM@@
Mem:      1 1 1 1 1 1
Swap:     1 0 1
@@DISK@@
/dev/sda1 ext4 / 1 1 1
@@NET@@
    lo: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
@@PODMAN_PS@@
{"Names":["openclaw"],"Image":"ghcr.io/openclaw/openclaw:latest","Status":"","State":"running"}
{"Names":["hermes"],"Image":"docker.io/nousresearch/hermes-agent:latest","Status":"","State":"running"}
@@PODMAN_STATS@@
{"Name":"openclaw","CPU":1.95,"MemUsage":600338432,"MemLimit":4294967296,"MemPerc":13.97,"PIDs":13}
{"Name":"hermes","CPU":2.24,"MemUsage":440020992,"MemLimit":4294967296,"MemPerc":10.25,"PIDs":39}
@@PODMAN_INSPECT@@
{"Name":"openclaw","Restarts":0,"StartedAt":"2026-09-09T09:55:09Z","Status":"running","OOM":false,"Health":"none"}
{"Name":"hermes","Restarts":1,"StartedAt":"2026-09-09T09:55:10Z","Status":"running","OOM":false,"Health":"none"}
@@END@@
"#;

const BOTH_AND_KVM_SAMPLE: &str = r#"@@HOST@@
lab
2
0 0 0 1/1 1
1 0
@@MEM@@
Mem: 1 1 1 1 1 1
Swap: 1 0 1
@@DISK@@
/dev/sda1 ext4 / 1 1 1
@@NET@@
    lo: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
@@DOCKER_PS@@
{"Names":"web-1","Image":"example/web:1","Status":"Up","State":"running"}
@@DOCKER_STATS@@
{"Name":"web-1","CPUPerc":"1.00%","MemUsage":"10MiB / 100MiB","MemPerc":"10.00%","PIDs":"2"}
@@DOCKER_INSPECT@@
{"Name":"/web-1","Restarts":0,"StartedAt":"2026-09-09T00:00:00Z","Status":"running","OOM":false,"Health":"none"}
@@PODMAN_PS@@
{"Names":["openclaw"],"Image":"ghcr.io/openclaw/openclaw:latest","Status":"","State":"running"}
@@PODMAN_STATS@@
{"Name":"openclaw","CPU":1.5,"MemUsage":1000,"MemLimit":2000,"MemPerc":50,"PIDs":3}
@@PODMAN_INSPECT@@
{"Name":"openclaw","Restarts":0,"StartedAt":"2026-09-09T00:00:00Z","Status":"running","OOM":false,"Health":"none"}
@@KVM@@
{"Name":"win10","State":"running","Cpus":4,"MaxMemKib":8388608,"UsedMemKib":4194304,"Uri":"qemu:///system"}
{"Name":"debian","State":"shut off","Cpus":2,"MaxMemKib":2097152,"UsedMemKib":0,"Uri":"qemu:///session"}
@@END@@
"#;

const DOMSTATS_KVM_SAMPLE: &str = r#"@@HOST@@
lab
2
0 0 0 1/1 1
1 0
@@MEM@@
Mem: 1 1 1 1 1 1
Swap: 1 0 1
@@DISK@@
/dev/sda1 ext4 / 1 1 1
@@NET@@
    lo: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
@@KVM@@
URI: qemu:///system
Domain: 'win10'
  state.state=1
  state.reason=1
  balloon.current=4194304
  balloon.maximum=8388608
  vcpu.current=4
  vcpu.maximum=4
Domain: 'debian'
  state.state=5
  state.reason=2
  balloon.maximum=2097152
  vcpu.current=2
Domain: 'win10'
  state.state=1
  balloon.current=4194304
  balloon.maximum=8388608
@@END@@
"#;

fn host_of(raw: &str) -> HostMetrics {
    parse_host(&split_sections(raw)).expect("host metrics")
}

fn find<'a>(list: &'a [ContainerMetrics], name: &str) -> &'a ContainerMetrics {
    list.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no container {name}"))
}

fn runtime_names(list: &[ContainerMetrics]) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .map(|c| format!("{}:{}", c.runtime.map(ContainerRuntime::as_str).unwrap_or(""), c.name))
        .collect();
    out.sort();
    out
}

// --- SSH command construction ---

#[test]
fn terminates_ssh_options_before_the_host_supplied_by_discovery_or_settings() {
    assert_eq!(
        ssh_command_for_host("-oProxyCommand=touch /tmp/should-not-run"),
        vec![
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
            "-oProxyCommand=touch /tmp/should-not-run"
        ]
    );
}

#[test]
fn excludes_read_only_iso_mounts_from_disk_capacity_alerts() {
    assert!(REMOTE_SCRIPT.contains("-x iso9660"));
}

#[test]
fn collects_docker_and_podman_independently_and_lists_libvirt_domains() {
    for needle in [
        "sudo -n docker version",
        "sudo -n podman version",
        "dump_engine \"$DOCKER\" DOCKER",
        "dump_engine \"$PODMAN\" PODMAN",
        "grep -qi podman",
        "@@KVM@@",
        "domstats --state --balloon --vcpu",
        "qemu:///system",
        "qemu:///session",
    ] {
        assert!(REMOTE_SCRIPT.contains(needle), "missing {needle}");
    }
}

#[test]
fn remote_script_keeps_template_escapes_resolved() {
    assert!(REMOTE_SCRIPT.contains("echo \"@@\"${prefix}\"_PS@@\""));
    assert!(REMOTE_SCRIPT.contains("tr -d '\"'"));
    assert!(!REMOTE_SCRIPT.contains("\\$"));
    assert!(REMOTE_SCRIPT.starts_with("\n(set -o pipefail) 2>/dev/null && set -o pipefail\n"));
    assert!(REMOTE_SCRIPT.ends_with("echo \"@@END@@\"\n"));
}

// --- splitSections ---

#[test]
fn splits_marker_delimited_sections() {
    let sections = split_sections(SAMPLE);
    assert_eq!(
        sections.keys().collect::<Vec<_>>(),
        ["HOST", "MEM", "DISK", "NET", "DOCKER_PS", "DOCKER_STATS", "DOCKER_INSPECT"]
    );
    assert_eq!(sections.get("DOCKER_PS").len(), 2);
}

// --- parseHost ---

#[test]
fn reads_hostname_cpu_load_uptime() {
    let host = host_of(SAMPLE);
    assert_eq!(host.hostname, "demo-app-01");
    assert_eq!(host.cpu_count, 4);
    assert_eq!(host.load1, 0.35);
    assert_eq!(host.uptime_seconds, 563122);
}

#[test]
fn reads_memory_and_swap() {
    let host = host_of(SAMPLE);
    assert_eq!(host.mem_total_bytes, 7789748224);
    assert_eq!(host.mem_used_bytes, 2670592000);
    assert_eq!(host.mem_available_bytes, 5119148032);
    assert_eq!(host.swap_used_bytes, 536870912);
}

#[test]
fn keeps_real_disks_and_drops_pseudo_cos_mounts() {
    let host = host_of(SAMPLE);
    assert_eq!(host.disks.len(), 1);
    assert_eq!(host.disks[0].mount, "/");
}

#[test]
fn reports_df_source_and_type_alongside_each_disk() {
    let host = host_of(SAMPLE);
    assert_eq!(host.disks[0].source.as_deref(), Some("/dev/vda1"));
    assert_eq!(host.disks[0].fstype.as_deref(), Some("ext4"));
    assert_eq!(host.disks[0].shared_mounts, Some(vec![]));
}

#[test]
fn sums_physical_interfaces_only() {
    // lo, docker0 excluded; eth0 + tailscale0 included
    let host = host_of(SAMPLE);
    assert_eq!(host.net_rx_bytes, 18579456000 + 52428800);
    assert_eq!(host.net_tx_bytes, 1073741824 + 31457280);
}

// --- parseContainers ---

#[test]
fn joins_ps_stats_and_inspect_by_name() {
    let containers = parse_containers(&split_sections(SAMPLE));
    assert_eq!(containers.len(), 2);
    let web = find(&containers, "web-1");
    assert_eq!(web.health, "healthy");
    assert_eq!(web.cpu_percent, Some(9.39));
    assert_eq!(web.mem_usage_bytes, parse_size("1.254GiB"));
    assert_eq!(web.mem_limit_bytes, Some(4 * 1024u64.pow(3)));
    assert_eq!(web.mem_percent, Some(31.3));
    let redis = find(&containers, "redis-1");
    assert_eq!(redis.restarts, 2);
    assert_eq!(web.runtime, Some(ContainerRuntime::Docker));
}

#[test]
fn reads_array_names_and_numeric_stats_from_podman_format_json() {
    let containers = parse_containers(&split_sections(PODMAN_SAMPLE));
    assert_eq!(containers.len(), 2);
    let openclaw = find(&containers, "openclaw");
    assert_eq!(openclaw.state, "running");
    assert_eq!(openclaw.cpu_percent, Some(2.0));
    assert_eq!(openclaw.mem_usage_bytes, Some(600338432));
    assert_eq!(openclaw.mem_limit_bytes, Some(4294967296));
    assert_eq!(openclaw.mem_percent, Some(14.0));
    assert_eq!(openclaw.pids, Some(13));
    let hermes = find(&containers, "hermes");
    assert_eq!(hermes.restarts, 1);
    assert_eq!(hermes.cpu_percent, Some(2.2));
    assert_eq!(openclaw.runtime, Some(ContainerRuntime::Podman));
}

#[test]
fn keeps_docker_and_podman_rows_instead_of_picking_one_engine() {
    let containers = parse_containers(&split_sections(BOTH_AND_KVM_SAMPLE));
    assert_eq!(runtime_names(&containers), ["docker:web-1", "kvm:debian", "kvm:win10", "podman:openclaw"]);
}

#[test]
fn maps_libvirt_domains_onto_the_same_card_model() {
    let containers = parse_containers(&split_sections(BOTH_AND_KVM_SAMPLE));
    let win = find(&containers, "win10");
    assert_eq!(win.runtime, Some(ContainerRuntime::Kvm));
    assert_eq!(win.state, "running");
    assert_eq!(win.mem_usage_bytes, Some(4194304 * 1024));
    assert_eq!(win.mem_limit_bytes, Some(8388608 * 1024));
    assert_eq!(win.mem_percent, Some(50.0));
    let debian = find(&containers, "debian");
    assert_eq!(debian.state, "exited");
}

#[test]
fn parses_domain_stats_and_deduplicates_by_domain_name() {
    let containers = parse_containers(&split_sections(DOMSTATS_KVM_SAMPLE));
    assert_eq!(runtime_names(&containers), ["kvm:debian", "kvm:win10"]);
}

#[test]
fn maps_domstats_fields_onto_container_card_model() {
    let containers = parse_containers(&split_sections(DOMSTATS_KVM_SAMPLE));
    let win = find(&containers, "win10");
    assert_eq!(win.runtime, Some(ContainerRuntime::Kvm));
    assert_eq!(win.state, "running");
    assert_eq!(win.status, "running");
    assert_eq!(win.image, "kvm qemu:///system");
    assert_eq!(win.mem_usage_bytes, Some(4194304 * 1024));
    assert_eq!(win.mem_limit_bytes, Some(8388608 * 1024));
    assert_eq!(win.mem_percent, Some(50.0));
    let debian = find(&containers, "debian");
    assert_eq!(debian.runtime, Some(ContainerRuntime::Kvm));
    assert_eq!(debian.state, "exited");
    assert_eq!(debian.status, "shut off");
}

// --- parseSize ---

#[test]
fn parse_size_handles_binary_and_decimal_units() {
    assert_eq!(parse_size("512MiB"), Some(512 * 1024u64.pow(2)));
    assert_eq!(parse_size("1.5GB"), Some(1_500_000_000));
    assert_eq!(parse_size("bogus"), None);
}

// --- btrfs subvolume grouping ---

const BTRFS_DF: [&str; 5] = [
    "/dev/nvme0n1p2 btrfs / 500107862016 460099244032 40008617984",
    "/dev/nvme0n1p2 btrfs /home 500107862016 460099244032 40008617984",
    "/dev/nvme0n1p2 btrfs /var/log 500107862016 460099244032 40008617984",
    "/dev/nvme0n1p2 btrfs /.snapshots 500107862016 460099244032 40008617984",
    "/dev/nvme0n1p1 vfat /boot 1073741824 268435456 805306368",
];

#[test]
fn collapses_subvolumes_of_one_filesystem_into_a_single_disk() {
    assert_eq!(group_disks_by_source(&parse_disk_rows(&BTRFS_DF)).len(), 2);
}

#[test]
fn keeps_separate_partitions_of_the_same_physical_disk_apart() {
    let mut mounts: Vec<String> =
        group_disks_by_source(&parse_disk_rows(&BTRFS_DF)).into_iter().map(|d| d.mount).collect();
    mounts.sort();
    assert_eq!(mounts, ["/", "/boot"]);
}

#[test]
fn picks_the_shallowest_mount_as_the_groups_primary() {
    let disks = group_disks_by_source(&parse_disk_rows(&BTRFS_DF));
    let pool = disks.iter().find(|d| d.source.as_deref() == Some("/dev/nvme0n1p2")).unwrap();
    assert_eq!(pool.mount, "/");
    assert_eq!(pool.fstype.as_deref(), Some("btrfs"));
    assert_eq!(pool.shared_mounts, Some(vec!["/.snapshots".into(), "/home".into(), "/var/log".into()]));
}

#[test]
fn raises_one_warning_not_four_for_a_filesystem_near_capacity() {
    let disks = group_disks_by_source(&parse_disk_rows(&BTRFS_DF));
    let failing = disks.iter().filter(|d| d.used_bytes as f64 / d.total_bytes as f64 >= 0.8).count();
    assert_eq!(failing, 1);
}

#[test]
fn reports_the_fullest_member_so_quotas_cannot_hide_a_full_subvolume() {
    let quota = group_disks_by_source(&parse_disk_rows(&[
        "/dev/nvme0n1p2 btrfs / 1000 100 900",
        "/dev/nvme0n1p2 btrfs /home 1000 950 50",
    ]));
    assert_eq!(quota.len(), 1);
    assert_eq!(quota[0].mount, "/");
    assert_eq!(quota[0].used_bytes, 950);
}

#[test]
fn does_not_group_filesystems_df_cannot_name() {
    let unnamed = group_disks_by_source(&parse_disk_rows(&["- fuse /mnt/a 1000 100 900", "- fuse /mnt/b 2000 200 1800"]));
    assert_eq!(unnamed.len(), 2);
}

#[test]
fn keeps_mount_points_containing_spaces_intact() {
    let rows = parse_disk_rows(&["/dev/sdb1 ext4 /mnt/my backup drive 1000 100 900"]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mount, "/mnt/my backup drive");
    assert_eq!(rows[0].used_bytes, 100);
}

#[test]
fn asks_df_for_the_source_and_type_columns() {
    assert!(REMOTE_SCRIPT.contains("--output=source,fstype,target,size,used,avail"));
}

// --- bounded collection ---

#[test]
fn caps_container_rows_before_they_reach_the_panel() {
    let lines: Vec<String> =
        (0..300).map(|i| format!(r#"{{"Names":"c{i}","Image":"img","Status":"Up","State":"running"}}"#)).collect();
    let sections: Sections =
        [("DOCKER_PS", lines), ("DOCKER_STATS", vec![]), ("DOCKER_INSPECT", vec![])].into_iter().collect();
    assert_eq!(parse_containers(&sections).len(), 256);
}

// --- v1.0 backend upgrades and bug fixes ---

#[test]
fn parses_proc_net_dev_rows_where_huge_byte_counters_touch_the_colon() {
    let raw = r#"@@HOST@@
big-traffic
4
0.10 0.10 0.10 1/100 1
1000 0
@@MEM@@
Mem: 1000 500 500 0 0 500
Swap: 0 0 0
@@DISK@@
/dev/sda1 ext4 / 10000 1000 9000
@@NET@@
  eth0:1857945600000 200000 0 0 0 0 0 0 987654321012 150000 0 0 0 0 0 0
  virbr0:999999 10 0 0 0 0 0 0 888888 10 0 0 0 0 0 0
  tap105i0:777777 10 0 0 0 0 0 0 666666 10 0 0 0 0 0 0
  fwbr105i0:555555 10 0 0 0 0 0 0 444444 10 0 0 0 0 0 0
@@END@@
"#;
    let host = host_of(raw);
    assert_eq!(host.net_rx_bytes, 1857945600000);
    assert_eq!(host.net_tx_bytes, 987654321012);
}

#[test]
fn groups_zfs_datasets_on_the_same_pool_and_reports_the_fullest_dataset() {
    let disks = group_disks_by_source(&parse_disk_rows(&[
        "vault zfs /vault 4146790924288 131072 4146790793216",
        "vault/archive zfs /vault/archive 4312147222528 165356429312 4146790793216",
        "vault/pbs zfs /vault/pbs 6673305632768 2526514839552 4146790793216",
        "vault/weights zfs /vault/weights 4765266198528 618475405312 4146790793216",
        "/dev/fuse fuse /etc/pve 134217728 32768 134184960",
        "/dev/nvme0n1p2 ext4 / 52613349376 10000000000 42613349376",
    ]));
    assert_eq!(disks.iter().map(|d| d.mount.as_str()).collect::<Vec<_>>(), ["/", "/vault"]);
    let zpool = disks.iter().find(|d| d.mount == "/vault").unwrap();
    assert_eq!(zpool.fstype.as_deref(), Some("zfs"));
    assert_eq!(
        zpool.shared_mounts,
        Some(vec!["/vault/archive".into(), "/vault/pbs".into(), "/vault/weights".into()])
    );
    // vault/pbs has the highest utilization fraction (~38%)
    assert_eq!(zpool.used_bytes, 2526514839552);
}

#[test]
fn prefers_proc_meminfo_when_present_for_busybox_and_locale_resilience() {
    let raw = r#"@@HOST@@
alpine-box
2
0.05 0.05 0.05 1/50 1
500 0
@@MEMINFO@@
MemTotal:        8000000 kB
MemFree:         1000000 kB
MemAvailable:    5000000 kB
SwapTotal:       2000000 kB
SwapFree:        1500000 kB
@@MEM@@
@@DISK@@
/dev/vda1 ext4 / 10000 2000 8000
@@NET@@
@@END@@
"#;
    let host = host_of(raw);
    assert_eq!(host.mem_total_bytes, 8000000 * 1024);
    assert_eq!(host.mem_available_bytes, 5000000 * 1024);
    assert_eq!(host.mem_used_bytes, 3000000 * 1024);
    assert_eq!(host.swap_total_bytes, 2000000 * 1024);
    assert_eq!(host.swap_used_bytes, 500000 * 1024);
}

#[test]
fn parses_proc_stat_cpu_ticks_and_sys_os_kernel_temp_and_failed_systemd_units() {
    let raw = r#"@@HOST@@
prod-01
8
0.50 0.40 0.30 1/200 1
86400 0
@@STAT@@
cpu  1000 100 500 8000 400 0 0 0 0 0
@@SYS@@
KERNEL=6.12.14-amd64
OS=Debian GNU/Linux 13 (trixie)
TEMP=63250
FAILED=backup.service
FAILED=certbot.timer
FAILED=backup.service
@@MEM@@
Mem: 1000 200 800 0 0 800
Swap: 0 0 0
@@DISK@@
/dev/sda1 ext4 / 10000 2000 8000
@@NET@@
@@END@@
"#;
    let host = host_of(raw);
    assert_eq!(host.cpu_ticks_total, Some(10000));
    assert_eq!(host.cpu_ticks_idle, Some(8400));
    assert_eq!(host.kernel.as_deref(), Some("6.12.14-amd64"));
    assert_eq!(host.os_name.as_deref(), Some("Debian GNU/Linux 13 (trixie)"));
    assert_eq!(host.cpu_temp_c, Some(63.3));
    assert_eq!(host.failed_units, Some(vec!["backup.service".into(), "certbot.timer".into()]));
}

#[test]
fn parses_proxmox_ve_qm_vms_and_pct_lxcs_locked_and_unlocked_plus_kvm_vcpus() {
    let raw = r#"@@HOST@@
pve-node
32
1.0 1.0 1.0 1/100 1
1000 0
@@MEM@@
Mem: 1000 200 800 0 0 800
Swap: 0 0 0
@@DISK@@
/dev/sda1 ext4 / 10000 1000 9000
@@NET@@
@@KVM@@
URI: qemu:///system
Domain: 'win11'
  state.state=1
  balloon.current=4194304
  balloon.maximum=8388608
  vcpu.current=6
@@PVE_QM@@
      VMID NAME                 STATUS     MEM(MiB)   BOOTDISK(GiB) PID
       105 app-vm               running    16384            200.00 756768
       900 template-vm          stopped    4096              64.00 0
@@PVE_PCT@@
VMID       Status     Lock         Name
103        running                 pihole
310        running    backup       nixnet
350        stopped                 lab-ct
@@END@@
"#;
    let list = parse_containers(&split_sections(raw));
    assert_eq!(find(&list, "win11").vcpus, Some(6));

    let pve_running = find(&list, "app-vm");
    assert_eq!(pve_running.runtime, Some(ContainerRuntime::Pve));
    assert_eq!(pve_running.state, "running");
    assert_eq!(pve_running.mem_limit_bytes, Some(16384 * 1024 * 1024));
    assert_eq!(pve_running.image, "pve vmid 105");

    let pve_stopped = find(&list, "template-vm");
    assert_eq!(pve_stopped.runtime, Some(ContainerRuntime::Pve));
    assert_eq!(pve_stopped.state, "exited");

    let lxc_unlocked = find(&list, "pihole");
    assert_eq!(lxc_unlocked.runtime, Some(ContainerRuntime::Lxc));
    assert_eq!(lxc_unlocked.state, "running");
    assert_eq!(lxc_unlocked.status, "running");

    let lxc_locked = find(&list, "nixnet");
    assert_eq!(lxc_locked.runtime, Some(ContainerRuntime::Lxc));
    assert_eq!(lxc_locked.status, "running (backup)");

    let lxc_stopped = find(&list, "lab-ct");
    assert_eq!(lxc_stopped.runtime, Some(ContainerRuntime::Lxc));
    assert_eq!(lxc_stopped.state, "exited");
}

#[test]
fn parse_size_supports_pb_and_pib_units() {
    assert_eq!(parse_size("2PB"), Some(2_000_000_000_000_000));
    assert_eq!(parse_size("1PiB"), Some(1024u64.pow(5)));
}

#[test]
fn remote_script_guards_pipefail_protects_df_avoids_sudo_spam_and_queries_both_kvm_uris() {
    for needle in [
        "(set -o pipefail) 2>/dev/null && set -o pipefail",
        "timeout 4 df",
        "if t docker version >/dev/null 2>&1; then DOCKER=\"docker\"",
        "dump_kvm_uri qemu:///system || true",
        "dump_kvm_uri qemu:///session || true",
        "@@PVE_QM@@",
        "@@PVE_PCT@@",
    ] {
        assert!(REMOTE_SCRIPT.contains(needle), "missing {needle}");
    }
}

// --- wire format ---

#[test]
fn server_snapshot_serializes_with_camel_case_keys() {
    let sections = split_sections(SAMPLE);
    let snapshot = thm_core::ServerSnapshot {
        schema_version: 1,
        generated_at: "2026-01-01T00:00:00.000Z".into(),
        ssh_host: "demo".into(),
        host: parse_host(&sections),
        containers: parse_containers(&sections),
        error: String::new(),
        rtt_ms: Some(12),
        partial: None,
    };
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["rttMs"], 12);
    assert_eq!(json["host"]["memTotalBytes"], 7789748224u64);
    assert_eq!(json["host"]["disks"][0]["sharedMounts"], serde_json::json!([]));
    assert_eq!(json["containers"][0]["runtime"], "docker");
    assert_eq!(json["containers"][0]["oomKilled"], false);
    assert!(json["host"].get("cpuTicksTotal").is_none());
    let back: thm_core::ServerSnapshot = serde_json::from_value(json).unwrap();
    assert_eq!(back, snapshot);
}

// --- bounds: disks and failed units ---

fn host_with(disk_rows: &[String], sys_lines: &[String]) -> HostMetrics {
    let sections: Sections = [
        ("HOST", ["box", "2", "0.1 0.1 0.1 1/1 1", "100 0"].map(String::from).to_vec()),
        ("SYS", sys_lines.to_vec()),
        ("MEM", vec!["Mem: 1 1 1 1 1 1".into(), "Swap: 0 0 0".into()]),
        ("DISK", disk_rows.to_vec()),
    ]
    .into_iter()
    .collect();
    parse_host(&sections).expect("host metrics")
}

#[test]
fn caps_disks_at_64_after_grouping_and_sorting() {
    // 70 pools, each mounted twice: 140 rows -> 70 groups -> the first 64 by mount.
    let rows: Vec<String> = (0..70)
        .rev()
        .flat_map(|i| {
            [
                format!("/dev/pool{i:02} btrfs /d{i:02} 1000 100 900"),
                format!("/dev/pool{i:02} btrfs /d{i:02}/sub 1000 100 900"),
            ]
        })
        .collect();
    let host = host_with(&rows, &[]);
    assert_eq!(MAX_DISKS, 64);
    assert_eq!(host.disks.len(), 64);
    let mounts: Vec<String> = host.disks.iter().map(|d| d.mount.clone()).collect();
    let expected: Vec<String> = (0..64).map(|i| format!("/d{i:02}")).collect();
    assert_eq!(mounts, expected);
    assert_eq!(host.disks[0].shared_mounts, Some(vec!["/d00/sub".to_owned()]));
}

#[test]
fn does_not_cap_rows_that_group_into_fewer_than_64_disks() {
    // 100 rows but only 50 pools: the cap applies to groups, not raw rows.
    let rows: Vec<String> = (0..50)
        .flat_map(|i| {
            [
                format!("/dev/pool{i:02} btrfs /d{i:02} 1000 100 900"),
                format!("/dev/pool{i:02} btrfs /d{i:02}/sub 1000 100 900"),
            ]
        })
        .collect();
    assert_eq!(host_with(&rows, &[]).disks.len(), 50);
}

#[test]
fn caps_failed_units_at_16_after_deduplication() {
    let mut sys: Vec<String> = vec!["FAILED=unit00.service".into(), "FAILED=unit00.service".into()];
    sys.extend((1..20).map(|i| format!("FAILED=unit{i:02}.service")));
    let host = host_with(&["/dev/sda1 ext4 / 1000 100 900".to_owned()], &sys);
    let expected: Vec<String> = (0..16).map(|i| format!("unit{i:02}.service")).collect();
    assert_eq!(MAX_FAILED_UNITS, 16);
    assert_eq!(host.failed_units, Some(expected));
}

// --- remote script: per-probe timeouts ---

#[test]
fn remote_script_bounds_every_container_and_vm_probe_with_timeout_5() {
    for needle in [
        "if command -v timeout >/dev/null 2>&1 && timeout -k 2 5 true >/dev/null 2>&1; then\n  T_LIMITED=1\n  t() { timeout -k 2 5 \"$@\" 3>&-; t_mark $? \"$@\"; }\nelif command -v timeout >/dev/null 2>&1 && timeout 5 true >/dev/null 2>&1; then\n  T_LIMITED=1\n  t() { timeout 5 \"$@\" 3>&-; t_mark $? \"$@\"; }\nelse\n  t() { \"$@\" 3>&-; }\nfi",
        "t $bin ps --all",
        "t $bin stats --no-stream",
        "t $bin ps -aq",
        "t $bin inspect --format",
        "if t docker version",
        "elif t sudo -n docker version",
        "$(t podman ps -aq 2>/dev/null)",
        "elif t sudo -n podman version",
        "elif t podman version",
        "t $DOCKER info",
        "if t virsh -c \"$uri\" domstats --state",
        "elif t sudo -n virsh -c \"$uri\" domstats --state",
        "stats=$(t $bin -c \"$uri\" domstats --state --balloon --vcpu",
        "t qm list 2>/dev/null || late $? || t sudo -n qm list",
        "t pct list 2>/dev/null || late $? || t sudo -n pct list",
    ] {
        assert!(REMOTE_SCRIPT.contains(needle), "missing {needle:?}");
    }
    // Every remaining mention of a probe binary is a `command -v` existence
    // check or runs under `t`, directly or as `t sudo -n <probe>`.
    for line in REMOTE_SCRIPT.lines() {
        assert!(probe_is_bounded(line), "unbounded probe in line {line:?}");
    }
}

fn probe_is_bounded(line: &str) -> bool {
    ["docker ", "podman ", "virsh ", "qm ", "pct "].iter().all(|probe| {
        line.match_indices(probe).all(|(at, _)| {
            let before = &line[..at];
            let under_t = |prefix: &str| prefix.ends_with(" t ") || prefix == "t " || prefix.ends_with("(t ");
            match before.strip_suffix("sudo -n ") {
                Some(sudo_prefix) => under_t(sudo_prefix),
                None => under_t(before) || before.ends_with("command -v "),
            }
        })
    })
}

#[test]
fn remote_script_marks_cut_off_probes_and_skips_their_sudo_retry() {
    for needle in [
        "exec 3>&1",
        "T_LIMITED=\"\"\nlate() { [ -n \"$T_LIMITED\" ] && { [ \"$1\" -eq 124 ] || [ \"$1\" -eq 137 ] || [ \"$1\" -eq 143 ]; }; }",
        "printf '\\n@@TIMEOUT %s@@\\n' \"$(t_name \"$@\")\" >&3",
        "case \"${1##*/}\" in virsh) echo kvm ;; *) echo \"${1##*/}\" ;; esac",
        "if t docker version >/dev/null 2>&1; then DOCKER=\"docker\"\n  elif late $?; then :\n  elif t sudo -n docker version",
        "elif late \"$podman_status\"; then :\n    elif t sudo -n podman version",
        "then bin=\"virsh\"\n  elif late $?; then :\n  elif t sudo -n virsh",
    ] {
        assert!(REMOTE_SCRIPT.contains(needle), "missing {needle:?}");
    }
}

#[test]
fn the_probe_guard_rejects_an_unwrapped_sudo_probe() {
    for unbounded in [
        "  elif sudo -n docker version >/dev/null 2>&1; then",
        "  t qm list 2>/dev/null || sudo -n qm list 2>/dev/null || true",
        "  sudo -n virsh -c \"$uri\" domstats --state",
        "  x=$(sudo -n podman ps -aq)",
        "  sudo -n pct list",
        "  docker ps",
    ] {
        assert!(!probe_is_bounded(unbounded), "guard accepted {unbounded:?}");
    }
    for bounded in ["  elif t sudo -n docker version", "  t pct list 2>/dev/null || t sudo -n pct list", "if command -v qm >/dev/null"] {
        assert!(probe_is_bounded(bounded), "guard rejected {bounded:?}");
    }
}

#[test]
fn remote_script_cuts_off_a_hung_probe_and_still_emits_the_trailing_markers() {
    let shim = private_temp_dir("thm-core-shim");
    let pid_file = shim.join("docker.pid");
    let sudo_log = shim.join("sudo.log");
    {
        let _guard = SPAWN_LOCK.write().unwrap_or_else(|e| e.into_inner());
        // A docker that ignores SIGTERM and never answers: only `-k` stops it.
        let docker = format!("echo $$ > '{}'\ntrap '' TERM\nexec sleep 30", pid_file.display());
        write_executable(&shim.join("docker"), &docker);
        // Never consult the real sudo from a test.
        write_executable(&shim.join("sudo"), &format!("echo \"$*\" >> '{}'\nexit 1", sudo_log.display()));
        if !["/usr/bin/timeout", "/bin/timeout"].iter().any(|p| Path::new(p).is_file()) {
            eprintln!("no system timeout: using a shell `timeout -k K N` shim");
            write_executable(&shim.join("timeout"), TIMEOUT_SHIM);
        }
    }
    let script = format!("PATH='{}:/usr/bin:/bin'; export PATH\n{REMOTE_SCRIPT}", shim.display());
    let limits = RunLimits { timeout: Duration::from_secs(20), max_stdout: 1_048_576, max_stderr: 1_048_576 };
    let (run, elapsed) = {
        let _guard = SPAWN_LOCK.read().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        let run = run_bounded_with(Path::new("/bin/sh"), &["-c", &script], &limits).expect("spawn sh");
        (run, started.elapsed())
    };
    let docker_pid: Option<u32> = fs::read_to_string(&pid_file).ok().and_then(|raw| raw.trim().parse().ok());
    let sudo_calls = fs::read_to_string(&sudo_log).unwrap_or_default();
    let docker_dead = docker_pid.map(eventually_dead);
    if docker_dead == Some(false) {
        let _ = Command::new("/bin/kill").args(["-KILL", &docker_pid.unwrap().to_string()]).status();
    }
    let _ = fs::remove_dir_all(&shim);

    assert!(docker_pid.is_some(), "the fake docker never ran");
    assert!(!run.timed_out, "the hung probe stalled the script: {:?}", run.stdout.text);
    assert!(run.stdout.text.contains("\n@@PVE_QM@@\n"), "{:?}", run.stdout.text);
    assert!(run.stdout.text.ends_with("@@END@@\n"), "{:?}", run.stdout.text);
    assert!(elapsed < Duration::from_secs(15), "took {elapsed:?}");
    assert_eq!(docker_dead, Some(true), "the hung docker survived its timeout");
    assert!(run.stdout.text.contains("\n@@TIMEOUT docker@@\n"), "{:?}", run.stdout.text);
    assert!(!sudo_calls.contains("docker"), "a timed-out docker was retried under sudo: {sudo_calls:?}");
    let sections = split_sections(&run.stdout.text);
    assert!(sections.get("DOCKER_PS").is_empty() && !sections.contains("TIMEOUT"), "{sections:?}");
}

/// `timeout [-k K] N cmd...` for hosts without one: TERM after N seconds,
/// KILL K seconds later.
const TIMEOUT_SHIM: &str = r#"k=
if [ "$1" = "-k" ]; then k=$2; shift 2; fi
n=$1; shift
"$@" &
pid=$!
(sleep "$n"; kill -TERM "$pid" 2>/dev/null; if [ -n "$k" ]; then sleep "$k"; kill -KILL "$pid" 2>/dev/null; fi) </dev/null >/dev/null 2>&1 &
watcher=$!
wait "$pid"; status=$?
kill "$watcher" 2>/dev/null
exit "$status""#;

fn write_executable(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

/// A fresh directory only this user can enter. `create` (never
/// `create_dir_all`) fails on an existing path, so a pre-planted directory or
/// symlink is never reused; a name clash retries with the next name.
fn private_temp_dir(prefix: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    loop {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{n}", std::process::id()));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create {}: {error}", dir.display()),
        }
    }
}

#[test]
fn the_remote_command_runs_the_script_under_sh_as_one_quoted_word() {
    let command = remote_command();
    assert!(command.starts_with("sh -c '\n(set -o pipefail)"), "{command:?}");
    assert!(command.ends_with("echo \"@@END@@\"\n'"), "{command:?}");
    // Unquoting the word yields the script byte for byte.
    let output = Command::new("/bin/sh")
        .args(["-c", &format!("printf %s {}", &command["sh -c ".len()..])])
        .output()
        .expect("run sh");
    assert_eq!(String::from_utf8_lossy(&output.stdout), REMOTE_SCRIPT);
}

#[test]
fn the_remote_script_uses_no_filename_glob() {
    // zsh (and `failglob` bash) abort a command whose glob has no match.
    for line in REMOTE_SCRIPT.lines() {
        let code = line.split('\'').step_by(2).collect::<String>();
        assert!(!code.contains("hwmon*") && !code.contains("/*"), "glob in {line:?}");
    }
}

#[test]
fn remote_script_is_valid_posix_shell() {
    let status = Command::new("/bin/sh").args(["-n", "-c", REMOTE_SCRIPT]).status().expect("run sh -n");
    assert!(status.success());
}

// --- SSH paths against fake executables ---

/// Excludes writing a fake executable (open write fd) from any concurrent
/// spawn, which would otherwise fail with ETXTBSY on Linux.
static SPAWN_LOCK: RwLock<()> = RwLock::new(());

struct FakeBin {
    dir: PathBuf,
    path: PathBuf,
}

impl FakeBin {
    /// A `#!/bin/sh` fake in a fresh temp dir; `$DIR` in `body` is that dir.
    fn new(body: &str) -> Self {
        let dir = private_temp_dir("thm-core-collect");
        let _guard = SPAWN_LOCK.write().unwrap_or_else(|e| e.into_inner());
        let path = dir.join("fake-ssh");
        fs::write(&path, format!("#!/bin/sh\nDIR='{}'\n{body}\n", dir.display())).expect("write fake");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake");
        FakeBin { dir, path }
    }

    fn collect(&self, limits: &RunLimits) -> (ServerSnapshot, Duration) {
        let _guard = SPAWN_LOCK.read().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        let snapshot = collect_snapshot_with_limits(&self.path, "fake-host", limits);
        (snapshot, started.elapsed())
    }

    fn holder_pid(&self) -> u32 {
        let raw = fs::read_to_string(self.dir.join("holder.pid")).expect("holder pid");
        raw.trim().parse().expect("numeric pid")
    }
}

impl Drop for FakeBin {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn ssh_limits(timeout_ms: u64) -> RunLimits {
    RunLimits { timeout: Duration::from_millis(timeout_ms), max_stdout: 1_048_576, max_stderr: 16_384 }
}

fn eventually_dead(pid: u32) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        let alive = Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

const VITALS: &str = r#"printf '%s\n' '@@HOST@@' 'fake-box' '4' '0.50 0.40 0.30 1/200 1' '86400 0' '@@MEM@@' 'Mem: 1000 200 800 0 0 800' 'Swap: 0 0 0' '@@DISK@@' '/dev/sda1 ext4 / 10000 2000 8000' '@@NET@@'"#;

#[test]
fn ssh_timeout_without_vitals_reports_timed_out_and_kills_the_group() {
    let fake = FakeBin::new("sleep 30 &\necho $! > \"$DIR/holder.pid\"\nsleep 30");
    let (snapshot, elapsed) = fake.collect(&ssh_limits(300));
    assert_eq!(snapshot.error, "ssh fake-host timed out");
    assert!(snapshot.host.is_none());
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    assert!(eventually_dead(fake.holder_pid()), "background sleep survived the timeout");
}

#[test]
fn ssh_timeout_keeps_the_vitals_already_received() {
    let fake = FakeBin::new(&format!("{VITALS}\nsleep 30"));
    let (snapshot, elapsed) = fake.collect(&ssh_limits(500));
    assert_eq!(snapshot.error, "");
    let host = snapshot.host.expect("partial vitals");
    assert_eq!(host.hostname, "fake-box");
    assert_eq!(host.cpu_count, 4);
    assert_eq!(host.disks.len(), 1);
    assert!(snapshot.containers.is_empty());
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    assert_eq!(snapshot.partial.as_deref(), Some("ssh fake-host timed out; workloads may be incomplete"));
    assert_eq!(snapshot.rtt_ms, None, "the timeout is not a round-trip time");
}

#[test]
fn ssh_timeout_while_df_hangs_is_still_a_timeout() {
    let fake = FakeBin::new("printf '%s\\n' '@@HOST@@' 'b' '4' '0.1 0.1 0.1 1/1 1' '1 0' '@@MEM@@' 'Mem: 1000 200 800 0 0 800' 'Swap: 0 0 0' '@@DISK@@'\nsleep 30");
    let (snapshot, _) = fake.collect(&ssh_limits(400));
    assert_eq!(snapshot.error, "ssh fake-host timed out");
    assert!(snapshot.host.is_none());
}

#[test]
fn probe_timeout_markers_mark_the_snapshot_partial_without_swallowing_lines() {
    let body = format!(
        "{VITALS}\nprintf '%s\\n' '@@TIMEOUT docker@@' '@@DOCKER_PS@@' '' '@@TIMEOUT docker@@' '{{\"Names\":\"web-1\",\"Image\":\"img\",\"Status\":\"Up\",\"State\":\"running\"}}' '@@DOCKER_STATS@@' '@@DOCKER_INSPECT@@' '@@PVE_PCT@@' '@@TIMEOUT pct@@' '@@END@@'"
    );
    let fake = FakeBin::new(&body);
    let (snapshot, _) = fake.collect(&ssh_limits(5_000));
    assert_eq!(snapshot.error, "");
    assert_eq!(snapshot.partial.as_deref(), Some("docker, pct timed out; workloads may be incomplete"));
    assert!(snapshot.rtt_ms.is_some_and(|ms| ms >= 1));
    assert_eq!(snapshot.host.expect("vitals").hostname, "fake-box");
    assert_eq!(snapshot.containers.len(), 1, "{:?}", snapshot.containers);
    assert_eq!(snapshot.containers[0].name, "web-1");
}

#[test]
fn a_complete_run_is_not_partial() {
    let fake = FakeBin::new(&format!("{VITALS}\necho '@@END@@'"));
    let (snapshot, _) = fake.collect(&ssh_limits(5_000));
    assert_eq!(snapshot.error, "");
    assert_eq!(snapshot.partial, None);
    assert!(snapshot.rtt_ms.is_some());
}

#[test]
fn timeout_markers_are_neither_sections_nor_section_lines() {
    let raw = "@@HOST@@\nbox\n@@NET@@\n  eth0: 1 0 0 0 0 0 0 0 2 0 0 0 0 0 0 0\n\n@@TIMEOUT docker@@\n@@DOCKER_PS@@\n@@TIMEOUT podman@@\nline\n@@END@@\n";
    let sections = split_sections(raw);
    assert_eq!(sections.keys().collect::<Vec<_>>(), ["HOST", "NET", "DOCKER_PS"]);
    assert_eq!(sections.get("NET"), ["  eth0: 1 0 0 0 0 0 0 0 2 0 0 0 0 0 0 0"]);
    assert_eq!(sections.get("DOCKER_PS"), ["line"]);
    assert_eq!(sections.timeouts(), ["docker", "podman"]);
    let after_end = split_sections("@@HOST@@\nbox\n@@TIMEOUT docker@@\n@@TIMEOUT docker@@\n@@END@@\n@@TIMEOUT pct@@\n");
    assert_eq!(after_end.timeouts(), ["docker"], "deduplicated, and nothing after @@END@@");
    assert_eq!(split_sections("@@TIMEOUT Docker@@\n@@TIMEOUT @@\n").timeouts(), [] as [&str; 0]);
}

#[test]
fn ssh_timeout_with_a_truncated_host_section_is_still_a_timeout() {
    let fake = FakeBin::new("printf '%s\\n' '@@HOST@@' 'fake-box'\nsleep 30");
    let (snapshot, _) = fake.collect(&ssh_limits(300));
    assert_eq!(snapshot.error, "ssh fake-host timed out");
    assert!(snapshot.host.is_none());
}

#[test]
fn ssh_timeout_before_the_vitals_finish_is_still_a_timeout() {
    let fake = FakeBin::new("printf '%s\\n' '@@HOST@@' 'sick-box' '4' '3.9 3.9 3.9 1/200 1' '86400 0' '@@STAT@@' 'cpu 1 2 3 4' '@@SYS@@' 'KERNEL=6.1'\nsleep 30");
    let (snapshot, elapsed) = fake.collect(&ssh_limits(400));
    assert_eq!(snapshot.error, "ssh fake-host timed out");
    assert!(snapshot.host.is_none());
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
}

#[test]
fn ssh_stdout_overflow_names_the_stream_and_its_limit() {
    let fake = FakeBin::new("head -c 5000 /dev/zero | tr '\\000' a");
    let limits = RunLimits { timeout: Duration::from_secs(5), max_stdout: 1024, max_stderr: 512 };
    let (snapshot, _) = fake.collect(&limits);
    assert_eq!(snapshot.error, "ssh fake-host stdout exceeded 1024 bytes");
    assert!(snapshot.host.is_none());
}

#[test]
fn ssh_stderr_overflow_names_the_stream_and_its_limit() {
    let fake = FakeBin::new(&format!("{VITALS}\nhead -c 5000 /dev/zero | tr '\\000' e >&2"));
    let limits = RunLimits { timeout: Duration::from_secs(5), max_stdout: 1024, max_stderr: 512 };
    let (snapshot, _) = fake.collect(&limits);
    assert_eq!(snapshot.error, "ssh fake-host stderr exceeded 512 bytes");
    assert!(snapshot.host.is_none());
}

#[test]
fn ssh_non_zero_exit_without_vitals_reports_stderr_or_the_exit_code() {
    let fake = FakeBin::new("echo 'Permission denied (publickey).' >&2\nexit 255");
    let (snapshot, _) = fake.collect(&ssh_limits(5_000));
    assert_eq!(snapshot.error, "Permission denied (publickey).");
    assert!(snapshot.host.is_none());

    let silent = FakeBin::new("exit 255");
    assert_eq!(silent.collect(&ssh_limits(5_000)).0.error, "ssh exited 255");
}

#[test]
fn ssh_non_zero_exit_with_vitals_keeps_the_snapshot() {
    let fake = FakeBin::new(&format!("{VITALS}\necho 'some probe failed' >&2\nexit 1"));
    let (snapshot, _) = fake.collect(&ssh_limits(5_000));
    assert_eq!(snapshot.error, "");
    assert_eq!(snapshot.host.expect("vitals").hostname, "fake-box");
    assert!(snapshot.rtt_ms.is_some_and(|ms| ms >= 1));
}

#[test]
fn ssh_pipe_holder_returns_promptly_with_the_complete_snapshot() {
    let fake = FakeBin::new(&format!("sleep 30 &\necho $! > \"$DIR/holder.pid\"\n{VITALS}\nexit 0"));
    let (snapshot, elapsed) = fake.collect(&ssh_limits(5_000));
    assert_eq!(snapshot.error, "");
    assert_eq!(snapshot.host.expect("vitals").hostname, "fake-box");
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    assert!(eventually_dead(fake.holder_pid()), "pipe holder survived");
}

// --- remote script under any login shell ---

/// Absolute path of `name` on this process's PATH.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file()))
        .unwrap_or_default()
}

/// A fresh shim dir whose `sudo` only logs its arguments (and fails), so no
/// test ever reaches the real sudo; returns the dir and the log path.
fn shim_dir_with_logging_sudo() -> (PathBuf, PathBuf) {
    let shim = private_temp_dir("thm-core-shim");
    let sudo_log = shim.join("sudo.log");
    let _guard = SPAWN_LOCK.write().unwrap_or_else(|e| e.into_inner());
    write_executable(&shim.join("sudo"), &format!("echo \"$*\" >> '{}'\nexit 1", sudo_log.display()));
    (shim, sudo_log)
}

/// Run the production remote command through a fake `ssh` that does what
/// sshd does: join the remote words with spaces and hand them to the login
/// shell's `-c`. `None` when `shell` is not installed here.
fn run_under_login_shell(shell: &str, flags: &str) -> Option<thm_core::collect::SshOutput> {
    let Some(login) = on_path(shell) else {
        eprintln!("skipped: no {shell} on PATH");
        return None;
    };
    let (shim, _) = shim_dir_with_logging_sudo();
    let fake = FakeBin::new(&format!(
        "while [ \"$1\" != -- ]; do shift; done\nshift 2\nPATH='{}:/usr/bin:/bin'; export PATH\nexec '{}' {flags} -c \"$*\"",
        shim.display(),
        login.display()
    ));
    let output = {
        let _guard = SPAWN_LOCK.read().unwrap_or_else(|e| e.into_inner());
        run_ssh_with_limits(&fake.path, "fake-host", &ssh_limits(20_000))
    };
    let _ = fs::remove_dir_all(&shim);
    Some(output)
}

fn assert_script_ran_to_the_end(shell: &str, output: &thm_core::collect::SshOutput) {
    assert_eq!(output.error, "", "{shell}: {output:?}");
    let text = &output.stdout;
    assert!(text.starts_with("@@HOST@@\n"), "{shell} aborted before the first marker: {text:?}");
    assert!(text.ends_with("@@END@@\n"), "{shell} aborted the script early: {text:?}");
    let sections = split_sections(text);
    for marker in ["HOST", "STAT", "SYS", "MEMINFO", "MEM", "DISK", "NET", "KVM", "PVE_QM", "PVE_PCT"] {
        assert!(sections.contains(marker), "{shell}: no @@{marker}@@ in {text:?}");
    }
    assert!(sections.get("SYS").iter().any(|line| line.starts_with("TEMP=")), "{shell}: {text:?}");
    assert!(sections.timeouts().is_empty(), "{shell}: {text:?}");
}

#[test]
fn the_remote_script_runs_to_the_end_under_a_zsh_login_shell() {
    // zsh aborts a command whose glob has no match (`hwmon*` on a host
    // without hwmon) unless the script runs under `sh`.
    if let Some(output) = run_under_login_shell("zsh", "-f") {
        assert_script_ran_to_the_end("zsh", &output);
    }
}

#[test]
fn the_remote_script_runs_to_the_end_under_a_dash_login_shell() {
    // An older dash exits on `set -o pipefail` (a special builtin error).
    if let Some(output) = run_under_login_shell("dash", "") {
        assert_script_ran_to_the_end("dash", &output);
    }
}

#[test]
fn the_remote_script_runs_to_the_end_under_a_bash_login_shell() {
    if let Some(output) = run_under_login_shell("bash", "--noprofile --norc") {
        assert_script_ran_to_the_end("bash", &output);
    }
}

#[test]
fn the_remote_script_itself_survives_dash_and_zsh_without_the_sh_wrapper() {
    // Defence in depth: the script's own pipefail guard and hwmon loop must
    // not abort even when a shell other than `sh` interprets it.
    for (shell, flags) in [("dash", vec![]), ("zsh", vec!["-f", "-o", "shwordsplit"])] {
        let Some(path) = on_path(shell) else { continue };
        let (shim, _) = shim_dir_with_logging_sudo();
        let script = format!("PATH='{}:/usr/bin:/bin'; export PATH\n{REMOTE_SCRIPT}", shim.display());
        let mut args: Vec<&str> = flags.clone();
        args.extend(["-c", &script]);
        let run = {
            let _guard = SPAWN_LOCK.read().unwrap_or_else(|e| e.into_inner());
            run_bounded_with(&path, &args, &ssh_limits(20_000)).expect("spawn shell")
        };
        let _ = fs::remove_dir_all(&shim);
        assert!(run.stdout.text.ends_with("@@END@@\n"), "{shell}: {:?} / {:?}", run.stdout.text, run.stderr.text);
    }
}

// --- remote script: timeout status handling ---

/// Make a `timeout` usable from a PATH of `shim:/usr/bin:/bin`: the system
/// one when it lives there, else a GNU `timeout` found on this PATH
/// (symlinked in), else the shell shim.
fn install_timeout(shim: &Path) {
    if ["/usr/bin/timeout", "/bin/timeout"].iter().any(|p| Path::new(p).is_file()) {
        return;
    }
    let _guard = SPAWN_LOCK.write().unwrap_or_else(|e| e.into_inner());
    match on_path("timeout").or_else(|| on_path("gtimeout")) {
        Some(gnu) => std::os::unix::fs::symlink(gnu, shim.join("timeout")).expect("link timeout"),
        None => write_executable(&shim.join("timeout"), TIMEOUT_SHIM),
    }
}

/// Run the remote script with `shims` (name, body) first on PATH next to a
/// logging `sudo` (unless one is given). Returns stdout, the sudo log, and
/// the elapsed time.
fn run_script_with_shims(shims: &[(&str, &str)], with_timeout: bool) -> (String, String, Duration) {
    let (shim, sudo_log) = shim_dir_with_logging_sudo();
    if with_timeout {
        install_timeout(&shim);
    }
    {
        let _guard = SPAWN_LOCK.write().unwrap_or_else(|e| e.into_inner());
        for (name, body) in shims {
            let body = body.replace("$LOG", &sudo_log.display().to_string());
            write_executable(&shim.join(name), &body);
        }
    }
    let script = format!("PATH='{}:/usr/bin:/bin'; export PATH\n{REMOTE_SCRIPT}", shim.display());
    let limits = RunLimits { timeout: Duration::from_secs(40), max_stdout: 1_048_576, max_stderr: 1_048_576 };
    let (run, elapsed) = {
        let _guard = SPAWN_LOCK.read().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        let run = run_bounded_with(Path::new("/bin/sh"), &["-c", &script], &limits).expect("spawn sh");
        (run, started.elapsed())
    };
    let sudo_calls = fs::read_to_string(&sudo_log).unwrap_or_default();
    let _ = fs::remove_dir_all(&shim);
    assert!(!run.timed_out, "the script stalled: {:?}", run.stdout.text);
    assert!(run.stdout.text.ends_with("@@END@@\n"), "{:?}", run.stdout.text);
    (run.stdout.text, sudo_calls, elapsed)
}

/// Every `@@TIMEOUT x@@` line in `raw`.
fn timeout_markers(raw: &str) -> Vec<&str> {
    raw.lines().filter(|line| line.starts_with("@@TIMEOUT ")).collect()
}

/// A busybox-style `timeout`: no `-k`, TERM on expiry, and the shell sees
/// the probe's own death by SIGTERM (exit 143).
const BUSYBOX_TIMEOUT: &str = r#"if [ "$1" = "-k" ]; then echo "timeout: unrecognized option: k" >&2; exit 1; fi
n=$1; shift
"$@" &
pid=$!
(sleep "$n"; kill -TERM "$pid" 2>/dev/null) </dev/null >/dev/null 2>&1 &
watcher=$!
wait "$pid"; status=$?
kill "$watcher" 2>/dev/null
exit "$status""#;

#[test]
fn a_busybox_timeout_exit_143_marks_the_probe_and_skips_its_sudo_retry() {
    let hung = "exec sleep 30";
    let (raw, sudo_calls, elapsed) = run_script_with_shims(&[("timeout", BUSYBOX_TIMEOUT), ("docker", hung)], false);
    assert_eq!(timeout_markers(&raw), ["@@TIMEOUT docker@@"], "{raw:?}");
    assert!(!sudo_calls.contains("docker"), "a cut-off docker was retried under sudo: {sudo_calls:?}");
    assert!(elapsed < Duration::from_secs(15), "took {elapsed:?}");
}

#[test]
fn exit_124_137_or_143_is_no_cut_off_when_no_timeout_was_applied() {
    // `timeout` exists but cannot run, so `t` runs probes unbounded: a probe
    // exiting with a timeout-like status is just a failed probe, gets no
    // marker, and is still retried under sudo.
    for status in ["124", "137", "143"] {
        let docker = format!("exit {status}");
        let (raw, sudo_calls, _) = run_script_with_shims(&[("timeout", "exit 1"), ("docker", &docker)], false);
        assert_eq!(timeout_markers(&raw), [] as [&str; 0], "exit {status}: {raw:?}");
        assert!(sudo_calls.contains("-n docker version"), "exit {status}: no sudo retry in {sudo_calls:?}");
    }
}

// --- remote script: each probe's cut-off path ---

const HUNG: &str = "exec sleep 30";

fn assert_only_marker(raw: &str, name: &str) {
    let expected = format!("@@TIMEOUT {name}@@");
    let markers = timeout_markers(raw);
    assert!(!markers.is_empty() && markers.iter().all(|m| *m == expected), "want only {expected}: {raw:?}");
    assert_eq!(split_sections(raw).timeouts(), [name]);
}

#[test]
fn a_hung_podman_is_marked_and_never_retried_under_sudo() {
    let (raw, sudo_calls, elapsed) = run_script_with_shims(&[("podman", HUNG)], true);
    assert_only_marker(&raw, "podman");
    assert_eq!(timeout_markers(&raw).len(), 1, "{raw:?}");
    assert!(!sudo_calls.contains("podman"), "{sudo_calls:?}");
    assert!(elapsed < Duration::from_secs(15), "took {elapsed:?}");
}

#[test]
fn a_hung_virsh_is_marked_kvm_and_never_retried_under_sudo() {
    let (raw, sudo_calls, elapsed) = run_script_with_shims(&[("virsh", HUNG)], true);
    assert_only_marker(&raw, "kvm");
    assert!(!sudo_calls.contains("virsh"), "{sudo_calls:?}");
    assert!(split_sections(&raw).get("KVM").is_empty(), "{raw:?}");
    assert!(elapsed < Duration::from_secs(25), "took {elapsed:?}");
}

#[test]
fn a_hung_sudo_wrapped_virsh_is_marked_kvm_not_sudo() {
    // Unprivileged virsh fails fast, the `sudo -n virsh` retry hangs: the
    // marker names the probe, and the cut-off URI is not queried again.
    let sudo = "echo \"$*\" >> '$LOG'\ncase \"$*\" in *virsh*) exec sleep 30 ;; esac\nexit 1";
    let (raw, sudo_calls, elapsed) = run_script_with_shims(&[("virsh", "exit 1"), ("sudo", sudo)], true);
    assert_only_marker(&raw, "kvm");
    let calls: Vec<&str> = sudo_calls.lines().collect();
    assert_eq!(
        calls,
        ["-n virsh -c qemu:///system domstats --state", "-n virsh -c qemu:///session domstats --state"],
        "a cut-off sudo virsh was run again"
    );
    assert!(elapsed < Duration::from_secs(25), "took {elapsed:?}");
}

#[test]
fn a_hung_qm_is_marked_and_never_retried_under_sudo() {
    let (raw, sudo_calls, elapsed) = run_script_with_shims(&[("qm", HUNG)], true);
    assert_only_marker(&raw, "qm");
    assert_eq!(timeout_markers(&raw).len(), 1, "{raw:?}");
    assert!(!sudo_calls.contains("qm"), "{sudo_calls:?}");
    assert!(elapsed < Duration::from_secs(15), "took {elapsed:?}");
}

#[test]
fn a_hung_pct_is_marked_and_never_retried_under_sudo() {
    let (raw, sudo_calls, elapsed) = run_script_with_shims(&[("pct", HUNG)], true);
    assert_only_marker(&raw, "pct");
    assert_eq!(timeout_markers(&raw).len(), 1, "{raw:?}");
    assert!(!sudo_calls.contains("pct"), "{sudo_calls:?}");
    assert!(elapsed < Duration::from_secs(15), "took {elapsed:?}");
}

#[test]
fn remote_command_round_trips_through_a_zsh_login_shell() {
    if !Path::new("/bin/zsh").exists() {
        panic!("/bin/zsh is required for this test");
    }
    let cmd = remote_command().replacen("sh -c ", "printf %s ", 1);
    let out = Command::new("/bin/zsh").args(["-c", &cmd]).output().expect("zsh");
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), REMOTE_SCRIPT);
}
