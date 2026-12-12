//! Nodes manager (T6, S3e/S5): search and filter tailnet machines, choose
//! which are monitored, and remove stale "not on tailnet" targets.
//!
//! Artboard mapping (`01-source-list.html` `nodesView`): search field →
//! gpui-kit `Input` with a search-icon prefix and a `/` kbd suffix; filter
//! segment → `Button`s (selected = raised surface) with mono counts;
//! monitor column → `Switch`; Remove → danger-tinted `Button`; status marks
//! → `theme::glyph` + text label; chips → `theme::chip`; loading →
//! `Skeleton`. The table is a flex grid rather than `DataTable`: the shell
//! already owns the scroll container (DataTable is virtualized and needs a
//! fixed height) and rows call `AppView` commands directly.

mod filter;

use std::time::SystemTime;

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use thm_core::TailnetDevice;
use thm_core::health::{self, Level};

use crate::app_view::AppView;
use crate::privacy;
use crate::state::{AppState, device_matches};
use crate::theme::{self, ChipKind, ControlSize as _, h_row, hex};

use filter::NodeFilter;

const MONO: &str = "Menlo";
/// `.ft th` background.
const HEAD_BG: Hsla = hex(0x171b22);
/// `.ft tbody tr:hover`.
const ROW_HOVER: Hsla = hex(0x1e222b);
/// `.stale` panel.
const STALE_BG: Hsla = hex(0x21161a);
const STALE_TITLE: Hsla = hex(0xffc0c0);
/// `.btn.danger`.
const DANGER_BG: Hsla = hex(0x2a1517);
const DANGER_HOVER: Hsla = hex(0x3a1c1f);
const DANGER_BD: Hsla = hex(0x74303a);
/// `.sw[aria-checked]` track.
const SWITCH_ON: Hsla = hex(0x2f6fd6);
/// Text inside a seg button's count when pressed.
const SEG_COUNT_ON: Hsla = hex(0xa9c8f5);

/// Column widths: Monitor, Node, OS, Tailscale IP, Tags (flex), Link, Presence.
const COL_MONITOR: f32 = 84.;
const COL_NODE: f32 = 0.23;
const COL_OS: f32 = 0.17;
const COL_IP: f32 = 0.15;
const COL_LINK: f32 = 0.15;
const COL_PRESENCE: f32 = 0.12;

pub struct NodesView {
    /// Search field (hostname, DNS name, IP, OS or tag).
    pub search: Entity<InputState>,
    /// Active filter pill.
    pub filter: NodeFilter,
    _search_changed: Subscription,
}

