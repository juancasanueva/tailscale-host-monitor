//! Persistent app configuration, mute rules, and the snapshot cache.
//!
//! The config file keeps the reference selection schema
//! (`{version:1, monitoredHosts, activeHost, mutedHosts, mutedWarnings}`)
//! and adds this app's cadence and privacy settings. Parsing is lenient:
//! a wrong version or a non-array `monitoredHosts` yields defaults, and
//! malformed optional fields fall back individually.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::clock::now_iso8601;
use crate::js;
use crate::model::ServerSnapshot;

pub const CONFIG_VERSION: u64 = 1;
pub const CACHE_VERSION: u64 = 1;

/// Pseudo-host whose mute list holds tailnet-wide warnings.
pub const TAILNET_PSEUDO_HOST: &str = "__tailnet__";
/// Warning id for a failed `tailscale status` scan.
pub const TAILNET_ERROR_ID: &str = "tailnet-error";

pub const DEFAULT_HOST_SCAN_SECS: u64 = 30;
pub const HOST_SCAN_RANGE: RangeInclusive<u64> = 10..=3600;
pub const DEFAULT_TAILNET_SCAN_SECS: u64 = 300;
pub const TAILNET_SCAN_RANGE: RangeInclusive<u64> = 30..=3600;
pub const DEFAULT_ALL_HOSTS_SCAN_SECS: u64 = 300;
pub const ALL_HOSTS_SCAN_RANGE: RangeInclusive<u64> = 60..=86_400;
/// Cadence presets offered in settings (seconds); "Custom" is any other value.
pub const CADENCE_PRESETS: [u64; 7] = [15, 30, 60, 300, 900, 1800, 3600];
/// The reference writes the snapshot cache 500 ms after the last change.
pub const CACHE_WRITE_DEBOUNCE: Duration = Duration::from_millis(500);

const APP_DIR: &str = "TailscaleHostMonitor";

/// Muted hosts and per-host muted warning ids or patterns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MuteSet {
    /// Hosts whose whole roll-up is forced to pass.
    pub hosts: Vec<String>,
    /// Host → muted ids, legacy `container-<name>` ids, or `prefix*` patterns.
    pub warnings: BTreeMap<String, Vec<String>>,
}

/// `legacyWarningId`: `container-docker-<name>` was recorded as
/// `container-<name>` before runtimes were split; other ids have no legacy form.
pub fn legacy_warning_id(id: &str) -> Option<String> {
    id.strip_prefix("container-docker-").map(|name| format!("container-{name}"))
}

/// `matchesMutePattern`: an entry longer than one character ending in `*` is
/// a prefix pattern; a bare `*` is ignored (it would mute disk-full too).
pub fn matches_mute_pattern(entries: &[String], id: &str) -> bool {
    entries.iter().any(|entry| {
        entry.len() > 1 && entry.strip_suffix('*').is_some_and(|prefix| id.starts_with(prefix))
    })
}

fn remove_first(entries: &mut Vec<String>, value: &str) {
    if let Some(index) = entries.iter().position(|e| e == value) {
        entries.remove(index);
    }
}

impl MuteSet {
    fn ids(&self, host: &str) -> &[String] {
        self.warnings.get(host).map_or(&[], Vec::as_slice)
    }

    pub fn is_host_muted(&self, host: &str) -> bool {
        self.hosts.iter().any(|h| h == host)
    }

    /// `toggleHostMute`; returns whether the host is now muted. Empty hosts are ignored.
    pub fn toggle_host(&mut self, host: &str) -> bool {
        if host.is_empty() {
            return false;
        }
        if let Some(index) = self.hosts.iter().position(|h| h == host) {
            self.hosts.remove(index);
            false
        } else {
            self.hosts.push(host.to_owned());
            true
        }
    }

    /// `isWarningMuted`: exact id, legacy id, or prefix pattern. Host-level
    /// mutes are separate ([`MuteSet::is_host_muted`]).
    pub fn is_muted(&self, host: &str, id: &str) -> bool {
        let ids = self.ids(host);
        ids.iter().any(|e| e == id)
            || legacy_warning_id(id).is_some_and(|legacy| ids.contains(&legacy))
            || matches_mute_pattern(ids, id)
    }

