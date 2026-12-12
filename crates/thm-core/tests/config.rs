//! Config schema, cadence settings, mute matching, and the snapshot cache
//! (reference-behavior.md §3 and §6).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};
use thm_core::config::{
    copy_then_remove, default_cache_path, default_config_path, legacy_config_path, load_cache, migrate_legacy_config,
    save_cache,
    AppConfig, MuteSet, TAILNET_ERROR_ID, TAILNET_PSEUDO_HOST,
};
use thm_core::model::ServerSnapshot;

/// Fresh scratch directory under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "thm-core-config-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn snapshot(host: &str) -> ServerSnapshot {
    ServerSnapshot {
        schema_version: 1,
        generated_at: "2027-01-15T08:00:00.000Z".into(),
        ssh_host: host.into(),
        host: None,
        containers: vec![],
        error: "offline".into(),
        rtt_ms: Some(12),
        partial: None,
    }
}

// ---- schema ----

#[test]
fn defaults_match_reference_cadences() {
    let config = AppConfig::default();
    assert!(config.monitored_hosts.is_empty());
    assert_eq!(config.active_host, "");
    assert!(config.mutes.hosts.is_empty() && config.mutes.warnings.is_empty());
    assert_eq!(config.host_scan_secs, 30);
    assert_eq!(config.tailnet_scan_secs, 300);
    assert_eq!(config.all_hosts_scan_secs, 300);
    assert!(!config.privacy_mode);
}

#[test]
fn serializes_reference_schema_with_app_settings() {
    let mut config = AppConfig {
        monitored_hosts: vec!["alpha".into(), "beta".into()],
        active_host: "beta".into(),
        host_scan_secs: 60,
        privacy_mode: true,
        ..AppConfig::default()
    };
    config.mutes.toggle_host("beta");
    config.mutes.toggle("alpha", "disk-/");
    let value = serde_json::to_value(&config).unwrap();
    assert_eq!(
        value,
        json!({
            "version": 1,
            "monitoredHosts": ["alpha", "beta"],
            "activeHost": "beta",
            "mutedHosts": ["beta"],
            "mutedWarnings": {"alpha": ["disk-/"]},
            "hostScanSecs": 60,
            "tailnetScanSecs": 300,
            "allHostsScanSecs": 300,
            "privacyMode": true
        })
    );
    assert_eq!(serde_json::from_value::<AppConfig>(value).unwrap(), config);
}

#[test]
fn save_then_load_round_trips_atomically() {
    let scratch = Scratch::new();
    let path = scratch.0.join("nested/config.json");
    let mut config = AppConfig {
        monitored_hosts: vec!["alpha".into()],
        active_host: "alpha".into(),
        tailnet_scan_secs: 120,
        all_hosts_scan_secs: 900,
        ..AppConfig::default()
    };
    config.mutes.toggle("alpha", "container-docker-*");
    config.save(&path).unwrap();
    assert_eq!(AppConfig::load(&path), config);
    let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(leftovers, vec![std::ffi::OsString::from("config.json")], "no temp file left behind");
}

#[test]
fn wrong_version_or_non_array_monitored_hosts_falls_back_to_defaults() {
    let defaults = AppConfig::default();
    let v2 = json!({"version": 2, "monitoredHosts": ["alpha"], "activeHost": "alpha"});
    assert_eq!(AppConfig::from_value(v2), defaults);
    let missing_version = json!({"monitoredHosts": ["alpha"]});
    assert_eq!(AppConfig::from_value(missing_version), defaults);
    let not_array = json!({"version": 1, "monitoredHosts": "alpha", "activeHost": "alpha"});
    assert_eq!(AppConfig::from_value(not_array), defaults);
    assert_eq!(AppConfig::from_json_str("{not json"), defaults);
    assert_eq!(AppConfig::from_value(Value::Null), defaults);
}

#[test]
fn missing_file_loads_defaults() {
    let scratch = Scratch::new();
    assert_eq!(AppConfig::load(&scratch.0.join("absent.json")), AppConfig::default());
}