impl NodesView {
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search hostname, DNS name, IP, OS or tag"));
        // Re-render the list as the query changes.
        let _search_changed = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self { search, filter: NodeFilter::All, _search_changed }
    }

    /// `/` shortcut: focus the search field (the shell already switched to Nodes).
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    /// Empty-results "Clear": reset the query and the filter.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        self.filter = NodeFilter::All;
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        cx.notify();
    }

    pub fn render(&mut self, state: &AppState, _window: &mut Window, cx: &mut Context<AppView>) -> AnyElement {
        let privacy = state.privacy();
        let devices = state.devices();
        let targets: Vec<Option<String>> = devices.iter().map(|d| monitored_target(state, d)).collect();
        let monitored: Vec<bool> = targets.iter().map(Option::is_some).collect();
        // Aliases (`host-03`) stay searchable in privacy mode.
        let names: Vec<String> = devices.iter().map(|d| state.display_device(d)).collect();
        let extra: Vec<String> = if privacy { names.clone() } else { Vec::new() };
        let query = self.search.read(cx).value().to_string();
        let counts = filter::counts(devices, &monitored);
        let rows = filter::visible(devices, &monitored, &extra, self.filter, &query);

        let loading = !state.initial_scan_complete && state.tailnet.is_none();
        let stale: Vec<String> = state.monitored().iter().filter(|t| state.is_stale(t)).cloned().collect();

        let mut root = div().flex().flex_col().gap(px(12.)).min_w_0().child(self.search_bar(&counts, loading, cx));
        if !state.tailnet_error.is_empty() {
            root = root.child(error_banner(state, !devices.is_empty(), cx));
        }
        if !stale.is_empty() {
            root = root.child(stale_section(state, &stale, cx));
        }
        if loading {
            return root.child(loading_panel()).into_any_element();
        }
        if devices.is_empty() {
            if state.tailnet_error.is_empty() {
                root = root.child(no_devices_panel(state, cx));
            }
            return root.into_any_element();
        }

        let now = SystemTime::now();
        let list = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w_0()
            .child(
                div()
                    .text_size(px(theme::TEXT_SMALL))
                    .text_color(theme::TX3)
                    .child(filter::count_text(rows.len(), devices.len(), self.filter, &query)),
            )
            .child(if rows.is_empty() {
                empty_results(self.filter, &query, cx).into_any_element()
            } else {
                let mut table = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .bg(theme::S1)
                    .border_1()
                    .border_color(theme::BD)
                    .rounded(px(10.))
                    .overflow_hidden()
                    .child(header_row());
                for ix in rows {
                    let row = NodeRow {
                        device: &devices[ix],
                        name: &names[ix],
                        target: targets[ix].clone(),
                        selected: targets[ix].as_deref().is_some_and(|t| state.selected() == Some(t)),
                        os_name: targets[ix].as_deref().and_then(|t| snapshot_os(state, t)),
                    };
                    table = table.child(node_row(row, privacy, now, cx));
                }
                table.into_any_element()
            });
        root.child(list).into_any_element()
    }

    /// Search field plus the filter segment (artboard `.nbar`).
    fn search_bar(&self, counts: &[usize; 5], loading: bool, cx: &mut Context<AppView>) -> Div {
        let input = Input::new(&self.search)
            .prefix(Icon::new(IconName::Search).text_color(theme::TX3))
            .suffix(theme::kbd("/"))
            // Large gives the artboard's 13 px text; its 2.75 rem height
            // (~36 px at the shell's 13 px rem) is pinned to `.search`'s 32 px
            // below.
            .large()
            .cleanable(true)
            .aria_label("Search nodes by hostname, DNS name, IP, OS or tag");
        // `Input::h` is the multi-line editor height; the frame height is the
        // `Styled` one, which the input applies after its size variant.
        let input = Styled::h(input, px(theme::SEARCH_H)).py_0();
        let mut seg =
            h_row().flex_none().gap(px(2.)).p(px(2.)).rounded(px(7.)).bg(theme::S1).border_1().border_color(theme::BD);
        for (i, f) in NodeFilter::ALL.into_iter().enumerate() {
            let on = self.filter == f;
            let count = if loading { "–".to_owned() } else { filter::count_for(counts, f).to_string() };
            let button = Button::new(("node-filter", i))
                .small()
                .segment_control()
                .label(f.label())
                .selected(on)
                .tooltip(filter_tooltip(f))
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(if on { SEG_COUNT_ON } else { theme::TX3 })
                        .child(count),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.views.nodes.filter = f;
                    cx.notify();
                }));
            let button = if on {
                button
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(theme::S3)
                            .foreground(theme::TX)
                            .hover(theme::S3)
                            .active(theme::S3),
                    )
                    .border_color(theme::BD2)
            } else {
                button.custom(
                    ButtonCustomVariant::new(cx)
                        .foreground(theme::TX2)
                        .hover_foreground(theme::TX)
                        .hover(theme::S2)
                        .active(theme::S2),
                )
            };
            seg = seg.child(button);
        }
        h_row().gap(px(12.)).min_w_0().child(div().flex_1().min_w_0().child(input)).child(seg)
    }
}

fn filter_tooltip(f: NodeFilter) -> &'static str {
    match f {
        NodeFilter::All => "Every tailnet node",
        NodeFilter::Selected => "Nodes you monitor",
        NodeFilter::Online => "Nodes online on the tailnet",
        NodeFilter::Linux => "Linux nodes with SSH vitals",
        NodeFilter::Other => "Nodes with Tailscale status only",
    }
}

