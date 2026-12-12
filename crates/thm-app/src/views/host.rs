//! Host cockpit (T7, artboard `hostView`): the actionable alert list first
//! (per-alert and host mute), the facts strip (status, Tailscale link, IP,
//! SSH RTT, node key, uptime), CPU / memory gauges and network sparklines,
//! storage pools, failed systemd units, and the workload table with
//! runtime filters. Every non-live state (awaiting tailnet, not on tailnet,
//! Tailscale status only, offline, queued, SSH error, cached) has its own
//! panel. Names, IPs, mounts, units, workloads and errors are masked in
//! privacy mode (S3g); muted items keep their real numbers and colours.

mod model;
mod widgets;

use std::time::SystemTime;

use thm_ui::{Button, Icon, IconName, Progress, ScrollableElement as _, Tooltip, truncated};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use thm_core::config::MuteSet;
use thm_core::health::{self, HostContext, Issue, Level};
use thm_core::model::ContainerRuntime;
use thm_core::rates::{self, HostSummary};
use thm_core::{HostMetrics, ServerSnapshot, TailnetConnectionType, TailnetDevice};

use crate::app_view::AppView;
use crate::format;
use crate::state::{AppState, View};
use crate::theme::{self, ChipKind, ControlSize as _, LayoutExt as _, h_row};
use crate::views::panel;

use model::Mode;
use widgets::{MONO, Series, axis, gauge, heading, kv, meta, meta_inline, mono, mute_toggle, na, status_text, thr};

/// Workload table viewport; longer lists scroll in place.
const WORKLOADS_MAX_H: f32 = 340.;
/// Content width below which storage and workloads stack (artboard ≤ 1000 px).
const STACK_BELOW: f32 = 980.;

pub struct HostView {
    /// Workload runtime filter (`None` = All).
    wl_filter: Option<ContainerRuntime>,
}

/// Everything one render reads about the selected host.
struct Cockpit<'a> {
    state: &'a AppState,
    target: &'a str,
    name: String,
    privacy: bool,
    device: Option<&'a TailnetDevice>,
    snapshot: Option<&'a ServerSnapshot>,
    info: Option<&'a HostMetrics>,
    summary: Option<HostSummary>,
    mode: Mode,
    /// Remote error to show (fetch failure or snapshot error), unmasked.
    error: Option<String>,
}

impl<'a> Cockpit<'a> {
    fn new(state: &'a AppState, target: &'a str) -> Self {
        let device = state.device_for(target);
        let snapshot = state.snapshots.get(target);
        let info = snapshot.and_then(|s| s.host.as_ref());
        let error = state
            .fetch_errors
            .get(target)
            .cloned()
            .or_else(|| snapshot.map(|s| s.error.clone()))
            .filter(|e| !e.is_empty());
        let mode = model::mode(model::ModeInputs {
            has_device: device.is_some(),
            stale: state.is_stale(target),
            supports_metrics: device.is_some_and(|d| d.supports_metrics),
            online: device.is_some_and(|d| d.online),
            has_vitals: info.is_some(),
            ssh_failed: error.is_some(),
        });
        Self {
            state,
            target,
            name: state.display_host(target),
            privacy: state.privacy(),
            device,
            snapshot,
            info,
            summary: state.host_summary(target).filter(|s| s.has_data),
            mode,
            error,
        }
    }

    fn muted(&self, id: &str) -> bool {
        self.state.config.mutes.is_muted(self.target, id)
    }

    fn host_muted(&self) -> bool {
        self.state.config.mutes.is_host_muted(self.target)
    }

    /// Active (unmuted) alerts, then muted ones kept visible.
    fn alerts(&self) -> (Vec<Issue>, Vec<Issue>) {
        let active = self.state.issues(self.target);
        let none = MuteSet::default();
        let all_ctx = HostContext { mutes: &none, ..self.state.host_context(self.target) };
        let all = health::active_issues(&all_ctx, self.privacy);
        model::split_alerts(active, all, |id| self.muted(id))
    }

    fn updated(&self) -> Option<String> {
        let snap = self.snapshot?;
        format::ago_iso(&snap.generated_at, SystemTime::now())
    }

    fn error_text(&self) -> String {
        health::display_error(&health::plain(self.error.as_deref().unwrap_or("")), self.privacy)
    }

    /// Where the next fetch stands (pending / cached notes).
    fn fetch_status(&self) -> String {
        let state = self.state;
        if state.in_flight.as_deref() == Some(self.target) {
            "Fetching now over SSH".into()
        } else if state.queue.contains(self.target) {
            "Queued · next SSH fetch".into()
        } else if let Some(progress) = state.sweep.progress_text().filter(|_| !state.sweep.done) {
            format!("Queued · {}", progress.to_lowercase())
        } else {
            format!("Next fetch within {}", format::cadence(state.config.host_scan_secs))
        }
    }
}

