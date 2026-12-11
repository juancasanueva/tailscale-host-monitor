//! Snapshot data model shared by the collectors and the app.
//!
//! Field names serialize in camelCase so cached JSON matches the reference
//! backend's wire format.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlowState {
    Pass,
    Running,
    Warn,
    Fail,
    Unknown,
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContainerRuntime {
    Docker,
    Podman,
    Kvm,
    /// Proxmox QEMU VM.
    Pve,
    /// Proxmox LXC container.
    Lxc,
}

impl ContainerRuntime {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Kvm => "kvm",
            Self::Pve => "pve",
            Self::Lxc => "lxc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TailnetConnectionType {
    #[serde(rename = "self")]
    SelfNode,
    Direct,
    Relay,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMetrics {
    pub hostname: String,
    pub cpu_count: u32,
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub uptime_seconds: u64,
    pub mem_total_bytes: u64,
    pub mem_used_bytes: u64,
    pub mem_available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub disks: Vec<DiskMetrics>,
    /// Cumulative counters; the app derives rates between refreshes.
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
    /// Cumulative /proc/stat jiffies; the app derives live CPU % between refreshes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_ticks_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_ticks_idle: Option<u64>,
    /// Human-readable OS name from /etc/os-release PRETTY_NAME.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_name: Option<String>,
    /// Kernel release from uname -r.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel: Option<String>,
    /// CPU package temperature in Celsius when exposed by hwmon or thermal_zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_temp_c: Option<f64>,
    /// Failed systemd unit names (capped at 16). Absent when clean or non-systemd.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_units: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskMetrics {
    pub mount: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub avail_bytes: u64,
    /// Filesystem source as df reports it, e.g. "/dev/mapper/root" or "vault".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Filesystem type, e.g. "btrfs", "zfs", or "ext4".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fstype: Option<String>,
    /// Other mount points backed by this same filesystem (btrfs subvolumes,
    /// ZFS datasets in the same pool, or bind mounts), reported as one disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_mounts: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerMetrics {
    pub name: String,
    /// docker, podman, kvm, pve (Proxmox QEMU VM), or lxc (Proxmox LXC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<ContainerRuntime>,
    pub image: String,
    pub status: String,
    pub state: String,
    pub health: String,
    pub restarts: u32,
    pub started_at: String,
    pub oom_killed: bool,
    pub cpu_percent: Option<f64>,
    pub mem_usage_bytes: Option<u64>,
    pub mem_limit_bytes: Option<u64>,
    pub mem_percent: Option<f64>,
    pub net_io: String,
    pub block_io: String,
    pub pids: Option<u64>,
    /// Allocated vCPU count for KVM/Proxmox VMs when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSnapshot {
    pub schema_version: u32,
    pub generated_at: String,
    pub ssh_host: String,
    pub host: Option<HostMetrics>,
    pub containers: Vec<ContainerMetrics>,
    pub error: String,
    /// End-to-end SSH telemetry round-trip time in milliseconds. Absent when
    /// the round trip was cut off by the SSH timeout (the elapsed time is
    /// then the timeout, not a round trip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<u64>,
    /// Set when the vitals arrived but the workload probes did not finish
    /// (the SSH run or a per-probe `timeout` cut them off), e.g.
    /// `ssh web timed out; workloads may be incomplete`. `error` stays empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailnetDevice {
    pub id: String,
    pub name: String,
    pub host_name: String,
    pub dns_name: String,
    pub os: String,
    pub kind: String,
    pub online: bool,
    pub ips: Vec<String>,
    pub tags: Vec<String>,
    pub last_seen: String,
    pub active: bool,
    #[serde(rename = "self")]
    pub is_self: bool,
    pub ssh_host: String,
    pub supports_metrics: bool,
    /// DERP relay region code (e.g. "atl") when relayed or assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    /// Direct endpoint IP:port when connected peer-to-peer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cur_addr: Option<String>,
    /// Derived Tailscale link state for badges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_type: Option<TailnetConnectionType>,
    /// True when this node is currently the active exit node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_node: Option<bool>,
    /// True when this node advertises itself as an exit node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_node_option: Option<bool>,
    /// ISO timestamp when the node key expires, or empty when key expiry is disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expiry: Option<String>,
    /// True when Tailscale reports the node key is already expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expired: Option<bool>,
    /// Tailscale tunnel bytes received/transmitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailnetSnapshot {
    pub schema_version: u32,
    pub generated_at: String,
    pub backend_state: String,
    pub devices: Vec<TailnetDevice>,
    pub error: String,
    /// Local Tailscale daemon version string when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
