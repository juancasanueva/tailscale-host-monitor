//! Privacy mode (S3g): stable fake labels for host names, IPs, DNS names
//! and the tailnet name. Views mask everything they show through these
//! helpers (via [`crate::state::AppState`]'s `display_*` methods) or through
//! thm-core's `display_*` helpers for metric rows, workloads and errors.

use thm_core::TailnetDevice;

use crate::state::device_matches;

/// Masked IPv4 address.
pub const MASKED_IPV4: &str = "100.x.x.x";
/// Masked IPv6 address.
pub const MASKED_IPV6: &str = "fd7a:x:x";
/// Masked tailnet (MagicDNS suffix).
pub const MASKED_TAILNET: &str = "tailnet.example";
/// Generic masked text for values with no better stand-in.
pub const MASKED_TEXT: &str = "•••••";

/// `host-01`, `host-02`, … for the zero-based `index`.
pub fn host_alias(index: usize) -> String {
    format!("host-{:02}", index + 1)
}

/// Stable alias position of `target`: its monitored index first, then
/// tailnet devices that are not monitored in tailnet order, then one past
/// everything for an unknown name.
pub fn alias_index(monitored: &[String], devices: &[TailnetDevice], target: &str) -> usize {
    if let Some(index) = monitored.iter().position(|m| m == target) {
        return index;
    }
    let others = devices.iter().filter(|d| !monitored.iter().any(|m| device_matches(d, m)));
    for (index, device) in others.enumerate() {
        if device_matches(device, target) {
            return monitored.len() + index;
        }
    }
    monitored.len() + devices.len()
}

/// Mask `name` (a monitored target or device `ssh_host`) when `on`.
pub fn mask_host(on: bool, monitored: &[String], devices: &[TailnetDevice], name: &str) -> String {
    if on { host_alias(alias_index(monitored, devices, name)) } else { name.to_owned() }
}

/// Mask a Tailscale IP when `on` (v4 → `100.x.x.x`, v6 → `fd7a:x:x`).
pub fn mask_ip(on: bool, ip: &str) -> String {
    match (on, ip.contains(':')) {
        (false, _) => ip.to_owned(),
        (true, false) => MASKED_IPV4.to_owned(),
        (true, true) => MASKED_IPV6.to_owned(),
    }
}

/// Mask a MagicDNS name when `on`, keeping the host alias readable:
/// `host-03.tailnet.example`.
pub fn mask_dns(on: bool, alias: &str, dns: &str) -> String {
    if on && !dns.is_empty() { format!("{alias}.{MASKED_TAILNET}") } else { dns.to_owned() }
}

/// Mask free text (tags, OS strings, remote errors) when `on`.
pub fn mask_text(on: bool, text: &str) -> String {
    if on && !text.is_empty() { MASKED_TEXT.to_owned() } else { text.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, dns: &str) -> TailnetDevice {
        TailnetDevice {
            id: name.into(),
            name: name.into(),
            host_name: name.into(),
            dns_name: dns.into(),
            os: "linux".into(),
            kind: "Linux server".into(),
            online: true,
            ips: vec!["100.64.0.1".into()],
            tags: vec![],
            last_seen: String::new(),
            active: true,
            is_self: false,
            ssh_host: dns.trim_end_matches('.').into(),
            supports_metrics: true,
            relay: None,
            cur_addr: None,
            connection_type: None,
            exit_node: None,
            exit_node_option: None,
            key_expiry: None,
            key_expired: None,
            rx_bytes: None,
            tx_bytes: None,
        }
    }

    #[test]
    fn monitored_hosts_get_aliases_by_their_index() {
        let monitored = vec!["nas.example.ts.net".to_owned(), "pve.example.ts.net".to_owned()];
        let devices = vec![device("pve", "pve.example.ts.net."), device("phone", "phone.example.ts.net.")];
        assert_eq!(mask_host(true, &monitored, &devices, "nas.example.ts.net"), "host-01");
        assert_eq!(mask_host(true, &monitored, &devices, "pve.example.ts.net"), "host-02");
        // Not monitored: after the monitored hosts, in tailnet order.
        assert_eq!(mask_host(true, &monitored, &devices, "phone.example.ts.net"), "host-03");
        assert_eq!(mask_host(true, &monitored, &devices, "phone"), "host-03");
        // Unknown names never collide with a known alias.
        assert_eq!(mask_host(true, &monitored, &devices, "ghost"), "host-05");
        // Privacy off shows the real name.
        assert_eq!(mask_host(false, &monitored, &devices, "nas.example.ts.net"), "nas.example.ts.net");
    }

    #[test]
    fn aliases_are_stable_across_calls() {
        let monitored = vec!["a".to_owned()];
        let devices = vec![device("b", "b.t.ts.net.")];
        let first = mask_host(true, &monitored, &devices, "b");
        assert_eq!(first, mask_host(true, &monitored, &devices, "b"));
    }

    #[test]
    fn ips_dns_and_text_are_masked_only_when_on() {
        assert_eq!(mask_ip(true, "100.101.12.4"), "100.x.x.x");
        assert_eq!(mask_ip(true, "fd7a:115c:a1e0::1"), "fd7a:x:x");
        assert_eq!(mask_ip(false, "100.101.12.4"), "100.101.12.4");
        assert_eq!(mask_dns(true, "host-02", "nas.tail4b2e9.ts.net"), "host-02.tailnet.example");
        assert_eq!(mask_dns(true, "host-02", ""), "");
        assert_eq!(mask_dns(false, "host-02", "nas.t.ts.net"), "nas.t.ts.net");
        assert_eq!(mask_text(true, "tag:server"), MASKED_TEXT);
        assert_eq!(mask_text(true, ""), "");
    }
}