    /// `isPatternMuted`: muted only through a `prefix*` pattern.
    pub fn is_pattern_muted(&self, host: &str, id: &str) -> bool {
        let ids = self.ids(host);
        if id.is_empty() || ids.iter().any(|e| e == id) {
            return false;
        }
        if legacy_warning_id(id).is_some_and(|legacy| ids.contains(&legacy)) {
            return false;
        }
        matches_mute_pattern(ids, id)
    }

    /// `toggleWarningMute`; returns whether `id` is muted afterwards.
    ///
    /// Unmuting removes the exact entry and its legacy form. An id muted only
    /// by a pattern is never recorded (it could not be unmuted from the card).
    /// Empty host or id is ignored.
    pub fn toggle(&mut self, host: &str, id: &str) -> bool {
        if host.is_empty() || id.is_empty() {
            return self.is_muted(host, id);
        }
        let mut next = self.ids(host).to_vec();
        let legacy = legacy_warning_id(id);
        let has_exact = next.iter().any(|e| e == id);
        let has_legacy = legacy.as_ref().is_some_and(|l| next.contains(l));
        if has_exact || has_legacy {
            remove_first(&mut next, id);
            if let Some(legacy) = &legacy {
                remove_first(&mut next, legacy);
            }
        } else if self.is_muted(host, id) {
            return true;
        } else {
            next.push(id.to_owned());
        }
        if next.is_empty() {
            self.warnings.remove(host);
        } else {
            self.warnings.insert(host.to_owned(), next);
        }
        self.is_muted(host, id)
    }

    /// `muteIssues`: record each `(host, id)` not already muted. Returns
    /// whether anything changed.
    pub fn mute_all<'a>(&mut self, items: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
        let mut changed = false;
        for (host, id) in items {
            if host.is_empty() || id.is_empty() || self.is_muted(host, id) {
                continue;
            }
            let entries = self.warnings.entry(host.to_owned()).or_default();
            if !entries.iter().any(|e| e == id) {
                entries.push(id.to_owned());
                changed = true;
            }
        }
        changed
    }

    pub fn is_tailnet_error_muted(&self) -> bool {
        self.is_muted(TAILNET_PSEUDO_HOST, TAILNET_ERROR_ID)
    }
}

/// App configuration persisted as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value", into = "Value")]
pub struct AppConfig {
    /// Monitored hosts in the user's custom Fleet order.
    pub monitored_hosts: Vec<String>,
    /// Host shown in the Host cockpit; empty when none.
    pub active_host: String,
    pub mutes: MuteSet,
    pub host_scan_secs: u64,
    pub tailnet_scan_secs: u64,
    pub all_hosts_scan_secs: u64,
    pub privacy_mode: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            monitored_hosts: Vec::new(),
            active_host: String::new(),
            mutes: MuteSet::default(),
            host_scan_secs: DEFAULT_HOST_SCAN_SECS,
            tailnet_scan_secs: DEFAULT_TAILNET_SCAN_SECS,
            all_hosts_scan_secs: DEFAULT_ALL_HOSTS_SCAN_SECS,
            privacy_mode: false,
        }
    }
}

