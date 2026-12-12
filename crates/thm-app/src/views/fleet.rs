//! Fleet matrix (T8, artboard `fleetView`): every monitored host with
//! status, link · RTT, CPU, memory, worst disk and workloads; sortable by
//! custom order, alerts, CPU, RAM or disk; click a row → Host view.
//!
//! gpui-kit mapping: the summary/sort bar is glyph text plus a segmented
//! `ButtonGroup` of ghost `Button`s; the matrix is a div grid with table
//! semantics (header row, hairline rows, hover, selected accent) rather
//! than `DataTable`, whose virtualised body needs a fixed height inside the
//! shell's scroll pane and renders cells in a `TableState` context instead
//! of the `AppView` listeners every row action needs. Mini bars are
//! `Progress`, chips/glyphs come from `crate::theme`, row actions are ghost
//! icon `Button`s with tooltips, and the empty state uses a dashed panel
//! with a `Button`.

mod rows;

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, IconName, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use thm_core::health::{self, Level};

use crate::app_view::AppView;
use crate::state::{AppState, View};
use crate::theme::{self, ChipKind, ControlSize as _, h_row};

use rows::{FleetRow, Metric, SortMode, Totals};

/// Table header background (artboard `.ft th`, theme `table_head`).
const HEAD_BG: Hsla = theme::hex(0x171b22);
/// Row hover (artboard `.ft tbody tr:hover`).
const ROW_HOVER: Hsla = theme::hex(0x1e222b);
/// Monospace face for numbers and addresses (artboard `--mono`).
const MONO: &str = "Menlo";

/// Column widths as fractions of the table (artboard `colgroup`, actions
/// column widened for refresh/reorder); the actions column takes the rest.
const W_HOST: f32 = 0.22;
const W_LINK: f32 = 0.12;
const W_CPU: f32 = 0.125;
const W_MEM: f32 = 0.125;
const W_DISK: f32 = 0.13;
const W_WORK: f32 = 0.10;

/// Lucide `bell-off` (ISC); not in gpui-kit's default icon set.
const BELL_OFF_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.268 21a2 2 0 0 0 3.464 0"/><path d="M17 17H4a1 1 0 0 1-.74-1.673C4.59 13.956 6 12.499 6 8a6 6 0 0 1 .258-1.742"/><path d="m2 2 20 20"/><path d="M8.668 3.01A6 6 0 0 1 18 8c0 2.687.77 4.653 1.707 6.05"/></svg>"#;

pub struct FleetView {
    /// Current sort mode (view-local, like the artboard's `APP.sort`).
    pub sort: SortMode,
}

impl FleetView {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self { sort: SortMode::default() }
    }

    pub fn render(&mut self, state: &AppState, _window: &mut Window, cx: &mut Context<AppView>) -> AnyElement {
        if state.monitored().is_empty() {
            return empty_state(cx).into_any_element();
        }
        let mut rows = rows::build_rows(state);
        let totals = Totals::of(&rows);
        rows::sort_rows(&mut rows, self.sort);
        let count = rows.len();
        let reorder = self.sort == SortMode::Order;

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(!state.tailnet_error.is_empty(), |el| el.child(tailnet_banner(state)))
            .child(summary_bar(&totals, self.sort, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .bg(theme::S1)
                    .border_1()
                    .border_color(theme::BD)
                    .rounded(px(10.))
                    .overflow_hidden()
                    .child(header_row())
                    .children(rows.iter().map(|row| fleet_row(row, count, reorder, cx))),
            )
            .into_any_element()
    }
}

// ---- header and summary ----

fn summary_bar(totals: &Totals, sort: SortMode, cx: &mut Context<AppView>) -> Div {
    let counts = h_row().flex_wrap().gap(px(16.)).text_size(px(12.5)).children(totals.levels().into_iter().map(
        |(level, n)| {
            h_row()
                .gap(px(6.))
                .child(theme::glyph(level, 12.))
                .child(div().font_weight(FontWeight::BOLD).child(n.to_string()))
                .child(theme::status_word(level))
        },
    ));
    let workloads = div()
        .text_color(theme::TX3)
        .child(format!("{} containers · {} VMs on online hosts", totals.containers, totals.vms));

    let group = ButtonGroup::new("fleet-sort")
        .ghost()
        .small()
        .gap(px(2.))
        .children(SortMode::ALL.iter().enumerate().map(|(i, mode)| {
            Button::new(("fleet-sort", i))
                .segment_control()
                .label(mode.label())
                .selected(sort == *mode)
                .tooltip(sort_tooltip(*mode))
        }))
        .on_click(cx.listener(|this: &mut AppView, clicks: &Vec<usize>, _, cx| {
            if let Some(mode) = clicks.first().and_then(|i| SortMode::ALL.get(*i)) {
                this.views.fleet.sort = *mode;
                cx.notify();
            }
        }));

    h_row()
        .flex_wrap()
        .justify_between()
        .gap(px(12.))
        .child(counts.child(workloads))
        .child(
            h_row()
                .gap(px(8.))
                .text_size(px(theme::TEXT_SMALL))
                .text_color(theme::TX3)
                .child("Sort")
                .child(
                    div()
                        .p(px(2.))
                        .rounded(px(7.))
                        .bg(theme::S1)
                        .border_1()
                        .border_color(theme::BD)
                        .child(group),
                ),
        )
}

