//! About (T9, artboard `aboutView`): app card, Tailscale daemon status,
//! fleet counts, cadence settings, privacy note, shortcut reference and
//! credits. Two columns on wide windows, one column on narrow ones.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::Path;

use thm_ui::{Button, ButtonCustomVariant, IconName, Switch, Tooltip, truncated};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use thm_core::config::{self, AppConfig, CADENCE_PRESETS};
use thm_core::health::Level;

use crate::app_view::AppView;
use crate::keys::SHORTCUT_HELP;
use crate::state::{AppState, View};
use crate::theme::{self, ChipKind, ControlSize as _, h_row};
use crate::views::panel;
use crate::{format, privacy};

/// Content width below which the two columns stack (artboard `@media`).
const TWO_COLUMN_MIN_W: f32 = 760.;

pub struct AboutView {}

impl AboutView {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {}
    }

    pub fn render(&mut self, state: &AppState, window: &mut Window, cx: &mut Context<AppView>) -> AnyElement {
        let content_w = f32::from(window.viewport_size().width) - theme::SIDEBAR_W - 40.;
        let left = column().child(app_card(state, cx)).child(status_panel(state, cx)).child(cadence_panel(state, cx));
        let right = column().child(shortcuts_panel()).child(privacy_panel(state, cx));
        if content_w >= TWO_COLUMN_MIN_W {
            h_row().items_start().gap(px(12.)).child(left).child(right).into_any_element()
        } else {
            column().child(left).child(right).into_any_element()
        }
    }
}

// ---- pure helpers (tested) ----

/// Tailscale daemon card values.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DaemonStatus {
    level: Level,
    /// `Running · v1.104.2`.
    headline: String,
    /// `10 nodes in tail1234.ts.net`, the scan error, or a loading hint.
    detail: String,
}

/// Status of a `BackendState` string: `Running` passes, login/stop states
/// warn, `Starting`/empty are unknown.
fn backend_level(backend_state: &str) -> Level {
    match backend_state {
        "Running" => Level::Pass,
        "" | "NoState" | "Starting" => Level::Unknown,
        _ => Level::Warn,
    }
}

/// `1.104.2-t1234-gabcd` → `1.104.2` (artboard shows the release only).
fn short_version(version: &str) -> &str {
    let version = version.trim().trim_start_matches('v');
    version.split('-').next().unwrap_or(version)
}

/// Daemon card from the latest scan. `tailnet` is already privacy-masked;
/// `error` is masked here when `privacy` is on.
fn daemon_status(
    scanned: bool,
    error: &str,
    backend_state: Option<&str>,
    version: Option<&str>,
    nodes: usize,
    tailnet: &str,
    privacy: bool,
) -> DaemonStatus {
    let version_text = match version.map(short_version).filter(|v| !v.is_empty()) {
        Some(v) => format!("v{v}"),
        None => "version unknown".to_owned(),
    };
    if !error.is_empty() {
        return DaemonStatus {
            level: Level::Fail,
            headline: format!("Unavailable · {version_text}"),
            detail: privacy::mask_text(privacy, error),
        };
    }
    let Some(state) = backend_state.filter(|_| scanned) else {
        return DaemonStatus {
            level: Level::Unknown,
            headline: "Reading tailnet…".to_owned(),
            detail: "Running tailscale status --json".to_owned(),
        };
    };
    let shown = if state.is_empty() { "Unknown state" } else { state };
    let noun = if nodes == 1 { "node" } else { "nodes" };
    DaemonStatus {
        level: backend_level(state),
        headline: format!("{shown} · {version_text}"),
        detail: format!("{nodes} {noun} in {tailnet}"),
    }
}

/// Monitored-fleet counts at each indicator level plus mutes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct FleetCounts {
    total: usize,
    online: usize,
    pass: usize,
    warn: usize,
    fail: usize,
    unknown: usize,
    /// Monitored hosts muted as a whole.
    muted_hosts: usize,
    /// Per-alert mute rules on monitored hosts (ids and patterns).
    muted_alerts: usize,
}