/// The monitored target that refers to `device`, if any (a target may be
/// a short name, MagicDNS name or IP, not only the device `ssh_host`).
fn monitored_target(state: &AppState, device: &TailnetDevice) -> Option<String> {
    state
        .monitored()
        .iter()
        .find(|t| **t == device.ssh_host)
        .or_else(|| state.monitored().iter().find(|t| device_matches(device, t)))
        .cloned()
}

/// Pretty OS name from the host's last SSH snapshot (`/etc/os-release`).
fn snapshot_os(state: &AppState, target: &str) -> Option<String> {
    let host = state.snapshots.get(target)?.host.as_ref()?;
    host.os_name.clone().filter(|s| !s.trim().is_empty())
}

/// Switch target for a device: the matching monitored target, else its SSH host.
fn toggle_target(row: &NodeRow<'_>) -> String {
    if let Some(target) = &row.target {
        return target.clone();
    }
    let d = row.device;
    [&d.ssh_host, &d.dns_name, &d.name]
        .into_iter()
        .map(|s| s.trim_end_matches('.'))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .to_owned()
}

struct NodeRow<'a> {
    device: &'a TailnetDevice,
    /// Privacy-aware display name.
    name: &'a str,
    /// Monitored target for this device.
    target: Option<String>,
    /// Currently the Host view's host.
    selected: bool,
    os_name: Option<String>,
}

// ---- table ----

fn cell(width: Option<f32>) -> Div {
    let el = div().flex().flex_col().justify_center().gap(px(2.)).min_w_0().px(px(10.)).overflow_hidden();
    match width {
        Some(w) => el.flex_none().w(relative(w)),
        None => el.flex_1(),
    }
}

fn cells(children: [AnyElement; 7]) -> Div {
    let widths = [None, Some(COL_NODE), Some(COL_OS), Some(COL_IP), None, Some(COL_LINK), Some(COL_PRESENCE)];
    let mut row = div().flex().flex_row().items_center().w_full().min_w_0();
    for (i, (child, width)) in children.into_iter().zip(widths).enumerate() {
        let c = if i == 0 { cell(None).flex_none().w(px(COL_MONITOR)).flex_shrink_0() } else { cell(width) };
        row = row.child(c.child(child));
    }
    row
}

fn header_row() -> Div {
    let th = |text: &str| {
        div()
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::TX3)
            .truncate()
            .child(text.to_uppercase())
            .into_any_element()
    };
    cells([th("Monitor"), th("Node"), th("OS"), th("Tailscale IP"), th("Tags"), th("Link · Key"), th("Presence")])
        .py(px(9.))
        .bg(HEAD_BG)
}