#[test]
fn reference_file_without_app_settings_loads_with_default_cadences() {
    let config = AppConfig::from_value(json!({
        "version": 1,
        "monitoredHosts": ["alpha", 7, "", "  ", "beta", "alpha"],
        "activeHost": "beta",
        "mutedHosts": ["gamma", "", "gamma", 5],
        "mutedWarnings": {"alpha": ["cpu", 3, "cpu", ""], "beta": "nope", "delta": []}
    }));
    // loadSelection: map(String), drop blank hosts, no dedupe for monitored hosts.
    assert_eq!(config.monitored_hosts, vec!["alpha", "7", "beta", "alpha"]);
    assert_eq!(config.active_host, "beta");
    assert_eq!(config.mutes.hosts, vec!["gamma", "5"]);
    assert_eq!(
        config.mutes.warnings,
        BTreeMap::from([
            ("alpha".to_owned(), vec!["cpu".to_owned(), "3".to_owned()]),
            ("delta".to_owned(), vec![]),
        ])
    );
    assert_eq!((config.host_scan_secs, config.tailnet_scan_secs, config.all_hosts_scan_secs), (30, 300, 300));
}

#[test]
fn active_host_falls_back_to_first_monitored_host() {
    let load = |active: Value, hosts: Value| {
        AppConfig::from_value(json!({"version": 1, "monitoredHosts": hosts, "activeHost": active})).active_host
    };
    assert_eq!(load(json!("gone"), json!(["alpha", "beta"])), "alpha");
    assert_eq!(load(json!(null), json!(["alpha"])), "alpha");
    assert_eq!(load(json!("beta"), json!([])), "");
}

#[test]
fn scan_intervals_clamp_to_reference_ranges() {
    let load = |host: Value, tailnet: Value, all: Value| {
        let c = AppConfig::from_value(json!({
            "version": 1, "monitoredHosts": [],
            "hostScanSecs": host, "tailnetScanSecs": tailnet, "allHostsScanSecs": all
        }));
        (c.host_scan_secs, c.tailnet_scan_secs, c.all_hosts_scan_secs)
    };
    assert_eq!(load(json!(5), json!(1), json!(10)), (10, 30, 60));
    assert_eq!(load(json!(10), json!(30), json!(60)), (10, 30, 60));
    assert_eq!(load(json!(3600), json!(3600), json!(86400)), (3600, 3600, 86400));
    assert_eq!(load(json!(99999), json!(4000), json!(100000)), (3600, 3600, 86400));
    // boundedInt: parseInt(String(v)); NaN → minimum. Missing or null → default.
    assert_eq!(load(json!("fast"), json!(null), json!(-5)), (10, 300, 60));
    assert_eq!(load(json!(45.9), json!("120s"), json!(true)), (45, 120, 60));
}

// ---- mute matching ----

#[test]
fn mute_matches_exact_ids_per_host() {
    let mut mutes = MuteSet::default();
    mutes.toggle("alpha", "disk-/");
    assert!(mutes.is_muted("alpha", "disk-/"));
    assert!(!mutes.is_muted("alpha", "disk-/srv"));
    assert!(!mutes.is_muted("beta", "disk-/"));
}

#[test]
fn legacy_container_id_matches_docker_runtime_id() {
    let mut mutes = MuteSet::default();
    mutes.warnings.insert("alpha".into(), vec!["container-web".into()]);
    assert!(mutes.is_muted("alpha", "container-docker-web"));
    assert!(mutes.is_muted("alpha", "container-web"));
    assert!(!mutes.is_muted("alpha", "container-podman-web"));
}

#[test]
fn trailing_star_is_a_prefix_pattern_and_bare_star_is_ignored() {
    let mut mutes = MuteSet::default();
    mutes.warnings.insert("alpha".into(), vec!["container-docker-web*".into(), "*".into()]);
    assert!(mutes.is_muted("alpha", "container-docker-web1"));
    assert!(mutes.is_muted("alpha", "container-docker-web"));
    assert!(!mutes.is_muted("alpha", "container-docker-db"));
    assert!(!mutes.is_muted("alpha", "cpu"), "bare * mutes nothing");
}

