//! Port of the backend parsing/grouping tests in the reference
//! `tests/collect.test.ts` (fixtures kept verbatim).

use thm_core::collect::{
    group_disks_by_source, parse_containers, parse_disk_rows, parse_host, parse_size, split_sections,
    ssh_command_for_host, Sections, REMOTE_SCRIPT,
};
use thm_core::{ContainerMetrics, ContainerRuntime, HostMetrics};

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
        vec!["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "--", "-oProxyCommand=touch /tmp/should-not-run"]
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
    assert!(REMOTE_SCRIPT.starts_with("\nset -o pipefail"));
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
        "set -o pipefail 2>/dev/null || true",
        "timeout 4 df",
        "if docker version >/dev/null 2>&1; then DOCKER=\"docker\"",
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
