//! Pure Nodes-view logic (reference `NodesView.qml`, artboard `nodesView`):
//! filters, search, counts and the text each row shows. No gpui here, so
//! everything is unit-tested.

use std::time::SystemTime;

use thm_core::health::{self, Level};
use thm_core::{TailnetConnectionType, TailnetDevice};

use crate::format;

/// Node list filter (reference `NF`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeFilter {
    #[default]
    All,
    /// Monitored.
    Selected,
    Online,
    /// `supportsMetrics` (SSH vitals).
    Linux,
    /// `!supportsMetrics` (Tailscale status only).
    Other,
}

impl NodeFilter {
    pub const ALL: [NodeFilter; 5] =
        [NodeFilter::All, NodeFilter::Selected, NodeFilter::Online, NodeFilter::Linux, NodeFilter::Other];

    pub fn label(self) -> &'static str {
        match self {
            NodeFilter::All => "All",
            NodeFilter::Selected => "Selected",
            NodeFilter::Online => "Online",
            NodeFilter::Linux => "Linux",
            NodeFilter::Other => "Other",
        }
    }

    fn index(self) -> usize {
        NodeFilter::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    /// Does `device` (monitored or not) pass this filter?
    pub fn accepts(self, device: &TailnetDevice, monitored: bool) -> bool {
        match self {
            NodeFilter::All => true,
            NodeFilter::Selected => monitored,
            NodeFilter::Online => device.online,
            NodeFilter::Linux => device.supports_metrics,
            NodeFilter::Other => !device.supports_metrics,
        }
    }
}