impl HostView {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self { wl_filter: None }
    }

    pub fn render(&mut self, state: &AppState, window: &mut Window, cx: &mut Context<AppView>) -> AnyElement {
        let Some(target) = state.selected() else {
            return no_host(state, cx).into_any_element();
        };
        let c = Cockpit::new(state, target);
        let wide = f32::from(window.viewport_size().width) - theme::SIDEBAR_W - 40. >= STACK_BELOW;
        let mut col = div().flex().flex_col().gap(px(12.)).min_w_0();
        col = col.children(alerts_block(&c, cx));
        match c.mode {
            Mode::Stale => return col.child(stale_panel(&c, cx)).into_any_element(),
            Mode::AwaitingTailnet => return col.child(awaiting_panel(&c, cx)).into_any_element(),
            _ => {}
        }
        col = col.child(facts(&c));
        col = match c.mode {
            Mode::NoMetrics => col.child(no_metrics_panel(&c)),
            Mode::OfflineEmpty => col.child(offline_empty_panel(&c)),
            Mode::Pending => col.child(pending_panel(&c, cx)),
            Mode::SshError => col.child(ssh_error_panel(&c, cx)),
            Mode::Offline | Mode::Live => self.vitals_and_more(&c, wide, col, cx),
            Mode::Stale | Mode::AwaitingTailnet => col,
        };
        col.into_any_element()
    }

    fn vitals_and_more(&self, c: &Cockpit, wide: bool, col: Div, cx: &mut Context<AppView>) -> Div {
        let Some(info) = c.info else { return col };
        let fetched_now = c.state.fetched_at.contains_key(c.target);
        let ago = c.updated().unwrap_or_else(|| "an earlier session".into());
        let col = col
            .when(c.mode == Mode::Offline, |el| {
                el.child(note(
                    Level::Unknown,
                    "Not live.",
                    format!("Showing the cached snapshot from {ago}; it refreshes when the host is back online."),
                ))
            })
            .when(c.mode == Mode::Live && !fetched_now && c.error.is_none(), |el| {
                el.child(note(
                    Level::Unknown,
                    "Cached.",
                    format!("Snapshot saved {ago} · {}.", c.fetch_status()),
                ))
            })
            .when(c.error.is_some(), |el| {
                el.child(note(Level::Fail, "Last fetch failed.", format!("{} Showing the previous vitals.", c.error_text())))
            })
            .children(c.snapshot.and_then(|snap| health::partial_row_with(snap, c.state.previous.get(c.target))).map(|row| {
                let muted = c.muted(&row.id);
                note(row.level, &format!("{}.", row.label), health::display_metric_detail(&row, c.privacy))
                    .when(muted, |el| el.child(theme::chip("Muted", ChipKind::Muted)))
            }))
            .child(vitals(c, info))
            .children(failed_units(c, info));
        let storage = storage(c, info, cx);
        let workloads = self.workloads(c, cx);
        if wide {
            col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.))
                    .child(storage.flex_grow_by(5.).flex_basis(relative(0.)))
                    .child(workloads.flex_grow_by(7.).flex_basis(relative(0.))),
            )
        } else {
            col.child(storage).child(workloads)
        }
    }

    fn workloads(&self, c: &Cockpit, cx: &mut Context<AppView>) -> Div {
        let containers = c.snapshot.map(|s| s.containers.as_slice()).unwrap_or(&[]);
        if containers.is_empty() {
            let text = if c.snapshot.is_some_and(|s| s.partial.is_some()) {
                "No workloads reported — the workload probes were cut off (partial telemetry)."
            } else {
                "No Docker, Podman, libvirt or Proxmox guests found on this host."
            };
            return panel().child(heading("Workloads")).child(meta_inline(text));
        }
        let vms = containers.iter().filter(|w| model::is_vm(w)).count();
        let cts = containers.len() - vms;
        let filter = model::effective_filter(self.wl_filter, containers);
        let mut pills = h_row().gap(px(5.)).flex_wrap().ml_auto().child(
            widgets::pill("wl-pill-all", "All", containers.len(), filter.is_none(), cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.views.host.wl_filter = None;
                    cx.notify();
                },
            )),
        );
        for (rt, n) in model::runtime_counts(containers) {
            pills = pills.child(
                widgets::pill(("wl-pill", rt as usize), model::runtime_label(rt), n, filter == Some(rt), cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.views.host.wl_filter = Some(rt);
                        cx.notify();
                    }),
                ),
            );
        }
        let header = h_row()
            .gap(px(10.))
            .mb(px(6.))
            .flex_wrap()
            .child(
                h_row()
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Workloads")
                    .child(meta_inline(format!(
                        "{cts} container{} · {vms} VM{}",
                        if cts == 1 { "" } else { "s" },
                        if vms == 1 { "" } else { "s" }
                    ))),
            )
            .child(pills);
        let rows: Vec<Div> = model::workload_order(containers, filter)
            .into_iter()
            .map(|index| workload_row(c, containers, index, cx))
            .collect();
        let head = h_row()
            .h(px(28.))
            .px(px(6.))
            .gap(px(8.))
            .border_b_1()
            .border_color(theme::BD)
            .text_size(px(11.))
            .text_color(theme::TX3)
            .child(div().w(px(92.)).flex_none().child("State"))
            .child(div().flex_1().min_w_0().child("Name · status"))
            .child(div().w(px(64.)).flex_none().child("Runtime"))
            .child(div().w(px(48.)).flex_none().text_right().child("CPU"))
            .child(div().w(px(64.)).flex_none().text_right().child("Mem"))
            .child(div().w(px(62.)).flex_none());
        panel().child(header).child(head).child(
            div().id("wl-scroll").max_h(px(WORKLOADS_MAX_H)).overflow_y_scrollbar().child(
                div().flex().flex_col().children(rows),
            ),
        )
    }
}