/// Fold `level_counts` (host roll-ups never idle/start, but those count as
/// calm) and the mute set into [`FleetCounts`].
fn fleet_counts(levels: &HashMap<Level, usize>, monitored: &[String], online: usize, cfg: &AppConfig) -> FleetCounts {
    let n = |level| levels.get(&level).copied().unwrap_or(0);
    let mutes = &cfg.mutes;
    FleetCounts {
        total: monitored.len(),
        online,
        pass: n(Level::Pass) + n(Level::Idle) + n(Level::Running),
        warn: n(Level::Warn),
        fail: n(Level::Fail),
        unknown: n(Level::Unknown),
        muted_hosts: monitored.iter().filter(|h| mutes.is_host_muted(h)).count(),
        muted_alerts: monitored.iter().map(|h| mutes.warnings.get(h).map_or(0, Vec::len)).sum(),
    }
}

/// Headline of the monitored-fleet stat.
fn fleet_headline(counts: &FleetCounts) -> String {
    if counts.total == 0 { "No hosts monitored".to_owned() } else { format!("{}/{} online", counts.online, counts.total) }
}

/// Mute summary: `1 host muted · 3 alert mutes`, or `No mutes`.
fn mutes_text(counts: &FleetCounts) -> String {
    let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match (counts.muted_hosts, counts.muted_alerts) {
        (0, 0) => "No mutes".to_owned(),
        (h, 0) => plural(h, "host muted", "hosts muted"),
        (0, a) => plural(a, "alert mute", "alert mutes"),
        (h, a) => format!("{} · {}", plural(h, "host muted", "hosts muted"), plural(a, "alert mute", "alert mutes")),
    }
}

/// The three configurable cadences (reference §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cadence {
    Host,
    Tailnet,
    AllHosts,
}

impl Cadence {
    const ALL: [Cadence; 3] = [Cadence::Host, Cadence::Tailnet, Cadence::AllHosts];

    fn label(self) -> &'static str {
        match self {
            Cadence::Host => "Selected host",
            Cadence::Tailnet => "Tailnet rescan",
            Cadence::AllHosts => "All-hosts sweep",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Cadence::Host => "about-cad-host",
            Cadence::Tailnet => "about-cad-tailnet",
            Cadence::AllHosts => "about-cad-all",
        }
    }

    fn range(self) -> RangeInclusive<u64> {
        match self {
            Cadence::Host => config::HOST_SCAN_RANGE,
            Cadence::Tailnet => config::TAILNET_SCAN_RANGE,
            Cadence::AllHosts => config::ALL_HOSTS_SCAN_RANGE,
        }
    }

    fn get(self, cfg: &AppConfig) -> u64 {
        match self {
            Cadence::Host => cfg.host_scan_secs,
            Cadence::Tailnet => cfg.tailnet_scan_secs,
            Cadence::AllHosts => cfg.all_hosts_scan_secs,
        }
    }

    fn set(self, cfg: &mut AppConfig, secs: u64) {
        match self {
            Cadence::Host => cfg.host_scan_secs = secs,
            Cadence::Tailnet => cfg.tailnet_scan_secs = secs,
            Cadence::AllHosts => cfg.all_hosts_scan_secs = secs,
        }
    }
}

/// Presets (15s … 1h) allowed by a cadence's range.
fn presets_for(range: &RangeInclusive<u64>) -> Vec<u64> {
    CADENCE_PRESETS.iter().copied().filter(|s| range.contains(s)).collect()
}

/// Compact preset label: `15s`, `1m`, `1h` (reference preset names).
fn preset_label(secs: u64) -> String {
    format::cadence(secs).replace(" min", "m").replace(' ', "")
}

/// Artboard cadence stat: (`Host 30 s · sweep 5 min`, `Tailnet rescan every 5 min`).
fn cadence_summary(cfg: &AppConfig) -> (String, String) {
    (
        format!("Host {} · sweep {}", format::cadence(cfg.host_scan_secs), format::cadence(cfg.all_hosts_scan_secs)),
        format!("Tailnet rescan every {}", format::cadence(cfg.tailnet_scan_secs)),
    )
}