/// Lowercased search text: name, hostName, dnsName, kind, os, relay, ips
/// and tags (reference search fields), plus `extra` (privacy aliases).
pub fn haystack(device: &TailnetDevice, extra: &str) -> String {
    let mut parts: Vec<&str> = vec![&device.name, &device.host_name, &device.dns_name, &device.kind, &device.os];
    parts.extend(device.relay.as_deref());
    parts.extend(device.ips.iter().map(String::as_str));
    parts.extend(device.tags.iter().map(String::as_str));
    parts.push(extra);
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Trimmed, lowercased query; empty matches everything.
pub fn normalize_query(query: &str) -> String {
    query.trim().to_lowercase()
}

/// Indices of `devices` passing `filter` and the (raw) `query`, in tailnet
/// order. `monitored[i]` and `extra[i]` belong to `devices[i]`; missing
/// entries count as not monitored / no extra text.
pub fn visible(
    devices: &[TailnetDevice],
    monitored: &[bool],
    extra: &[String],
    filter: NodeFilter,
    query: &str,
) -> Vec<usize> {
    let query = normalize_query(query);
    devices
        .iter()
        .enumerate()
        .filter(|(i, d)| filter.accepts(d, monitored.get(*i).copied().unwrap_or(false)))
        .filter(|(i, d)| query.is_empty() || haystack(d, extra.get(*i).map_or("", String::as_str)).contains(&query))
        .map(|(i, _)| i)
        .collect()
}

/// Count of devices per filter, indexed like [`NodeFilter::ALL`].
pub fn counts(devices: &[TailnetDevice], monitored: &[bool]) -> [usize; 5] {
    let mut out = [0; 5];
    for filter in NodeFilter::ALL {
        out[filter.index()] = devices
            .iter()
            .enumerate()
            .filter(|(i, d)| filter.accepts(d, monitored.get(*i).copied().unwrap_or(false)))
            .count();
    }
    out
}

/// Count for one filter out of [`counts`].
pub fn count_for(counts: &[usize; 5], filter: NodeFilter) -> usize {
    counts[filter.index()]
}

/// Status line above the table (artboard `.count`).
pub fn count_text(shown: usize, total: usize, filter: NodeFilter, query: &str) -> String {
    let mut text = format!("Showing {shown} of {total} node{}", if total == 1 { "" } else { "s" });
    if filter != NodeFilter::All {
        text.push_str(" · ");
        text.push_str(filter.label());
    }
    let query = query.trim();
    if !query.is_empty() {
        text.push_str(&format!(" · matching “{query}”"));
    }
    text.push_str(" · tailnet order");
    text
}

/// Empty-results sentence (artboard `.empty`).
pub fn empty_text(filter: NodeFilter, query: &str) -> String {
    let mut text = "No nodes match".to_owned();
    let query = query.trim();
    if !query.is_empty() {
        text.push_str(&format!(" “{query}”"));
    }
    if filter != NodeFilter::All {
        text.push_str(&format!(" in {}", filter.label()));
    }
    text.push('.');
    text
}

/// Readable Tailscale OS string: `linux` → `Linux`, `macOS` stays.
pub fn os_label(os: &str) -> String {
    match os.to_lowercase().as_str() {
        "" => "—".to_owned(),
        "linux" => "Linux".to_owned(),
        "windows" => "Windows".to_owned(),
        "android" => "Android".to_owned(),
        "freebsd" => "FreeBSD".to_owned(),
        "openbsd" => "OpenBSD".to_owned(),
        "macos" | "darwin" => "macOS".to_owned(),
        "ios" => "iOS".to_owned(),
        "tvos" => "tvOS".to_owned(),
        _ => os.to_owned(),
    }
}

/// Second OS line: device class and what the app can monitor.
pub fn capability_text(device: &TailnetDevice) -> String {
    let what = if device.supports_metrics { "SSH vitals" } else { "Tailscale status only" };
    if device.kind.is_empty() { what.to_owned() } else { format!("{} · {what}", device.kind) }
}

/// Presence (artboard `presence`): online is pass "Online"; offline is idle
/// "Offline" with a relative last-seen age as the detail.
pub fn presence(device: &TailnetDevice, now: SystemTime) -> (Level, &'static str, String) {
    if device.online {
        return (Level::Pass, "Online", if device.is_self { "this device".to_owned() } else { "now".to_owned() });
    }
    let seen = device.last_seen.trim();
    let detail = if seen.is_empty() {
        "last seen unknown".to_owned()
    } else {
        match format::ago_iso(seen, now) {
            Some(ago) => format!("seen {ago}"),
            None => format!("seen {seen}"),
        }
    };
    (Level::Idle, "Offline", detail)
}

/// Tailscale link (S3a): `None` when offline (presence covers it); DERP
/// relay warns; direct and this host pass.
pub fn link(device: &TailnetDevice) -> Option<(Level, String)> {
    if !device.online {
        return None;
    }
    let relayed = device.connection_type == Some(TailnetConnectionType::Relay)
        && device.relay.as_deref().is_some_and(|r| !r.is_empty());
    let level = if relayed && !device.is_self { Level::Warn } else { Level::Pass };
    Some((level, health::link_label(device)))
}

/// Node key expiry (S3a, "warns within 14 days, red when expired"):
/// `None` when the key does not expire.
pub fn key_expiry(device: &TailnetDevice, now: SystemTime) -> Option<(Level, String)> {
    let info = health::key_expiry_info(Some(device), now);
    if info.text.is_empty() {
        return None;
    }
    let text = match info.text.strip_prefix("Expires in ") {
        Some(days) => format!("Key expires in {days}"),
        None => info.text,
    };
    Some((info.level, text))
}

/// IPv6 (or any non-primary) address shown under the primary IP.
pub fn secondary_ip(device: &TailnetDevice) -> Option<&str> {
    let primary = health::primary_ip(device);
    device.ips.iter().map(String::as_str).find(|ip| *ip != primary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn device(name: &str, os: &str, online: bool) -> TailnetDevice {
        let linux = os.eq_ignore_ascii_case("linux");
        TailnetDevice {
            id: name.into(),
            name: name.into(),
            host_name: format!("{name}-host"),
            dns_name: format!("{name}.tail0.ts.net."),
            os: os.into(),
            kind: if linux { "Linux server".into() } else { "Mac".into() },
            online,
            ips: vec!["100.64.0.1".into(), "fd7a:115c:a1e0::1".into()],
            tags: vec!["tag:server".into()],
            last_seen: String::new(),
            active: online,
            is_self: false,
            ssh_host: format!("{name}.tail0.ts.net"),
            supports_metrics: linux,
            relay: Some("fra".into()),
            cur_addr: None,
            connection_type: Some(if online { TailnetConnectionType::Direct } else { TailnetConnectionType::Offline }),
            exit_node: None,
            exit_node_option: None,
            key_expiry: None,
            key_expired: None,
            rx_bytes: None,
            tx_bytes: None,
        }
    }

    fn fleet() -> Vec<TailnetDevice> {
        let mut phone = device("phone", "iOS", true);
        phone.tags = vec![];
        phone.ips = vec!["100.64.0.9".into()];
        phone.relay = Some("nyc".into());
        vec![device("nas", "linux", true), device("old-pi", "linux", false), phone, device("mac", "macOS", false)]
    }

    #[test]
    fn filters_follow_the_reference() {
        let devices = fleet();
        let monitored = [true, true, false, false];
        let none: Vec<String> = Vec::new();
        assert_eq!(visible(&devices, &monitored, &none, NodeFilter::All, ""), vec![0, 1, 2, 3]);
        assert_eq!(visible(&devices, &monitored, &none, NodeFilter::Selected, ""), vec![0, 1]);
        assert_eq!(visible(&devices, &monitored, &none, NodeFilter::Online, ""), vec![0, 2]);
        assert_eq!(visible(&devices, &monitored, &none, NodeFilter::Linux, ""), vec![0, 1]);
        assert_eq!(visible(&devices, &monitored, &none, NodeFilter::Other, ""), vec![2, 3]);
        let c = counts(&devices, &monitored);
        assert_eq!(NodeFilter::ALL.map(|f| count_for(&c, f)), [4, 2, 2, 2, 2]);
        // Missing monitored flags count as not monitored.
        assert_eq!(visible(&devices, &[], &none, NodeFilter::Selected, ""), Vec::<usize>::new());
    }

    #[test]
    fn search_is_case_insensitive_over_every_reference_field() {
        let devices = fleet();
        let none: Vec<String> = Vec::new();
        let find = |q: &str| visible(&devices, &[], &none, NodeFilter::All, q);
        assert_eq!(find("  NAS "), vec![0]); // name, trimmed
        assert_eq!(find("old-pi-host"), vec![1]); // hostName
        assert_eq!(find("phone.tail0"), vec![2]); // dnsName
        assert_eq!(find("linux server"), vec![0, 1]); // kind
        assert_eq!(find("ios"), vec![2]); // os
        assert_eq!(find("NYC"), vec![2]); // relay region
        assert_eq!(find("100.64.0.9"), vec![2]); // ip
        assert_eq!(find("fd7a:115c"), vec![0, 1, 3]); // ipv6
        assert_eq!(find("tag:server"), vec![0, 1, 3]); // tags
        assert_eq!(find("nothing-here"), Vec::<usize>::new());
        // Filter and query combine.
        assert_eq!(visible(&devices, &[], &none, NodeFilter::Online, "tag:server"), vec![0]);
    }

    #[test]
    fn extra_text_makes_privacy_aliases_searchable() {
        let devices = fleet();
        let extra = vec!["host-01".to_owned(), "host-02".to_owned()];
        assert_eq!(visible(&devices, &[], &extra, NodeFilter::All, "HOST-02"), vec![1]);
    }

    #[test]
    fn count_and_empty_text_read_like_the_artboard() {
        assert_eq!(count_text(12, 12, NodeFilter::All, ""), "Showing 12 of 12 nodes · tailnet order");
        assert_eq!(
            count_text(1, 12, NodeFilter::Selected, " nas "),
            "Showing 1 of 12 nodes · Selected · matching “nas” · tailnet order"
        );
        assert_eq!(count_text(1, 1, NodeFilter::All, ""), "Showing 1 of 1 node · tailnet order");
        assert_eq!(empty_text(NodeFilter::All, "zzz"), "No nodes match “zzz”.");
        assert_eq!(empty_text(NodeFilter::Other, "zzz"), "No nodes match “zzz” in Other.");
        assert_eq!(empty_text(NodeFilter::Online, ""), "No nodes match in Online.");
    }

    #[test]
    fn os_and_capability_labels() {
        assert_eq!(os_label("linux"), "Linux");
        assert_eq!(os_label("macOS"), "macOS");
        assert_eq!(os_label("iOS"), "iOS");
        assert_eq!(os_label(""), "—");
        assert_eq!(os_label("plan9"), "plan9");
        let devices = fleet();
        assert_eq!(capability_text(&devices[0]), "Linux server · SSH vitals");
        assert_eq!(capability_text(&devices[3]), "Mac · Tailscale status only");
    }

    #[test]
    fn presence_link_and_key_expiry() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut devices = fleet();
        assert_eq!(presence(&devices[0], now), (Level::Pass, "Online", "now".to_owned()));
        assert_eq!(presence(&devices[1], now), (Level::Idle, "Offline", "last seen unknown".to_owned()));
        devices[1].last_seen = "2023-11-14T19:13:20Z".into();
        assert_eq!(presence(&devices[1], now), (Level::Idle, "Offline", "seen 3h ago".to_owned()));
        devices[1].last_seen = "yesterday".into();
        assert_eq!(presence(&devices[1], now).2, "seen yesterday");

        assert_eq!(link(&devices[0]), Some((Level::Pass, "Direct".to_owned())));
        assert_eq!(link(&devices[1]), None);
        devices[2].connection_type = Some(TailnetConnectionType::Relay);
        assert_eq!(link(&devices[2]), Some((Level::Warn, "DERP NYC".to_owned())));

        assert_eq!(key_expiry(&devices[0], now), None);
        devices[0].key_expiry = Some("2024-04-01T00:00:00Z".into());
        assert_eq!(key_expiry(&devices[0], now), Some((Level::Pass, "Key expires in 139d".to_owned())));
        devices[0].key_expiry = Some("2023-11-24T00:00:00Z".into());
        assert_eq!(key_expiry(&devices[0], now), Some((Level::Warn, "Key expires in 10d".to_owned())));
        devices[0].key_expired = Some(true);
        assert_eq!(key_expiry(&devices[0], now), Some((Level::Fail, "Key expired".to_owned())));
    }

    #[test]
    fn secondary_ip_skips_the_primary() {
        let devices = fleet();
        assert_eq!(secondary_ip(&devices[0]), Some("fd7a:115c:a1e0::1"));
        assert_eq!(secondary_ip(&devices[2]), None);
    }
}