// ---- empty / state panels ----

fn no_host(state: &AppState, cx: &mut Context<AppView>) -> Div {
    let text = if state.monitored().is_empty() {
        "No hosts are monitored yet. Pick tailnet machines to watch in Nodes."
    } else {
        "Select a monitored host in the sidebar (or press 1–9)."
    };
    state_panel(Level::Unknown, "No host selected", text).child(
        h_row().child(
            Button::new("host-open-nodes")
                .small()
                .control()
                .label("Choose nodes to monitor")
                .on_click(cx.listener(|this, _, _, cx| this.set_view(View::Nodes, cx))),
        ),
    )
}

/// Artboard `.state-panel` with a glyph, heading and body text.
fn state_panel(level: Level, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Div {
    state_panel_with(theme::glyph(level, 18.).mt(px(2.)), title, body)
}

fn state_panel_with(icon: impl IntoElement, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Div {
    panel().gap(px(14.)).child(
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.))
            .child(icon)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
                    .child(div().text_color(theme::TX2).max_w(px(560.)).child(body.into())),
            ),
    )
}

fn stale_panel(c: &Cockpit, cx: &mut Context<AppView>) -> Div {
    let tailnet = c.state.display_tailnet_name();
    let (t1, t2) = (c.target.to_owned(), c.name.clone());
    state_panel(
        Level::Fail,
        format!("{} is not on your tailnet", c.name),
        format!(
            "It is in your monitored list, but tailscale status reports no device with this name in {tailnet}. \
             It may have been renamed, had its key expire and been removed, or been deleted from the admin console."
        ),
    )
    .child(
        h_row()
            .gap(px(8.))
            .pl(px(32.))
            .child(Button::new("host-remove").small().control().danger().label("Remove from monitored").on_click(
                cx.listener(move |this, _, window, cx| {
                    this.remove_target(&t1, cx);
                    this.announce(format!("Removed {t2} from monitored targets"), window, cx);
                }),
            ))
            .child(
                Button::new("host-nodes")
                    .small()
                    .control()
                    .label("Open Nodes")
                    .on_click(cx.listener(|this, _, _, cx| this.set_view(View::Nodes, cx))),
            ),
    )
}

fn awaiting_panel(c: &Cockpit, cx: &mut Context<AppView>) -> Div {
    let error = &c.state.tailnet_error;
    if error.is_empty() {
        return state_panel(
            Level::Unknown,
            "Reading the tailnet…",
            "Waiting for tailscale status --json before this host can be judged.",
        );
    }
    state_panel(
        Level::Fail,
        "Tailnet unavailable",
        format!("{} Host status is unknown until the next successful scan.", health::display_error(error, c.privacy)),
    )
    .child(
        h_row().pl(px(32.)).child(
            Button::new("host-rescan")
                .small()
                .control()
                .icon(IconName::RefreshCw)
                .label("Rescan tailnet")
                .loading(c.state.tailnet_scanning)
                .on_click(cx.listener(|this, _, _, cx| this.rescan_tailnet(cx))),
        ),
    )
}

fn no_metrics_panel(c: &Cockpit) -> Div {
    let device = c.device;
    let kind = device.map(|d| d.kind.as_str()).filter(|k| !k.is_empty()).unwrap_or("non-Linux");
    let this_mac = if device.is_some_and(|d| d.is_self) { "this Mac, and is " } else { "" };
    state_panel_with(
        Icon::new(IconName::Info).size(px(18.)).text_color(theme::IDLE).mt(px(2.)),
        format!("No host vitals for {kind} nodes"),
        format!(
            "Vitals come from one read-only SSH round trip to a Linux host. {} is {this_mac}monitored for \
             Tailscale link and node-key status only.",
            c.name
        ),
    )
}