/// `path` with the home directory abbreviated to `~` (no user name on screen).
fn tilde_path(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

// ---- rendering ----

fn column() -> Div {
    div().flex().flex_col().gap(px(12.)).flex_1().min_w_0()
}

/// Panel heading (artboard `.panel h2`).
fn heading(text: &str) -> Div {
    h_row().gap(px(8.)).mb(px(8.)).text_size(px(12.5)).font_weight(FontWeight(650.)).child(text.to_owned())
}

fn caption(text: impl Into<SharedString>) -> Div {
    div().text_size(px(theme::TEXT_SMALL)).text_color(theme::TX3).child(text.into())
}

/// App icon (artboard `APPICON`): rounded tile, pulse line, status dot.
fn app_icon(size: f32) -> Div {
    let s = size / 64.;
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded(px(14. * s))
        .border(px(2. * s))
        .border_color(theme::ACC_BD)
        .bg(theme::hex(0x182235))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let at = |x: f32, y: f32| point(o.x + px(x * s), o.y + px(y * s));
                    let mut line = PathBuilder::stroke(px(3.5 * s));
                    line.move_to(at(10., 38.));
                    for (x, y) in [(20., 38.), (25., 24.), (32., 46.), (38., 30.), (42., 38.), (54., 38.)] {
                        line.line_to(at(x, y));
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, theme::ACC);
                    }
                    let dot: Vec<_> = (0..24)
                        .map(|i| {
                            let t = i as f32 / 24. * std::f32::consts::TAU;
                            at(54. + 4. * t.cos(), 38. + 4. * t.sin())
                        })
                        .collect();
                    let mut fill = PathBuilder::fill();
                    fill.add_polygon(&dot, true);
                    if let Ok(path) = fill.build() {
                        window.paint_path(path, theme::PASS);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size(px(size)),
        )
}