/// `array.map(String).filter(nonEmpty, unique)` as `loadSelection` does for
/// mute lists.
fn unique_strings(items: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in items.iter().map(js::string) {
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// `parseInt(text, 10)`: leading whitespace, optional sign, decimal digits.
fn parse_int(text: &str) -> Option<f64> {
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1.0, &text[1..]),
        Some(b'+') => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<f64>().ok().map(|n| sign * n)
}

/// `boundedInt(setting(key, default), min, max)`: a missing or null value is
/// `default`; otherwise `parseInt(String(value))` clamped, NaN → minimum.
fn interval(value: Option<&Value>, default: u64, range: &RangeInclusive<u64>) -> u64 {
    let (min, max) = (*range.start(), *range.end());
    match value {
        None | Some(Value::Null) => default,
        Some(value) => match parse_int(&js::string(value)) {
            Some(n) => n.clamp(min as f64, max as f64) as u64,
            None => min,
        },
    }
}

impl From<Value> for AppConfig {
    fn from(value: Value) -> Self {
        let defaults = Self::default();
        let field = |key: &str| value.get(key);
        let version_ok = field("version").and_then(Value::as_f64) == Some(CONFIG_VERSION as f64);
        if !version_ok || !field("monitoredHosts").is_some_and(Value::is_array) {
            return defaults;
        }
        let monitored_hosts: Vec<String> = match field("monitoredHosts") {
            Some(Value::Array(items)) => {
                items.iter().map(js::string).filter(|host| !host.trim().is_empty()).collect()
            }
            _ => Vec::new(),
        };
        let warnings = match field("mutedWarnings") {
            Some(Value::Object(map)) => map
                .iter()
                .filter_map(|(host, ids)| match ids {
                    Value::Array(items) => Some((host.clone(), unique_strings(items))),
                    _ => None,
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        let hosts = match field("mutedHosts") {
            Some(Value::Array(items)) => unique_strings(items),
            _ => Vec::new(),
        };
        let saved_active = js::string_or(field("activeHost"), "");
        let active_host = if monitored_hosts.contains(&saved_active) {
            saved_active
        } else {
            monitored_hosts.first().cloned().unwrap_or_default()
        };
        Self {
            monitored_hosts,
            active_host,
            mutes: MuteSet { hosts, warnings },
            host_scan_secs: interval(field("hostScanSecs"), DEFAULT_HOST_SCAN_SECS, &HOST_SCAN_RANGE),
            tailnet_scan_secs: interval(field("tailnetScanSecs"), DEFAULT_TAILNET_SCAN_SECS, &TAILNET_SCAN_RANGE),
            all_hosts_scan_secs: interval(
                field("allHostsScanSecs"),
                DEFAULT_ALL_HOSTS_SCAN_SECS,
                &ALL_HOSTS_SCAN_RANGE,
            ),
            privacy_mode: field("privacyMode").and_then(Value::as_bool).unwrap_or(defaults.privacy_mode),
        }
    }
}

impl From<AppConfig> for Value {
    fn from(config: AppConfig) -> Self {
        let warnings: Map<String, Value> =
            config.mutes.warnings.into_iter().map(|(host, ids)| (host, json!(ids))).collect();
        json!({
            "version": CONFIG_VERSION,
            "monitoredHosts": config.monitored_hosts,
            "activeHost": config.active_host,
            "mutedHosts": config.mutes.hosts,
            "mutedWarnings": warnings,
            "hostScanSecs": config.host_scan_secs,
            "tailnetScanSecs": config.tailnet_scan_secs,
            "allHostsScanSecs": config.all_hosts_scan_secs,
            "privacyMode": config.privacy_mode,
        })
    }
}

impl AppConfig {
    /// Lenient parse; invalid input yields defaults.
    pub fn from_value(value: Value) -> Self {
        value.into()
    }

    /// Lenient parse of file contents; invalid JSON yields defaults.
    pub fn from_json_str(text: &str) -> Self {
        serde_json::from_str::<Value>(text).map(Self::from).unwrap_or_default()
    }

    /// Read the config at `path`; a missing or unreadable file yields defaults.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path).map(|text| Self::from_json_str(&text)).unwrap_or_default()
    }

    /// Write the config atomically (temp file in the same directory, then rename).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(&Value::from(self.clone())).map_err(io::Error::other)?;
        text.push('\n');
        write_atomic(path, text.as_bytes(), None)
    }
}

fn home_join(parts: &[&str]) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    let mut path = PathBuf::from(home);
    path.extend(parts);
    Some(path)
}

/// `~/.config/TailscaleHostMonitor/config.json`; `None` without `HOME`.
///
/// Fixed under `HOME` on purpose: `$XDG_CONFIG_HOME` is not honoured because
/// an app opened from Finder does not see shell variables, so the file would
/// differ by how the app was launched.
pub fn default_config_path() -> Option<PathBuf> {
    home_join(&[".config", APP_DIR, "config.json"])
}

/// Where versions up to 1.0.1 kept the config: `~/Library/Application Support/TailscaleHostMonitor/config.json`.
pub fn legacy_config_path() -> Option<PathBuf> {
    home_join(&["Library", "Application Support", APP_DIR, "config.json"])
}

/// Move a config from `old` to `new` when `new` does not exist yet.
///
/// Returns `Ok(true)` when the file was moved and `Ok(false)` when there was
/// nothing to do (no old file, or a config already exists at `new`, which is
/// never overwritten). The old file's directory is removed if it is left
/// empty. When the rename fails (e.g. a `~/.config` symlinked to another
/// file system) the move falls back to [`copy_then_remove`].
///
/// An `Err` means no config exists at `new`, so the caller can keep using
/// `old`; once a complete copy exists at `new` the result is `Ok(true)`.
pub fn migrate_legacy_config(old: &Path, new: &Path) -> io::Result<bool> {
    if new.symlink_metadata().is_ok() || !old.is_file() {
        return Ok(false);
    }
    if let Some(dir) = new.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    if fs::rename(old, new).is_err() {
        if new.symlink_metadata().is_ok() {
            return Ok(false); // another instance moved it first: use that file
        }
        copy_then_remove(old, new)?;
    }
    if let Some(dir) = old.parent() {
        let _ = fs::remove_dir(dir); // only succeeds when empty
    }
    Ok(true)
}

/// Copy `old` to `new` atomically with the same permission bits, then remove
/// `old`. Fails only when the copy fails (nothing is written at `new`); a
/// failed removal leaves a stale duplicate at `old` but the move counts as
/// done, so the caller never splits edits across two files.
pub fn copy_then_remove(old: &Path, new: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = fs::metadata(old)?.permissions().mode() & 0o777;
    let bytes = fs::read(old)?;
    write_atomic(new, &bytes, Some(mode))?;
    let _ = fs::remove_file(old);
    Ok(())
}

/// `~/Library/Caches/TailscaleHostMonitor/snapshots.json`; `None` without `HOME`.
pub fn default_cache_path() -> Option<PathBuf> {
    home_join(&["Library", "Caches", APP_DIR, "snapshots.json"])
}

/// Write `bytes` to a sibling temp file, then rename it over `path`.
/// `mode` (Unix permission bits) is applied to the temp file before rename.
fn write_atomic(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path.file_name().ok_or_else(|| io::Error::other("config path has no file name"))?;
    static NEXT_TMP: AtomicUsize = AtomicUsize::new(0);
    let tmp = dir.join(format!(
        ".{}.tmp-{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        let mut file = options.open(&tmp)?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            // The creation mode is masked by the umask, so set it explicitly.
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Read the snapshot cache; wrong version, garbage, or a missing file yields
/// an empty map, and malformed entries are skipped.
pub fn load_cache(path: &Path) -> BTreeMap<String, ServerSnapshot> {
    let Ok(text) = fs::read_to_string(path) else { return BTreeMap::new() };
    let Ok(value) = serde_json::from_str::<Value>(&text) else { return BTreeMap::new() };
    if value.get("version").and_then(Value::as_f64) != Some(CACHE_VERSION as f64) {
        return BTreeMap::new();
    }
    match value.get("snapshots") {
        Some(Value::Object(map)) => map
            .iter()
            .filter(|(_, snap)| snap.get("schemaVersion").and_then(Value::as_f64) == Some(1.0))
            .filter_map(|(host, snap)| {
                serde_json::from_value::<ServerSnapshot>(snap.clone()).ok().map(|s| (host.clone(), s))
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// Write `{version:1, savedAt, snapshots}` (2-space JSON plus newline)
/// atomically with mode 0600, keeping only `schemaVersion == 1` snapshots.
pub fn save_cache(path: &Path, snapshots: &BTreeMap<String, ServerSnapshot>) -> io::Result<()> {
    let kept: BTreeMap<&String, &ServerSnapshot> =
        snapshots.iter().filter(|(_, snap)| snap.schema_version == 1).collect();
    let body = json!({
        "version": CACHE_VERSION,
        "savedAt": now_iso8601(),
        "snapshots": kept,
    });
    let mut text = serde_json::to_string_pretty(&body).map_err(io::Error::other)?;
    text.push('\n');
    write_atomic(path, text.as_bytes(), Some(0o600))
}