fn offline_empty_panel(c: &Cockpit) -> Div {
    let seen = c
        .device
        .and_then(|d| format::ago_iso(&d.last_seen, SystemTime::now()))
        .map(|ago| format!("was last seen {ago}"))
        .unwrap_or_else(|| "is offline".into());
    state_panel(
        Level::Fail,
        "Offline, no cached snapshot",
        format!(
            "{} {seen}. Vitals appear after it comes back online and the next SSH fetch succeeds.",
            c.name
        ),
    )
}

fn pending_panel(c: &Cockpit, cx: &mut Context<AppView>) -> Div {
    let target = c.target.to_owned();
    let busy = c.state.in_flight.as_deref() == Some(c.target);
    let skeleton = |label: &'static str| {
        div()
            .flex_1()
            .h(px(132.))
            .rounded(px(6.))
            .bg(theme::S2)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .text_color(theme::TX3)
            .child(label)
    };
    state_panel(
        Level::Unknown,
        "Waiting for the first snapshot",
        format!(
            "{} — SSH fetches run one host at a time. The Tailscale details above are already current.",
            c.fetch_status()
        ),
    )
    .child(
        h_row().pl(px(32.)).child(
            Button::new("host-fetch-now")
                .small()
                .control()
                .icon(IconName::RefreshCw)
                .label("Fetch now")
                .loading(busy)
                .on_click(cx.listener(move |this, _, window, cx| this.refresh_host(&target, window, cx))),
        ),
    )
    .child(
        h_row()
            .gap(px(12.))
            .child(skeleton("CPU · pending"))
            .child(skeleton("Memory · pending"))
            .child(skeleton("Network · pending")),
    )
}