fn app_card(state: &AppState, cx: &mut Context<AppView>) -> Div {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let config_line = match &state.config_path {
        Some(path) => tilde_path(path, home.as_deref()),
        None => "Config is in memory only (HOME is not set)".to_owned(),
    };
    let config_error = state.config_error.as_deref().map(|e| privacy::mask_text(state.privacy(), e));
    panel().child(
        h_row()
            .items_start()
            .gap(px(16.))
            .child(app_icon(56.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .mb(px(4.))
                            .child(format!("Tailscale Host Monitor {}", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(div().text_color(theme::TX2).mb(px(12.)).child(
                        "Agentless, read-only SSH telemetry for your tailnet. Collects Linux host vitals, \
                         ZFS and btrfs pools, Docker, Podman, KVM/libvirt and Proxmox guests in one SSH round trip.",
                    ))
                    .child(
                        h_row()
                            .gap(px(10.))
                            .min_w_0()
                            .child(
                                Button::new("about-open-config")
                                    .small()
                                    .control_sm()
                                    .icon(IconName::FileText)
                                    .label("Open config.json")
                                    .tooltip("Open config.json in your default editor (E)")
                                    .on_click(cx.listener(|this, _, window, cx| this.open_config(window, cx))),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_SMALL))
                                    .text_color(theme::TX3)
                                    .font_family("Menlo")
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(truncated(config_line)),
                            ),
                    )
                    .when_some(config_error, |el, error| {
                        el.child(
                            h_row()
                                .gap(px(6.))
                                .mt(px(8.))
                                .text_size(px(theme::TEXT_SMALL))
                                .text_color(theme::WARN)
                                .child(theme::glyph(Level::Warn, 11.))
                                .child(error),
                        )
                    }),
            ),
    )
}

/// One `dt`/`dd` cell of the artboard `.stats` grid.
fn stat(label: &str, value: impl IntoElement, sub: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .py(px(10.))
        .border_t_1()
        .border_color(theme::BD)
        .child(div().text_size(px(11.)).text_color(theme::TX3).child(label.to_owned()))
        .child(div().mt(px(2.)).font_weight(FontWeight::SEMIBOLD).child(value))
        .child(div().text_size(px(theme::TEXT_SMALL)).text_color(theme::TX3).child(sub))
}

/// Glyph + count + word, e.g. `▲ 1 warning` (never colour alone).
fn level_count(level: Level, n: usize) -> Div {
    h_row()
        .gap(px(4.))
        .flex_none()
        .child(theme::glyph(level, 10.))
        .child(div().text_color(if n > 0 { theme::TX2 } else { theme::TX3 }).child(format!("{n} {}", theme::status_word(level))))
}

fn status_panel(state: &AppState, cx: &mut Context<AppView>) -> Div {
    let tailnet = state.tailnet.as_ref();
    let daemon = daemon_status(
        state.initial_scan_complete || tailnet.is_some(),
        &state.tailnet_error,
        tailnet.map(|t| t.backend_state.as_str()),
        tailnet.and_then(|t| t.version.as_deref()),
        state.devices().len(),
        &state.display_tailnet_name(),
        state.privacy(),
    );
    let full_version: SharedString = tailnet
        .and_then(|t| t.version.clone())
        .map(|v| format!("tailscale {v}"))
        .unwrap_or_else(|| "Daemon version not reported".to_owned())
        .into();
    let daemon_cell = stat(
        "Tailscale daemon",
        h_row()
            .id("about-daemon")
            .gap(px(6.))
            .min_w_0()
            .child(theme::glyph(daemon.level, 11.))
            .child(div().overflow_hidden().child(truncated(daemon.headline)))
            .tooltip(move |window, cx| Tooltip::new(full_version.clone()).build(window, cx)),
        div().overflow_hidden().child(truncated(daemon.detail)),
    )
    .pr(px(12.));

    let counts = fleet_counts(&state.level_counts(), state.monitored(), state.online_count(), &state.config);
    let fleet_sub = if counts.total == 0 {
        h_row().mt(px(4.)).child(
            Button::new("about-to-nodes")
                .small()
                .control_sm()
                .icon(IconName::ArrowRight)
                .label("Choose machines in Nodes")
                .on_click(cx.listener(|this, _, _, cx| this.set_view(View::Nodes, cx))),
        )
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .mt(px(2.))
            .child(
                h_row()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .gap_y(px(3.))
                    .child(level_count(Level::Fail, counts.fail))
                    .child(level_count(Level::Warn, counts.warn))
                    .child(level_count(Level::Unknown, counts.unknown))
                    .child(level_count(Level::Pass, counts.pass)),
            )
            .child(
                h_row()
                    .gap(px(6.))
                    .when(counts.muted_hosts + counts.muted_alerts > 0, |el| el.child(theme::chip("Muted", ChipKind::Muted)))
                    .child(mutes_text(&counts)),
            )
            .when(!state.sweep.done, |el| {
                el.child(state.sweep.progress_text().unwrap_or_else(|| "Counts settle after the startup scan".to_owned()))
            })
    };
    let fleet_cell = stat("Monitored fleet", fleet_headline(&counts), fleet_sub);

    let (containers, vms) = state
        .monitored()
        .iter()
        .filter(|h| state.can_ssh(h))
        .filter_map(|h| state.host_summary(h))
        .fold((0, 0), |(c, v), s| (c + s.containers, v + s.vms));
    let workloads_cell =
        stat("Workloads", format!("{containers} containers · {vms} VMs"), "on online hosts".to_owned()).pr(px(12.));
    let (cad_main, cad_sub) = cadence_summary(&state.config);
    let cadence_cell = stat("Cadence", cad_main, cad_sub);

    panel()
        .child(heading("Status"))
        .child(h_row().items_start().child(daemon_cell).child(fleet_cell))
        .child(h_row().items_start().child(workloads_cell).child(cadence_cell))
}

fn cadence_row(kind: Cadence, cfg: &AppConfig, cx: &mut Context<AppView>) -> Div {
    let current = kind.get(cfg);
    let presets = presets_for(&kind.range());
    let custom = !presets.contains(&current);
    // Artboard `.seg`: inset track, pressed segment on `--s3` with a `--bd2` ring.
    let mut seg = h_row().id(kind.id()).flex_none().p(px(2.)).gap(px(2.)).rounded(px(7.)).bg(theme::BG).border_1().border_color(theme::BD);
    for secs in presets {
        let on = secs == current;
        let pressed = ButtonCustomVariant::new(cx).color(theme::S3).foreground(theme::TX).hover(theme::S3).active(theme::S3);
        seg = seg.child(
            Button::new((kind.id(), secs))
                .small()
                .segment_control()
                .ghost()
                .label(preset_label(secs))
                .selected(on)
                .when(on, |b| b.custom(pressed).border_1().border_color(theme::BD2))
                .tooltip(format!("{} every {}", kind.label(), format::cadence(secs)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.update_config(cx, |c| kind.set(c, secs));
                    this.announce(format!("{} every {}", kind.label(), format::cadence(secs)), window, cx);
                })),
        );
    }
    h_row()
        .gap(px(10.))
        .py(px(7.))
        .border_t_1()
        .border_color(theme::BD)
        .child(div().w(px(110.)).flex_none().text_color(theme::TX2).child(kind.label()))
        .child(seg)
        .when(custom, |el| el.child(theme::chip(&format!("Custom · {}", format::cadence(current)), ChipKind::Plain)))
}

fn cadence_panel(state: &AppState, cx: &mut Context<AppView>) -> Div {
    let mut body = panel().child(heading("Refresh cadence"));
    for kind in Cadence::ALL {
        body = body.child(cadence_row(kind, &state.config, cx));
    }
    body.child(caption("One SSH fetch at a time. Saved to config.json; custom values can be set there.").mt(px(4.)))
}