fn line(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

fn sub(text: impl Into<SharedString>) -> Div {
    line(text).text_size(px(theme::TEXT_SMALL)).text_color(theme::TX3)
}

/// Glyph + label; text takes the status colour unless it passes.
fn status_line(level: Level, text: String, small: bool) -> Div {
    let color = if level == Level::Pass { if small { theme::TX3 } else { theme::TX } } else { theme::status_color(level) };
    h_row()
        .gap(px(5.))
        .min_w_0()
        .when(small, |el| el.text_size(px(theme::TEXT_SMALL)))
        .child(theme::glyph(level, if small { 10. } else { 11. }))
        .child(div().min_w_0().truncate().text_color(color).child(text))
}

fn node_row(row: NodeRow<'_>, privacy: bool, now: SystemTime, cx: &mut Context<AppView>) -> Stateful<Div> {
    let d = row.device;
    let monitored = row.target.is_some();
    let target = toggle_target(&row);
    let name = row.name.to_owned();

    // Monitor switch.
    let switch = {
        let t = target.clone();
        let tip = if monitored { format!("Stop monitoring {name}") } else { format!("Monitor {name}") };
        Switch::new(SharedString::from(format!("node-monitor-{}", d.id)))
            .checked(monitored)
            .small()
            .color(SWITCH_ON)
            .accessibility_label(tip.clone())
            .tooltip(tip)
            .on_click(cx.listener(move |this, _: &bool, window, cx| this.toggle_monitored(&t, window, cx)))
    };

    // Node: name + chips, DNS name.
    let dns = privacy::mask_dns(privacy, &name, d.dns_name.trim_end_matches('.'));
    let mut title = h_row()
        .gap(px(6.))
        .min_w_0()
        .child(line(name.clone()).font_family(MONO).font_weight(FontWeight::SEMIBOLD));
    if d.is_self {
        title = title.child(theme::chip("Self", ChipKind::SelfNode));
    }
    if d.exit_node == Some(true) {
        title = title.child(theme::chip("Exit node", ChipKind::Exit));
    } else if d.exit_node_option == Some(true) {
        title = title.child(theme::chip("Exit option", ChipKind::Plain));
    }
    let node = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .min_w_0()
        .child(title)
        .child(sub(if dns.is_empty() { "—".to_owned() } else { dns }).font_family(MONO));

    // OS: pretty name (snapshot) or Tailscale OS, then class and capability.
    let os = row.os_name.clone().unwrap_or_else(|| filter::os_label(&d.os));
    let os_cell = div().flex().flex_col().gap(px(2.)).min_w_0().child(line(os)).child(sub(filter::capability_text(d)));

    // IPs.
    let primary = health::primary_ip(d);
    let ip_cell = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .min_w_0()
        .font_family(MONO)
        .child(line(if primary.is_empty() { "—".to_owned() } else { privacy::mask_ip(privacy, &primary) }))
        .when_some(filter::secondary_ip(d), |el, ip| el.child(sub(privacy::mask_ip(privacy, ip))));

    // Tags.
    let tags = if d.tags.is_empty() { "—".to_owned() } else { privacy::mask_text(privacy, &d.tags.join(" ")) };
    let tags_cell = sub(tags);

    // Link (Direct / DERP region) and node key expiry.
    let mut link_cell = div().flex().flex_col().gap(px(2.)).min_w_0();
    link_cell = match filter::link(d) {
        Some((level, text)) => link_cell.child(status_line(level, text, false)),
        None => link_cell.child(line("—").text_color(theme::TX3)),
    };
    if let Some((level, text)) = filter::key_expiry(d, now) {
        link_cell = link_cell.child(status_line(level, text, true));
    }

    // Presence.
    let (level, label, detail) = filter::presence(d, now);
    let presence = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .min_w_0()
        .child(status_line(level, label.to_owned(), false))
        .child(sub(detail));

    let el = cells([
        switch.into_any_element(),
        node.into_any_element(),
        os_cell.into_any_element(),
        ip_cell.into_any_element(),
        tags_cell.into_any_element(),
        link_cell.into_any_element(),
        presence.into_any_element(),
    ])
    .id(SharedString::from(format!("node-row-{}", d.id)))
    .relative()
    .py(px(8.))
    .border_t_1()
    .border_color(theme::BD)
    .hover(|s| s.bg(ROW_HOVER))
    .when(row.selected, |el| el.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(theme::ACC)));

    match row.target {
        Some(t) => {
            let tip: SharedString = format!("Open {name} in Host").into();
            el.cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.select_host(&t, cx)))
        }
        None => el,
    }
}

// ---- states ----

fn empty_results(filter: NodeFilter, query: &str, cx: &mut Context<AppView>) -> Div {
    empty_box()
        .child(div().child(filter::empty_text(filter, query)))
        .child(
            Button::new("node-clear")
                .small()
                .control()
                .label("Clear search and filter")
                .on_click(cx.listener(|this, _, window, cx| this.views.nodes.clear(window, cx))),
        )
}

fn empty_box() -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.))
        .p(px(32.))
        .border_1()
        .border_dashed()
        .border_color(theme::BD2)
        .rounded(px(10.))
        .text_color(theme::TX2)
}

fn loading_panel() -> Div {
    let bar = |w: f32| Skeleton::new().h(px(12.)).w(relative(w)).rounded(px(4.));
    let mut panel = crate::views::panel().gap(px(14.)).child(
        h_row()
            .gap(px(8.))
            .text_color(theme::TX2)
            .child(theme::glyph(Level::Unknown, 12.))
            .child("Reading tailnet… running tailscale status --json"),
    );
    for w in [0.62, 0.48, 0.55, 0.4] {
        panel = panel.child(h_row().gap(px(14.)).child(Skeleton::new().size(px(14.)).rounded(px(7.))).child(bar(w)));
    }
    panel
}