#[test]
fn tailnet_error_mute_uses_pseudo_host() {
    assert_eq!((TAILNET_PSEUDO_HOST, TAILNET_ERROR_ID), ("__tailnet__", "tailnet-error"));
    let mut mutes = MuteSet::default();
    assert!(!mutes.is_tailnet_error_muted());
    mutes.toggle(TAILNET_PSEUDO_HOST, TAILNET_ERROR_ID);
    assert!(mutes.is_tailnet_error_muted());
}

#[test]
fn toggle_adds_and_removes_exact_ids() {
    let mut mutes = MuteSet::default();
    assert!(mutes.toggle("alpha", "cpu"));
    assert_eq!(mutes.warnings["alpha"], vec!["cpu"]);
    assert!(!mutes.toggle("alpha", "cpu"));
    assert!(!mutes.is_muted("alpha", "cpu"));
    assert!(!mutes.warnings.contains_key("alpha"), "empty host lists are dropped");
}

#[test]
fn toggle_never_records_an_id_covered_by_a_pattern() {
    let mut mutes = MuteSet::default();
    mutes.toggle("alpha", "container-docker-*");
    assert!(mutes.toggle("alpha", "container-docker-web"), "still muted by the pattern");
    assert_eq!(mutes.warnings["alpha"], vec!["container-docker-*"]);

    assert!(mutes.is_pattern_muted("alpha", "container-docker-web"));
    assert!(!mutes.is_pattern_muted("alpha", "container-docker-*"), "exact entry is not a pattern mute");
    assert!(!mutes.is_pattern_muted("alpha", "cpu"));
}

#[test]
fn unmuting_clears_the_legacy_entry_too() {
    let mut legacy = MuteSet::default();
    legacy.warnings.insert("alpha".into(), vec!["container-web".into(), "cpu".into()]);
    assert!(!legacy.is_pattern_muted("alpha", "container-docker-web"));
    assert!(!legacy.toggle("alpha", "container-docker-web"));
    assert!(!legacy.is_muted("alpha", "container-docker-web"));
    assert_eq!(legacy.warnings["alpha"], vec!["cpu"]);

    let mut both = MuteSet::default();
    both.warnings.insert("alpha".into(), vec!["container-docker-web".into(), "container-web".into()]);
    assert!(!both.toggle("alpha", "container-docker-web"));
    assert!(!both.warnings.contains_key("alpha"));
}

#[test]
fn toggles_ignore_empty_host_or_id() {
    let mut mutes = MuteSet::default();
    assert!(!mutes.toggle("", "cpu"));
    assert!(!mutes.toggle("alpha", ""));
    assert!(!mutes.toggle_host(""));
    assert_eq!(mutes, MuteSet::default());
}

#[test]
fn mute_all_records_only_uncovered_ids() {
    let mut mutes = MuteSet::default();
    mutes.warnings.insert("alpha".into(), vec!["container-docker-*".into()]);
    let changed = mutes.mute_all([
        ("alpha", "container-docker-web"),
        ("alpha", "disk-/"),
        ("beta", "cpu"),
        ("beta", "cpu"),
        ("", "cpu"),
        ("beta", ""),
    ]);
    assert!(changed);
    assert_eq!(mutes.warnings["alpha"], vec!["container-docker-*", "disk-/"]);
    assert_eq!(mutes.warnings["beta"], vec!["cpu"]);
    assert!(!mutes.mute_all([("beta", "cpu")]));
}

#[test]
fn host_mute_toggles() {
    let mut mutes = MuteSet::default();
    assert!(mutes.toggle_host("alpha"));
    assert!(mutes.is_host_muted("alpha"));
    assert!(!mutes.is_host_muted("beta"));
    assert!(!mutes.toggle_host("alpha"));
    assert!(!mutes.is_host_muted("alpha"));
    assert!(mutes.hosts.is_empty());
}

// ---- snapshot cache ----

