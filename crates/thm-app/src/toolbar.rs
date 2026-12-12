//! Toolbar over the main pane (artboard `.tb`): per-view title and
//! subtitle, scheduler status text, and the view's actions (refresh, SSH,
//! btop, rescan, open config) followed by the privacy toggle. The empty
//! area is a window drag region.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, IconName, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::{AppState, View};
use crate::theme::{self, ChipKind, ControlSize as _, h_row};

fn title(text: String) -> Div {
    div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(text)
}

fn subtitle(text: String) -> Div {
    div().text_size(px(theme::TEXT_SMALL)).text_color(theme::TX3).truncate().child(text)
}

fn separator() -> Div {
    div().flex_none().w(px(1.)).h(px(20.)).mx(px(4.)).bg(theme::BD)
}

fn host_subtitle(state: &AppState, target: &str) -> String {
    if state.is_stale(target) {
        return "Monitored target with no matching tailnet device".to_owned();
    }
    let host = state.snapshots.get(target).and_then(|s| s.host.as_ref());
    let device = state.device_for(target);
    let os = host
        .and_then(|h| h.os_name.clone())
        .or_else(|| device.map(|d| d.os.clone()))
        .filter(|s| !s.is_empty());
    let kernel = host.and_then(|h| h.kernel.clone()).filter(|s| !s.is_empty());
    let dns = state.display_dns(target);
    let parts: Vec<String> = [os, kernel, (!dns.is_empty()).then_some(dns)].into_iter().flatten().collect();
    if parts.is_empty() { "Waiting for tailnet".to_owned() } else { parts.join(" · ") }
}

fn privacy_button(state: &AppState, cx: &mut Context<AppView>) -> Button {
    let on = state.privacy();
    Button::new("tb-privacy")
        .small()
        .control()
        .icon(if on { IconName::EyeOff } else { IconName::Eye })
        .label(if on { "Privacy on" } else { "Privacy" })
        .selected(on)
        .when(on, |b| {
            // Artboard `.btn[aria-pressed=true]`: accent background, light text.
            b.custom(
                ButtonCustomVariant::new(cx)
                    .color(theme::ACC_BG)
                    .foreground(theme::PRESSED_TX)
                    .hover(theme::ACC_BD)
                    .active(theme::ACC_BD),
            )
            .border_color(theme::ACC_BD)
        })
        .tooltip("Mask hostnames, IPs, mounts, workloads (P)")
        .child(theme::kbd("P"))
        .on_click(cx.listener(|this, _, window, cx| this.toggle_privacy(window, cx)))
}

/// The toolbar row.
pub fn render(view: &AppView, _window: &mut Window, cx: &mut Context<AppView>) -> Stateful<Div> {
    let state = &view.state;
    let mut heading = h_row().gap(px(10.)).min_w_0();
    let sub;
    let mut actions: Vec<AnyElement> = Vec::new();

    match state.view {
        View::Host => match state.selected().map(str::to_owned) {
            None => {
                heading = heading.child(title("No host selected".into()));
                sub = subtitle("Pick machines to monitor in Nodes".into());
            }
            Some(target) => {
                let level = state.indicator(&target);
                let is_self = state.device_for(&target).is_some_and(|d| d.is_self);
                let muted = state.config.mutes.is_host_muted(&target);
                heading = heading
                    .child(title(state.display_host(&target)))
                    .child(theme::status_tag(level, None))
                    .when(is_self, |el| el.child(theme::chip("Self", ChipKind::SelfNode)))
                    .when(muted, |el| el.child(theme::chip("Muted", ChipKind::Muted)));
                sub = subtitle(host_subtitle(state, &target));
                let (ssh_ok, btop_ok) = (state.can_ssh(&target), state.can_btop(&target));
                let (t1, t2, t3) = (target.clone(), target.clone(), target);
                actions.push(
                    Button::new("tb-refresh")
                        .small()
                        .control()
                        .icon(IconName::RefreshCw)
                        .label("Refresh")
                        .tooltip("Refresh this host (r)")
                        .on_click(cx.listener(move |this, _, window, cx| this.refresh_host(&t1, window, cx)))
                        .into_any_element(),
                );
                actions.push(
                    Button::new("tb-ssh")
                        .small()
                        .control()
                        .icon(IconName::SquareTerminal)
                        .label("SSH")
                        .disabled(!ssh_ok)
                        .tooltip(if ssh_ok { "SSH in a terminal tab (T)" } else { "SSH needs an online host" })
                        .on_click(cx.listener(move |this, _, window, cx| this.open_ssh(&t2, window, cx)))
                        .into_any_element(),
                );
                actions.push(
                    Button::new("tb-btop")
                        .small()
                        .control()
                        .icon(IconName::ChartPie)
                        .label("btop")
                        .disabled(!btop_ok)
                        .tooltip(if btop_ok { "btop in a terminal tab (B)" } else { "btop needs an online Linux host" })
                        .on_click(cx.listener(move |this, _, window, cx| this.open_btop(&t3, window, cx)))
                        .into_any_element(),
                );
            }
        },
        View::Fleet => {
            heading = heading.child(title("Fleet".into())).child(theme::status_tag(state.fleet_level(), None));
            sub = subtitle(format!(
                "{}/{} monitored online · {} tailnet nodes",
                state.online_count(),
                state.monitored().len(),
                state.devices().len()
            ));
            actions.push(
                Button::new("tb-refresh-all")
                    .small()
                    .control()
                    .icon(IconName::RefreshCw)
                    .label("Refresh all")
                    .tooltip("Refresh every host (R)")
                    .on_click(cx.listener(|this, _, window, cx| this.refresh_all(window, cx)))
                    .into_any_element(),
            );
        }
        View::Nodes => {
            heading = heading.child(title("Nodes".into()));
            sub = subtitle(format!(
                "Choose which tailnet machines are monitored · {} selected",
                state.monitored().len()
            ));
            actions.push(
                Button::new("tb-rescan")
                    .small()
                    .control()
                    .icon(IconName::RefreshCw)
                    .label("Rescan tailnet")
                    .loading(state.tailnet_scanning)
                    .tooltip("Run tailscale status --json now")
                    .on_click(cx.listener(|this, _, _, cx| this.rescan_tailnet(cx)))
                    .into_any_element(),
            );
        }
        View::About => {
            heading = heading.child(title("About".into()));
            sub = subtitle("Version, fleet counts and keyboard shortcuts".into());
            actions.push(
                Button::new("tb-config")
                    .small()
                    .control()
                    .icon(IconName::FileText)
                    .label("Open config")
                    .tooltip("Open config.json (E)")
                    .on_click(cx.listener(|this, _, window, cx| this.open_config(window, cx)))
                    .into_any_element(),
            );
        }
    }

    let status = state.status_text();
    let bar = h_row()
        .id("toolbar")
        .flex_none()
        .h(px(theme::BAR_H))
        .w_full()
        .justify_between()
        .gap(px(16.))
        .pl(px(20.))
        .pr(px(14.))
        .border_b_1()
        .border_color(theme::BD)
        .child(div().flex().flex_col().min_w_0().flex_1().child(heading).child(sub))
        .child(
            h_row()
                .flex_none()
                .gap(px(6.))
                .when(!status.is_empty(), |el| {
                    el.child(
                        div()
                            .max_w(px(260.))
                            .mr(px(6.))
                            .text_size(px(theme::TEXT_SMALL))
                            .text_color(theme::TX3)
                            .truncate()
                            .child(status),
                    )
                })
                .children(actions)
                .child(separator())
                .child(privacy_button(state, cx)),
        );
    AppView::drag_region(bar, cx)
}