fn ssh_error_panel(c: &Cockpit, cx: &mut Context<AppView>) -> Div {
    let target = c.target.to_owned();
    state_panel(
        Level::Fail,
        "SSH fetch failed",
        "Vitals come from one read-only, key-based SSH round trip (BatchMode). Check that `ssh <host>` works \
         without a prompt from this Mac.",
    )
    .child(
        div()
            .ml(px(32.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(6.))
            .bg(theme::BG)
            .border_1()
            .border_color(theme::FAIL_BD)
            .font_family(MONO)
            .text_size(px(11.5))
            .text_color(theme::TX2)
            .child(c.error_text()),
    )
    .child(
        h_row().pl(px(32.)).child(
            Button::new("host-retry")
                .small()
                .control()
                .icon(IconName::RefreshCw)
                .label("Retry")
                .loading(c.state.in_flight.as_deref() == Some(c.target))
                .on_click(cx.listener(move |this, _, window, cx| this.refresh_host(&target, window, cx))),
        ),
    )
}

/// Artboard `.stale-note`: a dashed one-line note.
fn note(level: Level, strong: &str, text: String) -> Div {
    h_row()
        .gap(px(8.))
        .px(px(14.))
        .py(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_dashed()
        .border_color(if level == Level::Unknown { theme::BD2 } else { theme::status_border(level) })
        .text_size(px(12.5))
        .text_color(theme::TX2)
        .child(theme::glyph(level, 12.))
        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(theme::TX).child(strong.to_owned()))
        .child(div().flex_1().min_w_0().overflow_hidden().child(truncated(text)))
}

// ---- alerts ----

fn host_mute_button(c: &Cockpit, cx: &mut Context<AppView>) -> Button {
    let muted = c.host_muted();
    let (target, name) = (c.target.to_owned(), c.name.clone());
    // Artboard `.btn.sm` ("Unmute host" on a muted host's alert strip).
    Button::new("host-mute")
        .small()
        .control_sm()
        .when(!muted, |b| b.ghost())
        .icon(IconName::Bell)
        .label(if muted { "Unmute host" } else { "Mute host" })
        .tooltip(if muted { "Alerts resume for this host" } else { "Silence every alert for this host; numbers stay visible" })
        .on_click(cx.listener(move |this, _, window, cx| {
            let now = this.toggle_host_mute(&target, cx);
            this.announce(format!("{} {name}", if now { "Muted" } else { "Unmuted" }), window, cx);
        }))
}

fn alerts_block(c: &Cockpit, cx: &mut Context<AppView>) -> Option<Div> {
    let shell = |level: Level| {
        let (bg, border) = match level {
            Level::Fail => (theme::hex(0x21161a), theme::FAIL_BD),
            Level::Warn => (theme::hex(0x1e1a12), theme::WARN_BD),
            _ => (theme::S1, theme::BD),
        };
        div().flex().flex_col().rounded(px(10.)).border_1().border_color(border).bg(bg).px(px(14.)).py(px(10.))
    };
    let updated = c.updated().map(|ago| format!("Updated {ago}"));
    if c.host_muted() {
        return Some(
            shell(Level::Pass).border_dashed().child(
                h_row()
                    .gap(px(10.))
                    .child(Icon::new(IconName::Bell).size(px(16.)).text_color(theme::TX3))
                    .child(
                        h_row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Host muted."))
                            .child(meta_inline(format!(
                                "Alerts for {} are silenced; every number below stays real.",
                                c.name
                            ))),
                    )
                    .child(host_mute_button(c, cx)),
            ),
        );
    }
    let (active, muted) = c.alerts();
    if active.is_empty() && muted.is_empty() {
        if c.mode != Mode::Live {
            return None;
        }
        let every = format!("refresh every {}", format::cadence(c.state.config.host_scan_secs));
        let detail = updated.map(|u| format!("{u} · {every}")).unwrap_or(every);
        return Some(
            shell(Level::Pass).child(
                h_row()
                    .gap(px(10.))
                    .child(theme::glyph(Level::Pass, 14.))
                    .child(
                        h_row()
                            .flex_1()
                            .gap(px(6.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("All checks passing."))
                            .child(meta_inline(detail)),
                    )
                    .child(host_mute_button(c, cx)),
            ),
        );
    }
    let level = model::worst(&active);
    let count = active.len();
    let title = if count == 0 {
        "No active alerts".to_owned()
    } else {
        format!("{count} active alert{}", if count == 1 { "" } else { "s" })
    };
    let head = h_row()
        .gap(px(8.))
        .mb(px(4.))
        .child(theme::glyph(level, 14.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .when(!muted.is_empty(), |el| el.child(meta_inline(format!("· {} muted, kept visible", muted.len()))))
        .child(div().flex_1())
        .children(updated.map(meta_inline))
        .child(host_mute_button(c, cx));
    let rows = active
        .iter()
        .map(|i| (i, false))
        .chain(muted.iter().map(|i| (i, true)))
        .enumerate()
        .map(|(n, (issue, is_muted))| alert_row(c, n, issue, is_muted, cx));
    Some(shell(level).child(head).children(rows))
}

fn alert_row(c: &Cockpit, n: usize, issue: &Issue, muted: bool, cx: &mut Context<AppView>) -> Div {
    let (target, id, name) = (c.target.to_owned(), issue.id.clone(), c.name.clone());
    let by_pattern = c.state.config.mutes.is_pattern_muted(c.target, &issue.id);
    let toggle = mute_toggle(("alert-mute", n), muted, cx)
        .when(by_pattern, |b| b.disabled(true).tooltip("Muted by a wildcard pattern in config.json"))
        .on_click(cx.listener(move |this, _, window, cx| {
            let now = this.toggle_warning_mute(&target, &id, cx);
            this.announce(
                format!("{} an alert on {name} — numbers stay visible", if now { "Muted" } else { "Unmuted" }),
                window,
                cx,
            );
        }));
    h_row()
        .gap(px(10.))
        .min_h(px(29.))
        .when(n > 0, |el| el.border_t_1().border_color(theme::hexa(0xffffff, 0.05)))
        .child(theme::glyph(issue.state, 12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_color(if muted { theme::TX3 } else { theme::TX })
                .child(truncated(issue.label.clone())),
        )
        .child(thr(model::threshold_hint(&issue.id)))
        .when(muted, |el| el.child(theme::chip("Muted", ChipKind::Muted)))
        .child(toggle)
}

// ---- facts strip ----

fn facts(c: &Cockpit) -> Div {
    let cell = |label: &str, grow: f32, value: AnyElement, first: bool| {
        div()
            .flex()
            .flex_col()
            .flex_grow_by(grow)
            .flex_basis(relative(0.))
            .min_w_0()
            .px(px(14.))
            .py(px(9.))
            .when(!first, |el| el.border_l_1().border_color(theme::BD))
            .child(div().text_size(px(11.)).text_color(theme::TX3).mb(px(3.)).child(label.to_owned()))
            .child(h_row().min_h(px(20.)).min_w_0().font_weight(FontWeight::MEDIUM).child(value))
    };
    let device = c.device;
    let link = match device {
        Some(d) => {
            let level = if d.is_self {
                Level::Pass
            } else if !d.online {
                Level::Fail
            } else if d.connection_type == Some(TailnetConnectionType::Relay) {
                Level::Warn
            } else {
                Level::Pass
            };
            let label = health::link_label(d);
            let (rx, tx) = (d.rx_bytes.unwrap_or(0), d.tx_bytes.unwrap_or(0));
            let tip: SharedString = if rx > 0 || tx > 0 {
                format!(
                    "{label} · tunnel ↓ {} · ↑ {}",
                    health::format_bytes(rx as f64),
                    health::format_bytes(tx as f64)
                )
                .into()
            } else {
                label.clone().into()
            };
            div()
                .id("fact-link")
                .min_w_0()
                .child(status_text(level, label))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .into_any_element()
        }
        None => na().into_any_element(),
    };
    let ip = device.map(health::primary_ip).filter(|ip| !ip.is_empty());
    let ip = match ip {
        Some(ip) => mono(c.state.display_ip(&ip)).into_any_element(),
        None => na().into_any_element(),
    };
    let online = device.is_some_and(|d| d.online);
    let rtt = match c.snapshot.and_then(|s| s.rtt_ms).filter(|_| online) {
        Some(ms) => mono(format!("{ms} ms")).into_any_element(),
        None => na().into_any_element(),
    };
    let key = health::key_expiry_info(device, SystemTime::now());
    let key = if device.is_none() {
        na().into_any_element()
    } else if key.text.is_empty() {
        status_text(Level::Pass, "Expiry disabled").into_any_element()
    } else {
        status_text(key.level, key.text).into_any_element()
    };
    let uptime = match c.info {
        Some(info) => mono(health::format_uptime(info.uptime_seconds)).into_any_element(),
        None => na().into_any_element(),
    };
    let uptime_label = if c.info.is_some() && c.mode != Mode::Live { "Uptime (cached)" } else { "Uptime" };
    h_row()
        .items_stretch()
        .rounded(px(10.))
        .border_1()
        .border_color(theme::BD)
        .bg(theme::S1)
        .child(cell("Status", 1.1, theme::status_tag(c.state.indicator(c.target), None).into_any_element(), true))
        .child(cell("Tailscale link", 1.1, link, false))
        .child(cell("Tailscale IP", 1.2, ip, false))
        .child(cell("SSH RTT", 0.8, rtt, false))
        .child(cell("Node key", 1.1, key, false))
        .child(cell(uptime_label, 0.9, uptime, false))
}

// ---- vitals ----

fn vitals(c: &Cockpit, info: &HostMetrics) -> Div {
    let history = c.state.history.get(c.target);
    let series = |pick: fn(&rates::History) -> &std::collections::VecDeque<f64>| -> Vec<f64> {
        history.map(|h| pick(h).iter().copied().collect()).unwrap_or_default()
    };
    let (cpu_hist, mem_hist, rx_hist, tx_hist) =
        (series(|h| &h.cpu), series(|h| &h.mem), series(|h| &h.rx), series(|h| &h.tx));
    let span = |n: usize| {
        if n < 2 { "collecting samples".to_owned() } else { model::history_span(n, c.state.config.host_scan_secs) }
    };
    let live = c.mode == Mode::Live && c.state.fetched_at.contains_key(c.target);
    let summary = c.summary.as_ref();

    // CPU
    let load_frac = health::cpu_load_frac(info);
    let cpu_level = summary.map_or(Level::Unknown, |s| s.cpu_state);
    let cpu_frac = summary.map(|s| s.cpu_frac);
    let caption = if !live {
        "cached"
    } else if summary.is_some_and(|s| s.cpu_live) {
        "live"
    } else {
        "load"
    };
    let temp = match info.cpu_temp_c {
        Some(t) if t >= health::CPU_TEMP_WARN_C => {
            h_row().gap(px(4.)).child(theme::glyph(Level::Warn, 10.)).child(
                div().text_color(theme::WARN).child(format!("{} °C", t.round())),
            )
        }
        Some(t) => div().child(format!("{} °C", t.round())),
        None => div().child("temp not exposed"),
    };
    let cpu = panel()
        .flex_1()
        .child(
            heading("CPU")
                .when(c.muted(health::ID_CPU), |el| el.child(theme::chip("Muted", ChipKind::Muted)))
                .child(meta(h_row().gap(px(4.)).child(format!("{} cores ·", info.cpu_count)).child(temp))),
        )
        .child(
            h_row()
                .gap(px(16.))
                .min_h(px(76.))
                .mb(px(6.))
                .child(gauge(cpu_frac, cpu_level, cpu_frac.map(model::percent).unwrap_or("—".into()), caption))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .min_w_0()
                        .child(kv(
                            "Load 1 · 5 · 15 min",
                            mono(format!(
                                "{} · {} · {}",
                                health::to_fixed(info.load1, 2),
                                health::to_fixed(info.load5, 2),
                                health::to_fixed(info.load15, 2)
                            )),
                        ))
                        .child(kv(
                            "Load 5 min per core",
                            h_row()
                                .gap(px(6.))
                                .child(theme::glyph(cpu_level, 11.))
                                .child(mono(health::to_fixed(load_frac, 2)))
                                .child(thr("warn 0.70")),
                        )),
                ),
        )
        .child(widgets::sparkline(
            vec![Series { values: cpu_hist.clone(), color: theme::ACC, dashed: false, area: true }],
            Some(1.0),
            22.,
        ))
        .child(axis(span(cpu_hist.len()), "now"));

    // Memory
    let mem_level = summary.map_or(Level::Unknown, |s| s.mem_state);
    let mem_frac = health::mem_frac(info);
    let used = info.mem_total_bytes.saturating_sub(info.mem_available_bytes);
    let swap = if info.swap_total_bytes > 0 {
        format!("{} / {}", health::format_bytes(info.swap_used_bytes as f64), health::format_bytes(info.swap_total_bytes as f64))
    } else {
        "none".to_owned()
    };
    let mem = panel()
        .flex_1()
        .child(
            heading("Memory")
                .when(c.muted(health::ID_MEM), |el| el.child(theme::chip("Muted", ChipKind::Muted)))
                .child(meta(health::format_bytes(info.mem_total_bytes as f64))),
        )
        .child(
            h_row()
                .gap(px(16.))
                .min_h(px(76.))
                .mb(px(6.))
                .child(gauge(Some(mem_frac), mem_level, model::percent(mem_frac), "used"))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .min_w_0()
                        .child(kv(
                            "Used",
                            mono(format!(
                                "{} / {}",
                                health::format_bytes(used as f64),
                                health::format_bytes(info.mem_total_bytes as f64)
                            )),
                        ))
                        .child(kv("Swap", mono(swap))),
                ),
        )
        .child(widgets::sparkline(
            vec![Series { values: mem_hist.clone(), color: theme::TXC, dashed: false, area: true }],
            Some(1.0),
            22.,
        ))
        .child(axis(span(mem_hist.len()), "now"));

    // Network
    let rates = c.state.previous.get(c.target).zip(c.snapshot).and_then(|(prev, cur)| rates::net_rates(prev, cur));
    let big = |text: String| div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(text);
    let net = panel()
        .flex_1()
        .child(
            heading("Network").child(meta(format!("up {}", health::format_uptime(info.uptime_seconds)))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(4.))
                .min_h(px(76.))
                .mb(px(6.))
                .child(kv("↓ In", big(model::rate(rates.map(|r| r.rx_bytes_per_sec)))))
                .child(kv("↑ Out", big(model::rate(rates.map(|r| r.tx_bytes_per_sec))))),
        )
        .child(widgets::sparkline(
            vec![
                Series { values: rx_hist.clone(), color: theme::ACC, dashed: false, area: false },
                Series { values: tx_hist, color: theme::TXC, dashed: true, area: false },
            ],
            None,
            22.,
        ))
        .child(axis(
            h_row()
                .gap(px(14.))
                .child(widgets::legend_item(theme::ACC, false, "in"))
                .child(widgets::legend_item(theme::TXC, true, "out")),
            if rx_hist.len() < 2 { "rates after two fetches".to_owned() } else { "now".to_owned() },
        ));

    div().flex().flex_row().gap(px(12.)).child(cpu).child(mem).child(net)
}

// ---- failed units ----

fn failed_units(c: &Cockpit, info: &HostMetrics) -> Option<Stateful<Div>> {
    let units = info.failed_units.as_ref().filter(|u| !u.is_empty())?;
    let n = units.len();
    let names: Vec<String> =
        units.iter().enumerate().map(|(i, u)| model::mask_unit(c.privacy, i, &health::plain(u))).collect();
    let tip: SharedString = names.join("\n").into();
    Some(
        h_row()
            .id("failed-units")
            .gap(px(8.))
            .px(px(14.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme::WARN_BD)
            .bg(theme::hex(0x1e1a12))
            .child(theme::glyph(Level::Warn, 12.))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{n} failed systemd unit{}", if n == 1 { "" } else { "s" })),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().font_family(MONO).text_color(theme::TX2).child(truncated(names.join(", "))))
            .when(c.muted(health::ID_SYSTEMD_FAILED), |el| el.child(theme::chip("Muted", ChipKind::Muted)))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
    )
}

// ---- storage ----

fn storage(c: &Cockpit, info: &HostMetrics, cx: &mut Context<AppView>) -> Div {
    let rows = health::host_rows(info, None, 0.0);
    let disk_rows: Vec<_> = rows.iter().filter(|r| r.id.starts_with("disk-")).collect();
    let n = info.disks.len();
    let mut list = div().flex().flex_col();
    for (i, (disk, row)) in info.disks.iter().zip(disk_rows).enumerate() {
        let muted = c.muted(&row.id);
        let shared = disk.shared_mounts.as_ref().map_or(0, Vec::len);
        let fstype = disk.fstype.clone().unwrap_or_default();
        let more = (shared > 0).then(|| {
            let tip: SharedString = model::pool_tooltip(c.privacy, &row.tooltip, shared, &fstype).into();
            div()
                .id(("disk-more", i))
                .flex_none()
                .px(px(4.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme::ACC_BD)
                .font_family(MONO)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::ACC)
                .child(format!("+{shared}"))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        });
        let (target, id, name) = (c.target.to_owned(), row.id.clone(), c.name.clone());
        let by_pattern = c.state.config.mutes.is_pattern_muted(c.target, &row.id);
        let toggle = mute_toggle(("disk-mute", i), muted, cx)
            .when(by_pattern, |b| b.disabled(true).tooltip("Muted by a wildcard pattern in config.json"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let now = this.toggle_warning_mute(&target, &id, cx);
                this.announce(
                    format!("{} a disk alert on {name} — numbers stay visible", if now { "Muted" } else { "Unmuted" }),
                    window,
                    cx,
                );
            }));
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.))
                .py(px(8.))
                .when(i > 0, |el| el.border_t_1().border_color(theme::BD))
                .child(div().flex_none().w(px(14.)).mt(px(4.)).child(theme::glyph(row.level, 12.)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(
                            // The name group grows to push the percentage right. Not
                            // `ml_auto` on the percentage: Taffy 0.9 (gpui 0.2.2) drops
                            // every gap in a row once an auto margin takes its free space.
                            h_row()
                                .gap(px(6.))
                                .min_w_0()
                                .child(
                                    h_row()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .font_family(MONO)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if muted { theme::TX3 } else { theme::TX })
                                                .child(truncated(model::mask_mount(c.privacy, i, &disk.mount))),
                                        )
                                        .children(more)
                                        // One line even when a probe measures it at width 0
                                        // (see `thm_ui::text`).
                                        .child(div().flex_none().text_size(px(11.)).text_color(theme::TX3).child(truncated(fstype))),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(MONO)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::status_color(row.level))
                                        .child(model::percent(row.value)),
                                ),
                        )
                        .child(
                            Progress::new(("disk-bar", i))
                                .xsmall()
                                .value((row.value * 100.0) as f32)
                                .color(theme::status_color(row.level)),
                        )
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(px(11.))
                                .text_color(theme::TX2)
                                .child(format!(
                                    "{} / {}",
                                    health::format_bytes(disk.used_bytes as f64),
                                    health::format_bytes(disk.total_bytes as f64)
                                )),
                        ),
                )
                .child(div().flex_none().self_center().child(toggle)),
        );
    }
    let body = if n == 0 {
        meta_inline("No filesystems reported.").into_any_element()
    } else {
        list.into_any_element()
    };
    panel()
        .child(heading("Storage").child(meta(format!(
            "{n} pool{} · fullest member shown",
            if n == 1 { "" } else { "s" }
        ))))
        .child(body)
}

