//! Persistent left sidebar (artboard `.side`): monitored hosts with status
//! glyphs, the Tailnet navigation (Fleet / Nodes / About) and a fleet
//! footer. Width [`theme::SIDEBAR_W`]; its top strip is a window drag
//! region holding the traffic lights.

use std::time::SystemTime;

use thm_ui::{Icon, IconName, ScrollableElement as _, Tooltip, truncated};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use thm_core::health::Level;

use crate::app_view::AppView;
use crate::format;
use crate::state::{AppState, View};
use crate::theme::{self, ChipKind, h_row};

/// Subtitle under a monitored host (artboard `sideSub`).
pub fn host_detail(state: &AppState, target: &str) -> String {
    let Some(device) = state.device_for(target) else {
        return if state.is_stale(target) {
            "Not on tailnet".into()
        } else if state.initial_scan_complete {
            "Tailnet unavailable".into()
        } else {
            "Waiting for tailnet".into()
        };
    };
    if !device.supports_metrics {
        return if device.is_self { "This Mac".into() } else { "Tailscale status only".into() };
    }
    if !device.online {
        return match format::ago_iso(&device.last_seen, SystemTime::now()) {
            Some(ago) => format!("Offline · {ago}"),
            None => "Offline".into(),
        };
    }
    let snapshot = state.snapshots.get(target);
    if let Some(snap) = snapshot
        && snap.host.is_none()
        && !snap.error.is_empty()
    {
        return "SSH error".into();
    }
    match state.host_summary(target).filter(|s| s.has_data) {
        Some(summary) => format!(
            "CPU {}% · RAM {}%",
            (summary.cpu_frac * 100.0).round(),
            (summary.mem_frac * 100.0).round()
        ),
        None if state.in_flight.as_deref() == Some(target) => "Fetching…".into(),
        None if state.queue.contains(target) => "Queued".into(),
        None => "Waiting for first scan".into(),
    }
}

fn section(label: String) -> Div {
    h_row()
        .justify_between()
        .pt(px(12.))
        .pb(px(4.))
        .px(px(8.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::TX3)
        .child(label)
}

fn row(id: impl Into<ElementId>, selected: bool, min_h: f32) -> Stateful<Div> {
    h_row()
        .id(id)
        .w_full()
        .gap(px(8.))
        .px(px(8.))
        .py(px(5.))
        .min_h(px(min_h))
        .rounded(px(7.))
        .border_1()
        .cursor_pointer()
        .when(selected, |el| el.bg(theme::ACC_BG).border_color(theme::ACC_BD))
        .when(!selected, |el| el.border_color(transparent_black()).hover(|s| s.bg(theme::ROW_HOVER)))
}

fn host_row(state: &AppState, index: usize, target: &str, cx: &mut Context<AppView>) -> Stateful<Div> {
    let level = state.indicator(target);
    let selected = state.view == View::Host && state.selected() == Some(target);
    let name = state.display_host(target);
    let alerts = if matches!(level, Level::Warn | Level::Fail) {
        state.issues(target).iter().filter(|i| matches!(i.state, Level::Warn | Level::Fail)).count()
    } else {
        0
    };
    let muted = state.config.mutes.is_host_muted(target);
    let is_self = state.device_for(target).is_some_and(|d| d.is_self);
    let trailing = if muted {
        Some(theme::chip("Muted", ChipKind::Muted))
    } else if alerts > 0 {
        Some(theme::count_badge(alerts, level))
    } else if is_self {
        Some(theme::chip("Self", ChipKind::SelfNode))
    } else {
        None
    };
    let tip: SharedString = if index < 9 {
        format!("{name} — {} · shortcut {}", theme::status_label(level), index + 1).into()
    } else {
        format!("{name} — {}", theme::status_label(level)).into()
    };
    let owned = target.to_owned();
    row(("side-host", index), selected, 42.)
        .child(theme::glyph(level, 12.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).overflow_hidden().child(truncated(name)))
                .child(
                    div()
                        .text_size(px(theme::TEXT_SMALL))
                        .text_color(if selected { theme::SEL_SUB } else { theme::TX3 })
                        .overflow_hidden()
                        .child(truncated(host_detail(state, target))),
                ),
        )
        .children(trailing)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.select_host(&owned, cx);
            this.focus_shell(window, cx);
        }))
}