fn no_devices_panel(state: &AppState, cx: &mut Context<AppView>) -> Div {
    let backend = state.tailnet.as_ref().map(|t| t.backend_state.as_str()).unwrap_or("");
    let detail = if backend.is_empty() || backend == "Running" {
        "tailscale status reported no machines on this tailnet.".to_owned()
    } else {
        format!("Tailscale is {backend}. Sign in or start Tailscale, then rescan.")
    };
    empty_box()
        .child(h_row().gap(px(8.)).child(theme::glyph(Level::Unknown, 14.)).child("No tailnet nodes"))
        .child(div().text_size(px(12.5)).child(detail))
        .child(
            Button::new("node-empty-rescan")
                .small()
                .control()
                .icon(IconName::RefreshCw)
                .label("Rescan tailnet")
                .loading(state.tailnet_scanning)
                .on_click(cx.listener(|this, _, _, cx| this.rescan_tailnet(cx))),
        )
}

fn error_banner(state: &AppState, has_devices: bool, cx: &mut Context<AppView>) -> Div {
    let detail = health::display_error(&state.tailnet_error, state.privacy());
    let note = if has_devices {
        "Showing the last successful scan; stale-target checks pause until a clean scan."
    } else {
        "No tailnet data yet."
    };
    h_row()
        .gap(px(12.))
        .py(px(10.))
        .px(px(14.))
        .rounded(px(10.))
        .border_1()
        .border_color(theme::FAIL_BD)
        .bg(STALE_BG)
        .child(theme::glyph(Level::Fail, 14.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(STALE_TITLE).child("Tailnet scan failed"))
                .child(div().text_size(px(12.)).text_color(theme::TX2).child(detail))
                .child(div().text_size(px(theme::TEXT_SMALL)).text_color(theme::TX3).child(note)),
        )
        .child(
            Button::new("node-error-rescan")
                .small()
                .control()
                .icon(IconName::RefreshCw)
                .label("Rescan")
                .loading(state.tailnet_scanning)
                .on_click(cx.listener(|this, _, _, cx| this.rescan_tailnet(cx))),
        )
}

/// Red "Monitored but not on tailnet" section (artboard `.stale`).
fn stale_section(state: &AppState, stale: &[String], cx: &mut Context<AppView>) -> Div {
    let tailnet = state.display_tailnet_name();
    let mut section = div()
        .flex()
        .flex_col()
        .py(px(10.))
        .px(px(14.))
        .rounded(px(10.))
        .border_1()
        .border_color(theme::FAIL_BD)
        .bg(STALE_BG)
        .child(
            h_row()
                .gap(px(8.))
                .mb(px(4.))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(STALE_TITLE)
                .child(theme::glyph(Level::Fail, 12.))
                .child(format!("Monitored but not on tailnet · {}", stale.len())),
        );
    for (i, target) in stale.iter().enumerate() {
        let name = state.display_host(target);
        let t = target.clone();
        section = section.child(
            h_row()
                .gap(px(12.))
                .min_h(px(34.))
                .child(div().flex_none().font_family(MONO).child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme::TX2)
                        .child(format!("No device with this name in {tailnet} — renamed or removed?")),
                )
                .child(
                    Button::new(("node-stale-remove", i))
                        .small()
                        .control_sm()
                        .label("Remove")
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(DANGER_BG)
                                .foreground(STALE_TITLE)
                                .hover(DANGER_HOVER)
                                .active(DANGER_HOVER),
                        )
                        .border_1()
                        .border_color(DANGER_BD)
                        .tooltip("Remove from monitored targets")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let name = this.state.display_host(&t);
                            this.remove_target(&t, cx);
                            this.announce(format!("Removed {name} from monitored targets"), window, cx);
                        })),
                ),
        );
    }
    section
}