// ---- workloads ----

fn workload_row(
    c: &Cockpit,
    containers: &[thm_core::ContainerMetrics],
    index: usize,
    cx: &mut Context<AppView>,
) -> Div {
    let w = &containers[index];
    let level = health::container_state(w);
    let id = health::container_warning_id(w);
    let muted = c.muted(&id);
    let by_pattern = c.state.config.mutes.is_pattern_muted(c.target, &id);
    let name = health::display_container_name(w, index, c.privacy);
    let detail = model::workload_detail(w);
    let tip: SharedString = format!("{name} — {detail}").into();
    let cpu = w.cpu_percent.map(|v| format!("{}%", health::to_fixed(v, if v < 10.0 { 1 } else { 0 })));
    let mem = w.mem_usage_bytes.map(|b| health::format_bytes(b as f64));
    let (target, host) = (c.target.to_owned(), c.name.clone());
    let toggle = mute_toggle(("wl-mute", index), muted, cx)
        .when(by_pattern, |b| b.disabled(true).tooltip("Muted by a wildcard pattern in config.json"))
        .on_click(cx.listener(move |this, _, window, cx| {
            let now = this.toggle_warning_mute(&target, &id, cx);
            this.announce(
                format!("{} a workload on {host} — it stays listed", if now { "Muted" } else { "Unmuted" }),
                window,
                cx,
            );
        }));
    let cell_text = |v: Option<String>| match v {
        Some(v) => div().font_family(MONO).child(v),
        None => na(),
    };
    h_row()
        .h(px(38.))
        .px(px(6.))
        .gap(px(8.))
        .border_b_1()
        .border_color(theme::hex(0x232831))
        .child(div().w(px(92.)).flex_none().min_w_0().child(status_text(level, model::state_word(w))))
        .child(
            div()
                .id(("wl-name", index))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .overflow_hidden()
                        .line_height(px(16.))
                        .font_family(MONO)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if muted { theme::TX3 } else { theme::TX })
                        .child(truncated(name)),
                )
                .child(
                    div().overflow_hidden().line_height(px(14.)).text_size(px(11.)).text_color(theme::TX3).child(truncated(detail)),
                )
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
        )
        .child(
            div().w(px(64.)).flex_none().flex().child(
                div()
                    .px(px(5.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::BD)
                    .bg(theme::S2)
                    .font_family(MONO)
                    .text_size(px(10.5))
                    .text_color(theme::TX2)
                    .child(model::runtime_of(w).as_str()),
            ),
        )
        .child(div().w(px(48.)).flex_none().flex().justify_end().child(cell_text(cpu)))
        .child(div().w(px(64.)).flex_none().flex().justify_end().child(cell_text(mem)))
        .child(toggle)
}