fn sort_tooltip(mode: SortMode) -> &'static str {
    match mode {
        SortMode::Order => "Your custom order — move rows with the arrows",
        SortMode::Alerts => "Failing first, then warnings, unknown, OK",
        SortMode::Cpu => "Highest CPU first",
        SortMode::Ram => "Highest memory first",
        SortMode::Disk => "Fullest disk first",
    }
}

fn tailnet_banner(state: &AppState) -> Div {
    let error = health::display_error(&health::plain(&state.tailnet_error), state.privacy());
    h_row()
        .gap(px(8.))
        .py(px(8.))
        .px(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_dashed()
        .border_color(theme::UNKNOWN_BD)
        .bg(theme::UNKNOWN_BG)
        .child(theme::glyph(Level::Unknown, 12.))
        .child(div().font_weight(FontWeight::SEMIBOLD).flex_none().child("Tailnet unavailable"))
        .child(div().text_color(theme::TX2).truncate().min_w_0().child(error))
}

fn empty_state(cx: &mut Context<AppView>) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.))
        .p(px(32.))
        .rounded(px(10.))
        .border_1()
        .border_dashed()
        .border_color(theme::BD2)
        .text_color(theme::TX2)
        .child("No hosts are monitored yet. Pick tailnet nodes to watch.")
        .child(
            Button::new("fleet-choose-nodes")
                .small()
                .control()
                .label("Choose nodes to monitor")
                .on_click(cx.listener(|this, _, _, cx| this.set_view(View::Nodes, cx))),
        )
}

// ---- table ----

fn cell(width: Option<f32>) -> Div {
    let el = div().flex().flex_col().justify_center().min_w_0().overflow_hidden().px(px(12.)).py(px(8.));
    match width {
        Some(w) => el.flex_none().w(relative(w)),
        None => el.flex_1(),
    }
}

fn caption(text: impl Into<SharedString>) -> Div {
    div().text_size(px(theme::TEXT_SMALL)).text_color(theme::TX3).truncate().child(text.into())
}

fn header_row() -> Div {
    let th = |text: &'static str, width: Option<f32>| {
        cell(width)
            .py(px(9.))
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::TX3)
            .child(text)
    };
    h_row()
        .w_full()
        .bg(HEAD_BG)
        .child(th("HOST", Some(W_HOST)))
        .child(th("LINK · RTT", Some(W_LINK)))
        .child(th("CPU", Some(W_CPU)))
        .child(th("MEMORY", Some(W_MEM)))
        .child(th("MAX DISK", Some(W_DISK)))
        .child(th("WORKLOADS", Some(W_WORK)))
        .child(th("ACTIONS", None).items_end())
}

fn fleet_row(row: &FleetRow, count: usize, reorder: bool, cx: &mut Context<AppView>) -> Stateful<Div> {
    let target = row.target.clone();
    h_row()
        .id(("fleet-row", row.order))
        .relative()
        .w_full()
        .border_t_1()
        .border_color(theme::BD)
        .cursor_pointer()
        .hover(|s| s.bg(ROW_HOVER))
        .when(row.selected, |el| el.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(theme::ACC)))
        .child(host_cell(row))
        .child(link_cell(row))
        .child(metric_cell(row, "cpu", row.cpu.as_ref(), &row.na_reason, W_CPU))
        .child(metric_cell(row, "mem", row.mem.as_ref(), "", W_MEM))
        .child(metric_cell(row, "disk", row.disk.as_ref(), "", W_DISK))
        .child(workload_cell(row))
        .child(actions_cell(row, count, reorder, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.select_host(&target, cx);
            this.focus_shell(window, cx);
        }))
}

fn host_cell(row: &FleetRow) -> Div {
    let mut tip = format!("{} — {}", row.name, theme::status_label(row.level));
    if !row.dns.is_empty() {
        tip.push_str(&format!("\n{}", row.dns));
    }
    if let Some(error) = &row.error {
        tip.push_str(&format!("\n{error}"));
    }
    tip.push_str("\nClick to open the host cockpit");
    let tip: SharedString = tip.into();
    cell(Some(W_HOST)).child(
        h_row()
            .id(("fleet-host", row.order))
            .gap(px(10.))
            .min_w_0()
            .child(theme::glyph(row.level, 13.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        h_row()
                            .gap(px(6.))
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(row.name.clone()))
                            .when(row.is_self, |el| el.child(theme::chip("Self", ChipKind::SelfNode)))
                            .when(row.muted, |el| el.child(theme::chip("Muted", ChipKind::Muted))),
                    )
                    .child(caption(row.address.clone()).font_family(MONO)),
            )
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
    )
}

