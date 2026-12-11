//! Pure helpers behind the Host cockpit: which state the selected host is
//! in, alert splitting, workload filtering and ordering, privacy masks for
//! values thm-core does not mask (mounts, unit names), and formatting.

use thm_core::ContainerMetrics;
use thm_core::health::{self, Issue, Level};
use thm_core::model::ContainerRuntime;

/// What the cockpit can show for the selected host (artboard `hostMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No tailnet device yet: the first scan has not finished or failed.
    AwaitingTailnet,
    /// Monitored target with no device after a clean scan.
    Stale,
    /// Not a Linux host (Mac, phone, …): Tailscale status only.
    NoMetrics,
    /// Offline with no cached snapshot.
    OfflineEmpty,
    /// Offline, showing the cached snapshot.
    Offline,
    /// Online Linux host without any snapshot yet.
    Pending,
    /// The fetch failed and there are no vitals to show.
    SshError,
    /// Vitals available (possibly cached from an earlier session).
    Live,
}

/// Inputs of [`mode`], all derived from `AppState`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModeInputs {
    pub has_device: bool,
    pub stale: bool,
    pub supports_metrics: bool,
    pub online: bool,
    /// A snapshot with host metrics exists.
    pub has_vitals: bool,
    /// The last fetch failed or the snapshot carries an error.
    pub ssh_failed: bool,
}

/// Classify the selected host, first match wins.
pub fn mode(i: ModeInputs) -> Mode {
    if !i.has_device {
        return if i.stale { Mode::Stale } else { Mode::AwaitingTailnet };
    }
    if !i.supports_metrics {
        return Mode::NoMetrics;
    }
    if !i.online {
        return if i.has_vitals { Mode::Offline } else { Mode::OfflineEmpty };
    }
    if i.has_vitals {
        return Mode::Live;
    }
    if i.ssh_failed { Mode::SshError } else { Mode::Pending }
}

/// Split the alert list: `active` (unmuted, from `AppState::issues`) stays
/// first; muted problems from `all` (judged with no mutes) follow, so they
/// stay visible with their real labels.
pub fn split_alerts(active: Vec<Issue>, all: Vec<Issue>, is_muted: impl Fn(&str) -> bool) -> (Vec<Issue>, Vec<Issue>) {
    let muted =
        all.into_iter().filter(|i| is_muted(&i.id) && !active.iter().any(|a| a.id == i.id)).collect();
    (active, muted)
}

/// Worst level of an alert list: fail > warn > unknown; pass when empty.
pub fn worst(issues: &[Issue]) -> Level {
    let has = |l: Level| issues.iter().any(|i| i.state == l);
    if has(Level::Fail) {
        Level::Fail
    } else if has(Level::Warn) {
        Level::Warn
    } else if issues.is_empty() {
        Level::Pass
    } else {
        Level::Unknown
    }
}

/// Threshold reminder next to an alert (artboard `thr`).
pub fn threshold_hint(id: &str) -> &'static str {
    match id {
        health::ID_CPU => "warn ≥ 0.70 · fail ≥ 1.00 per core",
        health::ID_MEM => "warn ≥ 75% · fail ≥ 85%",
        health::ID_TAILSCALE_KEY_EXPIRY => "warn ≤ 14 days",
        _ if id.starts_with("disk-") => "warn ≥ 70% · fail ≥ 80%",
        _ => "",
    }
}

// ---- workloads ----

/// Runtime filter pills, in artboard order.
pub const RUNTIMES: [ContainerRuntime; 5] = [
    ContainerRuntime::Docker,
    ContainerRuntime::Podman,
    ContainerRuntime::Kvm,
    ContainerRuntime::Pve,
    ContainerRuntime::Lxc,
];

/// Pill label of a runtime.
pub fn runtime_label(rt: ContainerRuntime) -> &'static str {
    match rt {
        ContainerRuntime::Docker => "Docker",
        ContainerRuntime::Podman => "Podman",
        ContainerRuntime::Kvm => "KVM",
        ContainerRuntime::Pve => "PVE",
        ContainerRuntime::Lxc => "LXC",
    }
}

/// Runtime of a workload; a missing runtime is Docker (as in its mute id).
pub fn runtime_of(c: &ContainerMetrics) -> ContainerRuntime {
    c.runtime.unwrap_or(ContainerRuntime::Docker)
}

/// KVM and Proxmox QEMU guests count as VMs.
pub fn is_vm(c: &ContainerMetrics) -> bool {
    matches!(c.runtime, Some(ContainerRuntime::Kvm | ContainerRuntime::Pve))
}