#[test]
fn snapshot_cache_round_trips_with_owner_only_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let path = scratch.0.join("cache/snapshots.json");
    let snapshots = BTreeMap::from([("alpha".to_owned(), snapshot("alpha")), ("beta".to_owned(), snapshot("beta"))]);
    save_cache(&path, &snapshots).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(load_cache(&path), snapshots);

    let raw: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["version"], json!(1));
    assert!(raw["savedAt"].as_str().is_some_and(|s| s.ends_with('Z')));
    assert_eq!(raw["snapshots"]["alpha"]["sshHost"], json!("alpha"));

    // Rewriting keeps 0600 too.
    save_cache(&path, &BTreeMap::new()).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(load_cache(&path).is_empty());
}

#[test]
fn snapshot_cache_with_wrong_version_or_garbage_is_empty() {
    let scratch = Scratch::new();
    let path = scratch.0.join("snapshots.json");
    fs::write(&path, json!({"version": 2, "savedAt": "x", "snapshots": {"alpha": snapshot("alpha")}}).to_string())
        .unwrap();
    assert!(load_cache(&path).is_empty());
    fs::write(&path, "garbage").unwrap();
    assert!(load_cache(&path).is_empty());
    assert!(load_cache(&scratch.0.join("absent.json")).is_empty());
    // A malformed entry or one with schemaVersion != 1 is skipped, valid ones survive.
    let old = ServerSnapshot { schema_version: 2, ..snapshot("old") };
    fs::write(
        &path,
        json!({"version": 1, "savedAt": "x", "snapshots": {"alpha": snapshot("alpha"), "bad": 3, "old": old}}).to_string(),
    )
    .unwrap();
    assert_eq!(load_cache(&path).keys().collect::<Vec<_>>(), vec!["alpha"]);
}

#[test]
fn snapshot_cache_write_keeps_only_schema_version_1_as_pretty_json() {
    let scratch = Scratch::new();
    let path = scratch.0.join("snapshots.json");
    let old = ServerSnapshot { schema_version: 2, ..snapshot("old") };
    save_cache(&path, &BTreeMap::from([("alpha".to_owned(), snapshot("alpha")), ("old".to_owned(), old)])).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("{\n  \"version\": 1,\n  \"savedAt\": "), "{text}");
    assert!(text.ends_with("}\n"));
    assert_eq!(load_cache(&path).keys().collect::<Vec<_>>(), vec!["alpha"]);
}

#[test]
fn config_file_is_two_space_json_with_trailing_newline() {
    let scratch = Scratch::new();
    let path = scratch.0.join("config.json");
    AppConfig::default().save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("{\n  \"version\": 1,\n  \"monitoredHosts\": [],\n  \"activeHost\": \"\","), "{text}");
    assert!(text.ends_with("}\n"));
}

#[test]
fn config_lives_in_dot_config_and_the_cache_stays_in_library_caches() {
    if let Some(path) = default_config_path() {
        assert!(path.ends_with(".config/TailscaleHostMonitor/config.json"), "{path:?}");
    }
    if let Some(path) = legacy_config_path() {
        assert!(path.ends_with("Library/Application Support/TailscaleHostMonitor/config.json"), "{path:?}");
    }
    if let Some(path) = default_cache_path() {
        assert!(path.ends_with("Library/Caches/TailscaleHostMonitor/snapshots.json"), "{path:?}");
    }
}

const OLD_CONFIG: &str = "{\"version\":1,\"monitoredHosts\":[\"nas\"],\"privacyMode\":true}\n";

#[test]
fn a_legacy_config_is_moved_to_the_new_location() {
    let scratch = Scratch::new();
    let old = scratch.0.join("Library/Application Support/TailscaleHostMonitor/config.json");
    let new = scratch.0.join(".config/TailscaleHostMonitor/config.json");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();

    assert!(migrate_legacy_config(&old, &new).unwrap(), "reports that it moved the file");
    assert_eq!(fs::read_to_string(&new).unwrap(), OLD_CONFIG, "contents carried over byte for byte");
    assert!(!old.exists(), "the old file is gone");
    assert!(!old.parent().unwrap().exists(), "the emptied old directory is removed");
    let loaded = AppConfig::load(&new);
    assert_eq!(loaded.monitored_hosts, ["nas"]);
    assert!(loaded.privacy_mode);
}