fn shortcuts_panel() -> Div {
    let rows = SHORTCUT_HELP.iter().enumerate().map(|(i, (key, what))| {
        h_row()
            .py(px(7.))
            .when(i > 0, |el| el.border_t_1().border_color(theme::BD))
            .child(h_row().w(px(96.)).flex_none().child(theme::kbd(key)))
            .child(div().flex_1().min_w_0().child(*what))
    });
    panel()
        .child(heading("Keyboard shortcuts"))
        .children(rows)
        .child(
            div()
                .mt(px(12.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(caption("Native macOS port of omarchy-server-status by nixfred (MIT)."))
                .child(caption("Agentless collector core by ryu.")),
        )
}

fn privacy_panel(state: &AppState, cx: &mut Context<AppView>) -> Div {
    let on = state.privacy();
    panel()
        .child(
            heading("Privacy mode").child(div().flex_1()).child(
                Switch::new("about-privacy")
                    .checked(on)
                    .label(if on { "On" } else { "Off" })
                    .tooltip("Toggle privacy mask (P)")
                    .on_click(cx.listener(|this, _: &bool, window, cx| this.toggle_privacy(window, cx))),
            ),
        )
        .child(div().text_color(theme::TX2).child(
            "Masks hostnames, IPs, DNS names, mount paths, workload names, unit names and remote errors in every \
             view, for screenshots and screen sharing. Numbers and statuses stay visible.",
        ))
        .child(
            h_row()
                .gap(px(6.))
                .mt(px(8.))
                .child(theme::kbd("P"))
                .child(caption(if on { "Masked now — press P to reveal" } else { "Press P anywhere to mask" })),
        )
}

#[cfg(test)]
mod tests {
    // Explicit imports: `super::*` would pull in gpui's `#[test]` macro.
    use std::collections::HashMap;
    use std::path::Path;

    use thm_core::config::{AppConfig, CADENCE_PRESETS};
    use thm_core::health::Level;

    use super::{
        Cadence, FleetCounts, SHORTCUT_HELP, backend_level, cadence_summary, daemon_status, fleet_counts, fleet_headline,
        mutes_text, preset_label, presets_for, privacy, short_version, tilde_path,
    };

    fn cfg_with(monitored: &[&str]) -> (AppConfig, Vec<String>) {
        let monitored: Vec<String> = monitored.iter().map(|s| (*s).to_owned()).collect();
        (AppConfig { monitored_hosts: monitored.clone(), ..AppConfig::default() }, monitored)
    }

    #[test]
    fn backend_states_map_to_levels() {
        assert_eq!(backend_level("Running"), Level::Pass);
        assert_eq!(backend_level("NeedsLogin"), Level::Warn);
        assert_eq!(backend_level("Stopped"), Level::Warn);
        assert_eq!(backend_level("Starting"), Level::Unknown);
        assert_eq!(backend_level(""), Level::Unknown);
    }

    #[test]
    fn versions_are_shortened_to_the_release() {
        assert_eq!(short_version("1.104.2-t3f1a2b3c4-g0123456789"), "1.104.2");
        assert_eq!(short_version("v1.90.0"), "1.90.0");
        assert_eq!(short_version(" 1.2.3 "), "1.2.3");
    }

    #[test]
    fn daemon_card_covers_running_loading_and_error() {
        let running = daemon_status(true, "", Some("Running"), Some("1.104.2-tX"), 10, "tail1.ts.net", false);
        assert_eq!(running.level, Level::Pass);
        assert_eq!(running.headline, "Running · v1.104.2");
        assert_eq!(running.detail, "10 nodes in tail1.ts.net");

        let one = daemon_status(true, "", Some("NeedsLogin"), None, 1, "Tailnet", false);
        assert_eq!(one.level, Level::Warn);
        assert_eq!(one.headline, "NeedsLogin · version unknown");
        assert_eq!(one.detail, "1 node in Tailnet");

        let loading = daemon_status(false, "", None, None, 0, "Tailnet", false);
        assert_eq!(loading.level, Level::Unknown);
        assert_eq!(loading.headline, "Reading tailnet…");

        let error = daemon_status(true, "tailscale not found at /Users/me", None, None, 0, "Tailnet", false);
        assert_eq!(error.level, Level::Fail);
        assert_eq!(error.headline, "Unavailable · version unknown");
        assert_eq!(error.detail, "tailscale not found at /Users/me");
    }

    #[test]
    fn daemon_errors_are_masked_in_privacy_mode() {
        let error = daemon_status(true, "ssh nas.tail1.ts.net failed", Some("Running"), None, 3, "x", true);
        assert_eq!(error.detail, privacy::MASKED_TEXT);
    }

    #[test]
    fn fleet_counts_fold_levels_and_mutes() {
        let (mut cfg, monitored) = cfg_with(&["a", "b", "c", "d"]);
        cfg.mutes.hosts = vec!["b".into(), "not-monitored".into()];
        cfg.mutes.warnings.insert("a".into(), vec!["cpu".into(), "disk-*".into()]);
        cfg.mutes.warnings.insert("gone".into(), vec!["mem".into()]);
        let levels = HashMap::from([(Level::Pass, 2), (Level::Fail, 1), (Level::Unknown, 1)]);
        let counts = fleet_counts(&levels, &monitored, 3, &cfg);
        assert_eq!(
            counts,
            FleetCounts { total: 4, online: 3, pass: 2, warn: 0, fail: 1, unknown: 1, muted_hosts: 1, muted_alerts: 2 }
        );
        assert_eq!(fleet_headline(&counts), "3/4 online");
        assert_eq!(mutes_text(&counts), "1 host muted · 2 alert mutes");
    }

    #[test]
    fn empty_fleet_and_mute_texts() {
        let (cfg, monitored) = cfg_with(&[]);
        let counts = fleet_counts(&HashMap::new(), &monitored, 0, &cfg);
        assert_eq!(fleet_headline(&counts), "No hosts monitored");
        assert_eq!(mutes_text(&counts), "No mutes");
        let hosts_only = FleetCounts { muted_hosts: 2, ..counts };
        assert_eq!(mutes_text(&hosts_only), "2 hosts muted");
        let alerts_only = FleetCounts { muted_alerts: 1, ..counts };
        assert_eq!(mutes_text(&alerts_only), "1 alert mute");
    }

    #[test]
    fn presets_respect_each_cadence_range() {
        assert_eq!(presets_for(&Cadence::Host.range()), vec![15, 30, 60, 300, 900, 1800, 3600]);
        assert_eq!(presets_for(&Cadence::Tailnet.range()), vec![30, 60, 300, 900, 1800, 3600]);
        assert_eq!(presets_for(&Cadence::AllHosts.range()), vec![60, 300, 900, 1800, 3600]);
        let labels: Vec<String> = CADENCE_PRESETS.iter().map(|s| preset_label(*s)).collect();
        assert_eq!(labels, ["15s", "30s", "1m", "5m", "15m", "30m", "1h"]);
    }

    #[test]
    fn cadence_get_set_round_trip_and_summary() {
        let mut cfg = AppConfig::default();
        assert_eq!(cadence_summary(&cfg), ("Host 30 s · sweep 5 min".to_owned(), "Tailnet rescan every 5 min".to_owned()));
        Cadence::Host.set(&mut cfg, 60);
        Cadence::Tailnet.set(&mut cfg, 900);
        Cadence::AllHosts.set(&mut cfg, 3600);
        assert_eq!([Cadence::Host, Cadence::Tailnet, Cadence::AllHosts].map(|k| k.get(&cfg)), [60, 900, 3600]);
        assert_eq!(cadence_summary(&cfg), ("Host 1 min · sweep 1 h".to_owned(), "Tailnet rescan every 15 min".to_owned()));
    }

    #[test]
    fn config_path_hides_the_home_directory() {
        let home = Path::new("/Users/someone");
        let path = Path::new("/Users/someone/Library/Application Support/TailscaleHostMonitor/config.json");
        assert_eq!(tilde_path(path, Some(home)), "~/Library/Application Support/TailscaleHostMonitor/config.json");
        assert_eq!(tilde_path(Path::new("/etc/thm.json"), Some(home)), "/etc/thm.json");
        assert_eq!(tilde_path(Path::new("/etc/thm.json"), None), "/etc/thm.json");
    }

    #[test]
    fn shortcut_reference_covers_every_spec_key() {
        let keys: Vec<&str> = SHORTCUT_HELP.iter().map(|(k, _)| *k).collect();
        for key in ["1 – 9", "← / →", "r", "R", "T", "B", "P", "/", "E", "Esc"] {
            assert!(keys.contains(&key), "missing {key}");
        }
    }
}