/// Runtimes present in `containers`, with counts, in [`RUNTIMES`] order.
pub fn runtime_counts(containers: &[ContainerMetrics]) -> Vec<(ContainerRuntime, usize)> {
    RUNTIMES
        .iter()
        .map(|rt| (*rt, containers.iter().filter(|c| runtime_of(c) == *rt).count()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// The filter actually applied: a runtime with no workloads falls back to All.
pub fn effective_filter(filter: Option<ContainerRuntime>, containers: &[ContainerMetrics]) -> Option<ContainerRuntime> {
    filter.filter(|rt| containers.iter().any(|c| runtime_of(c) == *rt))
}

/// Problems first: fail, warn, unknown, starting, running, idle.
pub fn state_rank(level: Level) -> u8 {
    match level {
        Level::Fail => 0,
        Level::Warn => 1,
        Level::Unknown => 2,
        Level::Running => 3,
        Level::Pass => 4,
        Level::Idle => 5,
    }
}

/// Indices into `containers` that pass `filter`, problems first; the
/// collector's order is kept within a state.
pub fn workload_order(containers: &[ContainerMetrics], filter: Option<ContainerRuntime>) -> Vec<usize> {
    let mut order: Vec<usize> =
        (0..containers.len()).filter(|i| filter.is_none_or(|rt| runtime_of(&containers[*i]) == rt)).collect();
    order.sort_by_key(|i| state_rank(health::container_state(&containers[*i])));
    order
}

/// State word in the workload table (artboard `wlState`).
pub fn state_word(c: &ContainerMetrics) -> String {
    match health::container_state(c) {
        Level::Pass => "running".into(),
        Level::Running => "starting".into(),
        Level::Idle => "idle".into(),
        Level::Fail if c.oom_killed => "oom killed".into(),
        Level::Fail if c.state == "running" => c.health.clone(),
        _ if c.state.is_empty() => "unknown".into(),
        _ => c.state.clone(),
    }
}

/// Workload detail without the runtime prefix (shown in its own column).
pub fn workload_detail(c: &ContainerMetrics) -> String {
    let detail = health::container_detail(c);
    match c.runtime {
        Some(rt) => detail.strip_prefix(&format!("{} · ", rt.as_str())).map(str::to_owned).unwrap_or(detail),
        None => detail,
    }
}

// ---- privacy masks not covered by thm-core ----

/// Mount path or pool name: `/mnt-01` for paths, `pool-01` otherwise.
pub fn mask_mount(privacy: bool, index: usize, mount: &str) -> String {
    match (privacy, mount.starts_with('/')) {
        (false, _) => mount.to_owned(),
        (true, true) => format!("/mnt-{:02}", index + 1),
        (true, false) => format!("pool-{:02}", index + 1),
    }
}

/// Systemd unit name: `unit-01.service`.
pub fn mask_unit(privacy: bool, index: usize, unit: &str) -> String {
    if privacy { format!("unit-{:02}.service", index + 1) } else { unit.to_owned() }
}

/// Pool tooltip: thm-core's membership list, or only the member count
/// (and filesystem type) in privacy mode.
pub fn pool_tooltip(privacy: bool, core_tooltip: &str, shared: usize, fstype: &str) -> String {
    if !privacy {
        return core_tooltip.to_owned();
    }
    let fs = if fstype.is_empty() { String::new() } else { format!("{fstype} · ") };
    format!("{fs}{} volumes on one filesystem", shared + 1)
}

// ---- formatting ----

/// `38%` from a fraction.
pub fn percent(frac: f64) -> String {
    format!("{}%", (frac * 100.0).round() as i64)
}

/// `4.8 MiB/s`; `—` when unknown.
pub fn rate(bytes_per_sec: Option<f64>) -> String {
    match bytes_per_sec {
        Some(v) if v.is_finite() && v >= 0.0 => format!("{}/s", health::format_bytes(v)),
        _ => "—".to_owned(),
    }
}

/// Left axis label of a sparkline: how long `samples` refreshes span.
pub fn history_span(samples: usize, cadence_secs: u64) -> String {
    crate::format::ago_ms((samples as u64 * cadence_secs * 1000) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wl(name: &str, rt: Option<ContainerRuntime>, state: &str, health: &str) -> ContainerMetrics {
        ContainerMetrics {
            name: name.into(),
            runtime: rt,
            image: String::new(),
            status: String::new(),
            state: state.into(),
            health: health.into(),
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

    fn issue(id: &str, state: Level) -> Issue {
        Issue { host: "h".into(), id: id.into(), state, label: id.into() }
    }

    use ContainerRuntime::{Docker, Lxc, Podman, Pve};

    #[test]
    fn modes_follow_the_artboard_order() {
        let live = ModeInputs { has_device: true, supports_metrics: true, online: true, has_vitals: true, ..Default::default() };
        assert_eq!(mode(live), Mode::Live);
        assert_eq!(mode(ModeInputs { has_device: false, stale: true, ..live }), Mode::Stale);
        assert_eq!(mode(ModeInputs { has_device: false, stale: false, ..live }), Mode::AwaitingTailnet);
        assert_eq!(mode(ModeInputs { supports_metrics: false, ..live }), Mode::NoMetrics);
        assert_eq!(mode(ModeInputs { online: false, ..live }), Mode::Offline);
        assert_eq!(mode(ModeInputs { online: false, has_vitals: false, ..live }), Mode::OfflineEmpty);
        assert_eq!(mode(ModeInputs { has_vitals: false, ..live }), Mode::Pending);
        assert_eq!(mode(ModeInputs { has_vitals: false, ssh_failed: true, ..live }), Mode::SshError);
        // Vitals win over a later fetch failure (shown as a note instead).
        assert_eq!(mode(ModeInputs { ssh_failed: true, ..live }), Mode::Live);
    }

    #[test]
    fn muted_alerts_follow_active_ones_without_duplicates() {
        let active = vec![issue("mem", Level::Warn)];
        let all = vec![issue("cpu", Level::Fail), issue("mem", Level::Warn), issue("disk-/", Level::Warn)];
        let (active, muted) = split_alerts(active, all, |id| id == "cpu" || id == "disk-/");
        assert_eq!(active.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["mem"]);
        assert_eq!(muted.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["cpu", "disk-/"]);
        assert_eq!(worst(&muted), Level::Fail);
        assert_eq!(worst(&active), Level::Warn);
        assert_eq!(worst(&[issue("no-telemetry", Level::Unknown)]), Level::Unknown);
        assert_eq!(worst(&[]), Level::Pass);
    }

    #[test]
    fn thresholds_are_hinted_for_judged_rows() {
        assert_eq!(threshold_hint("cpu"), "warn ≥ 0.70 · fail ≥ 1.00 per core");
        assert_eq!(threshold_hint("disk-/srv"), "warn ≥ 70% · fail ≥ 80%");
        assert_eq!(threshold_hint("tailscale-key-expiry"), "warn ≤ 14 days");
        assert_eq!(threshold_hint("container-docker-web"), "");
    }

    #[test]
    fn workloads_sort_problems_first_and_keep_order_within_a_state() {
        let list = vec![
            wl("a", Some(Docker), "running", ""),
            wl("b", Some(Pve), "exited", ""),
            wl("c", Some(Docker), "exited", ""),
            wl("d", Some(Docker), "running", "unhealthy"),
            wl("e", None, "running", ""),
            wl("f", Some(Podman), "weird", ""),
        ];
        assert_eq!(workload_order(&list, None), [3, 2, 5, 0, 4, 1]);
        // `None` runtime counts as Docker.
        assert_eq!(workload_order(&list, Some(Docker)), [3, 2, 0, 4]);
        assert_eq!(workload_order(&list, Some(Pve)), [1]);
        assert_eq!(runtime_counts(&list), [(Docker, 4), (Podman, 1), (Pve, 1)]);
        assert_eq!(effective_filter(Some(Lxc), &list), None);
        assert_eq!(effective_filter(Some(Pve), &list), Some(Pve));
        assert!(is_vm(&list[1]) && !is_vm(&list[0]));
    }

    #[test]
    fn workload_states_read_like_the_artboard() {
        assert_eq!(state_word(&wl("a", Some(Docker), "running", "healthy")), "running");
        assert_eq!(state_word(&wl("a", Some(Docker), "running", "starting")), "starting");
        assert_eq!(state_word(&wl("a", Some(Docker), "running", "unhealthy")), "unhealthy");
        assert_eq!(state_word(&wl("a", Some(Lxc), "exited", "")), "idle");
        assert_eq!(state_word(&wl("a", Some(Docker), "exited", "")), "exited");
        assert_eq!(state_word(&wl("a", Some(Docker), "", "")), "unknown");
        let mut oom = wl("a", Some(Docker), "exited", "");
        oom.oom_killed = true;
        assert_eq!(state_word(&oom), "oom killed");
        let mut up = wl("a", Some(Docker), "running", "");
        up.status = "Up 6 days".into();
        up.cpu_percent = Some(3.0);
        assert_eq!(workload_detail(&up), "cpu 3.0% · Up 6 days");
    }

    #[test]
    fn privacy_masks_mounts_units_and_pool_members() {
        assert_eq!(mask_mount(true, 0, "/srv/data"), "/mnt-01");
        assert_eq!(mask_mount(true, 1, "vault"), "pool-02");
        assert_eq!(mask_mount(false, 1, "vault"), "vault");
        assert_eq!(mask_unit(true, 2, "zfs-scrub@vault.service"), "unit-03.service");
        assert_eq!(mask_unit(false, 2, "x.service"), "x.service");
        assert_eq!(pool_tooltip(true, "zfs · 5 volumes…\nvault/secret", 4, "zfs"), "zfs · 5 volumes on one filesystem");
        assert_eq!(pool_tooltip(false, "real", 4, "zfs"), "real");
    }

    #[test]
    fn numbers_format_compactly() {
        assert_eq!(percent(0.384), "38%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(rate(Some(5_033_165.0)), "4.8 MiB/s");
        assert_eq!(rate(Some(-1.0)), "—");
        assert_eq!(rate(None), "—");
        assert_eq!(history_span(24, 30), "12 min ago");
    }
}