fn link_cell(row: &FleetRow) -> Div {
    let link = &row.link;
    let flagged = link.level != Level::Pass;
    cell(Some(W_LINK))
        .child(
            h_row()
                .gap(px(5.))
                .min_w_0()
                .when(flagged, |el| el.text_color(theme::status_color(link.level)).child(theme::glyph(link.level, 10.)))
                .child(div().truncate().child(link.text.clone())),
        )
        .child(caption(link.sub.clone()).font_family(MONO))
}

fn metric_cell(row: &FleetRow, key: &'static str, metric: Option<&Metric>, na: &str, width: f32) -> Div {
    let Some(m) = metric else {
        return cell(Some(width)).child(div().text_color(theme::TX3).child("—")).child(caption(na.to_owned()));
    };
    let flagged = matches!(m.level, Level::Warn | Level::Fail);
    cell(Some(width))
        .child(
            h_row()
                .gap(px(5.))
                .mb(px(4.))
                .font_family(MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .child(m.value())
                // Never colour-only: warn/fail values carry their glyph too.
                .when(flagged, |el| el.child(theme::glyph(m.level, 10.))),
        )
        .child(
            Progress::new(SharedString::from(format!("fleet-{key}-{}", row.order)))
                .with_size(px(5.))
                .w(relative(0.9))
                .value(m.pct.max(2.0))
                .color(theme::status_color(m.level))
                .accessibility_label(format!("{key} {} {}", m.value(), theme::status_label(m.level))),
        )
        .child(caption(m.sub.clone()).mt(px(4.)))
}

fn workload_cell(row: &FleetRow) -> Div {
    let note = row.workload_note();
    let note_color = match (row.alerts, row.level) {
        (0, _) => theme::TX3,
        (_, Level::Pass) => theme::WARN,
        (_, level) => theme::status_color(level),
    };
    cell(Some(W_WORK))
        .child(if row.live {
            div().font_family(MONO).truncate().child(format!("{}c · {}vm", row.containers, row.vms))
        } else {
            div().text_color(theme::TX3).child("—")
        })
        .child(caption(note).text_color(note_color))
}

/// Artboard `.ib`: borderless 28×28 icon button (gpui-kit medium, 16 px icon).
fn icon_button(id: (&'static str, usize), icon: impl Into<Icon>, tooltip: &'static str) -> Button {
    Button::new(id).ghost().icon_control().icon(icon.into()).tooltip(tooltip)
}

fn actions_cell(row: &FleetRow, count: usize, reorder: bool, cx: &mut Context<AppView>) -> Div {
    let (t_up, t_down, t_refresh, t_ssh, t_mute) =
        (row.target.clone(), row.target.clone(), row.target.clone(), row.target.clone(), row.target.clone());
    let mute = if row.muted {
        // Artboard `.ib[aria-pressed=true]`: warn-tinted pressed bell.
        icon_button(("fleet-mute", row.order), Icon::default().data(BELL_OFF_SVG), "Unmute host")
            .toggled(true)
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(theme::WARN_BG)
                    .foreground(theme::WARN)
                    .hover(theme::WARN_BD)
                    .active(theme::WARN_BD),
            )
            .border_1()
            .border_color(theme::WARN_BD)
    } else {
        icon_button(("fleet-mute", row.order), IconName::Bell, "Mute host — numbers stay visible")
    };
    cell(None).child(
        h_row()
            .justify_end()
            .gap(px(2.))
            .when(reorder, |el| {
                el.child(
                    icon_button(("fleet-up", row.order), IconName::ChevronUp, "Move up in your order")
                        .disabled(row.order == 0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.state.monitored().first() != Some(&t_up) {
                                this.update_config(cx, |c| rows::move_target(&mut c.monitored_hosts, &t_up, true));
                            }
                        })),
                )
                .child(
                    icon_button(("fleet-down", row.order), IconName::ChevronDown, "Move down in your order")
                        .disabled(row.order + 1 >= count)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.state.monitored().last() != Some(&t_down) {
                                this.update_config(cx, |c| rows::move_target(&mut c.monitored_hosts, &t_down, false));
                            }
                        })),
                )
            })
            .child(
                icon_button(
                    ("fleet-refresh", row.order),
                    IconName::RefreshCw,
                    if row.can_refresh { "Refresh this host over SSH" } else { "Refresh tailnet status" },
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.refresh_host(&t_refresh, window, cx);
                })),
            )
            .child(
                icon_button(
                    ("fleet-ssh", row.order),
                    IconName::SquareTerminal,
                    if row.ssh_ok { "SSH in a terminal tab" } else { "SSH needs an online host" },
                )
                .disabled(!row.ssh_ok)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_ssh(&t_ssh, window, cx);
                })),
            )
            .child(mute.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let name = this.state.display_host(&t_mute);
                let muted = this.toggle_host_mute(&t_mute, cx);
                let msg = if muted { format!("Muted {name} — numbers stay visible") } else { format!("Unmuted {name}") };
                this.announce(msg, window, cx);
            }))),
    )
}