#[test]
fn the_copy_fallback_keeps_contents_and_permissions_and_removes_the_old_file() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = Scratch::new();
    let old = scratch.0.join("old/config.json");
    let new = scratch.0.join("new/config.json");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();
    fs::set_permissions(&old, fs::Permissions::from_mode(0o600)).unwrap();

    copy_then_remove(&old, &new).unwrap();
    assert_eq!(fs::read_to_string(&new).unwrap(), OLD_CONFIG);
    assert_eq!(fs::metadata(&new).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!old.exists());
}

#[test]
fn a_failed_copy_writes_nothing_and_keeps_the_old_file() {
    let scratch = Scratch::new();
    let old = scratch.0.join("old/config.json");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();
    let blocker = scratch.0.join("file-not-dir");
    fs::write(&blocker, "x").unwrap();
    let new = blocker.join("config.json"); // parent is a file: the copy cannot be written

    assert!(copy_then_remove(&old, &new).is_err());
    assert!(migrate_legacy_config(&old, &new).is_err());
    assert_eq!(fs::read_to_string(&old).unwrap(), OLD_CONFIG, "the old config is intact");
}

#[test]
fn a_failed_removal_after_copy_counts_as_moved() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = Scratch::new();
    let old = scratch.0.join("old/config.json");
    let new = scratch.0.join("new/config.json");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();
    fs::set_permissions(&old, fs::Permissions::from_mode(0o640)).unwrap();
    // A read-only old directory makes both the rename and the removal fail.
    fs::set_permissions(old.parent().unwrap(), fs::Permissions::from_mode(0o555)).unwrap();
    let moved = migrate_legacy_config(&old, &new);
    fs::set_permissions(old.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();

    assert!(moved.unwrap(), "a complete copy exists, so the app must use it");
    assert_eq!(fs::read_to_string(&new).unwrap(), OLD_CONFIG);
    assert_eq!(fs::metadata(&new).unwrap().permissions().mode() & 0o777, 0o640);
    assert!(old.exists(), "the stale old file could not be removed");
    assert!(!migrate_legacy_config(&old, &new).unwrap(), "a relaunch keeps using the new file");
}

#[test]
fn an_unwritable_dot_config_fails_and_keeps_the_old_file() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = Scratch::new();
    let old = scratch.0.join("old/config.json");
    let dot_config = scratch.0.join(".config");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();
    fs::create_dir_all(&dot_config).unwrap();
    fs::set_permissions(&dot_config, fs::Permissions::from_mode(0o555)).unwrap();
    let result = migrate_legacy_config(&old, &dot_config.join("TailscaleHostMonitor/config.json"));
    fs::set_permissions(&dot_config, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&old).unwrap(), OLD_CONFIG, "the old config is intact");
}

#[test]
fn a_dangling_symlink_at_the_new_path_is_never_replaced() {
    let scratch = Scratch::new();
    let old = scratch.0.join("old/config.json");
    let new = scratch.0.join("new/config.json");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("nowhere"), &new).unwrap();

    assert!(!migrate_legacy_config(&old, &new).unwrap());
    assert_eq!(fs::read_to_string(&old).unwrap(), OLD_CONFIG);
}

#[test]
fn an_existing_new_config_is_never_overwritten() {
    let scratch = Scratch::new();
    let old = scratch.0.join("old/config.json");
    let new = scratch.0.join("new/config.json");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    fs::write(&old, OLD_CONFIG).unwrap();
    fs::write(&new, "{\"monitoredHosts\":[\"kept\"]}\n").unwrap();

    assert!(!migrate_legacy_config(&old, &new).unwrap(), "nothing moved");
    assert_eq!(fs::read_to_string(&new).unwrap(), "{\"monitoredHosts\":[\"kept\"]}\n");
    assert_eq!(fs::read_to_string(&old).unwrap(), OLD_CONFIG, "the old file is left alone");
}

#[test]
fn without_a_legacy_config_nothing_happens() {
    let scratch = Scratch::new();
    let new = scratch.0.join("new/config.json");
    assert!(!migrate_legacy_config(&scratch.0.join("missing/config.json"), &new).unwrap());
    assert!(!new.exists());
    assert!(!scratch.0.join("new").exists(), "no empty directory is created");
}