fn nav_row(state: &AppState, view: View, icon: IconName, trailing: Option<Div>, cx: &mut Context<AppView>) -> Stateful<Div> {
    let selected = state.view == view;
    row(("side-view", view as usize), selected, 34.)
        .child(Icon::new(icon).size(px(15.)).text_color(if selected { theme::TX } else { theme::TX2 }))
        .child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).overflow_hidden().child(truncated(view.label())))
        .children(trailing)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.set_view(view, cx);
            this.focus_shell(window, cx);
        }))
}

fn fleet_badge(state: &AppState) -> Option<Div> {
    let counts = state.level_counts();
    let fail = counts.get(&Level::Fail).copied().unwrap_or(0);
    let warn = counts.get(&Level::Warn).copied().unwrap_or(0);
    if fail == 0 && warn == 0 {
        return None;
    }
    let item = |level: Level, n: usize| {
        h_row().gap(px(4.)).child(theme::glyph(level, 10.)).child(n.to_string())
    };
    Some(
        h_row()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(theme::TX2)
            .when(fail > 0, |el| el.child(item(Level::Fail, fail)))
            .when(warn > 0, |el| el.child(item(Level::Warn, warn))),
    )
}

fn footer(state: &AppState) -> Div {
    let monitored = state.monitored().len();
    let nodes = state.devices().len();
    let scanned = if !state.tailnet_error.is_empty() {
        div().text_color(theme::FAIL).overflow_hidden().child(truncated(format!("Tailnet error: {}", state.tailnet_error)))
    } else {
        let text = match state.tailnet_scanned_at {
            Some(at) => format!("Tailnet scanned {}", format::ago(at, SystemTime::now())),
            None => "Reading tailnet…".to_owned(),
        };
        div().child(text)
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(3.))
        .border_t_1()
        .border_color(theme::BD)
        .pt(px(10.))
        .pb(px(12.))
        .px(px(18.))
        .text_size(px(theme::TEXT_SMALL))
        .text_color(theme::TX3)
        .child(
            h_row()
                .gap(px(5.))
                .child(theme::glyph(state.fleet_level(), 10.))
                .child(
                    div()
                        .text_color(theme::TX2)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{}/{monitored} online", state.online_count())),
                )
                .child(format!("· {nodes} tailnet nodes")),
        )
        .child(div().font_family("Menlo").overflow_hidden().child(truncated(state.display_tailnet_name())))
        .child(scanned)
        .child(format!(
            "Host every {} · sweep every {}",
            format::cadence(state.config.host_scan_secs),
            format::cadence(state.config.all_hosts_scan_secs)
        ))
}

/// The whole sidebar column.
pub fn render(view: &AppView, _window: &mut Window, cx: &mut Context<AppView>) -> Div {
    let state = &view.state;
    let hosts: Vec<Stateful<Div>> =
        state.monitored().iter().enumerate().map(|(i, target)| host_row(state, i, target, cx)).collect();

    let edit = div()
        .id("side-edit")
        .px(px(4.))
        .py(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(theme::ACC)
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(theme::ROW_HOVER))
        .child("Edit")
        .on_click(cx.listener(|this, _, window, cx| {
            this.set_view(View::Nodes, cx);
            this.focus_shell(window, cx);
        }));

    let empty = hosts.is_empty().then(|| {
        div()
            .px(px(8.))
            .py(px(6.))
            .text_size(px(TEXT_META))
            .text_color(theme::TX3)
            .child("No hosts monitored yet. Pick machines in Nodes.")
    });

    let nodes_count = div().text_size(px(11.)).font_family("Menlo").text_color(theme::TX3).child(state.devices().len().to_string());
    let nav = [
        nav_row(state, View::Fleet, IconName::LayoutDashboard, fleet_badge(state), cx),
        nav_row(state, View::Nodes, IconName::Network, Some(nodes_count), cx),
        nav_row(state, View::About, IconName::Info, None, cx),
    ];

    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(theme::SIDEBAR_W))
        .h_full()
        .bg(theme::SIDE)
        .border_r_1()
        .border_color(theme::BD)
        .child(AppView::drag_region(div().id("side-drag").flex_none().h(px(theme::BAR_H)).w_full(), cx))
        .child(
            div().id("side-scroll").flex_1().min_h_0().overflow_y_scrollbar().child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(10.))
                    .pb(px(10.))
                    .child(section(format!("Monitored · {}", hosts.len())).child(edit))
                    .children(hosts)
                    .children(empty)
                    .child(section("Tailnet".to_owned()))
                    .children(nav),
            ),
        )
        .child(footer(state))
}

const TEXT_META: f32 = 11.5;
