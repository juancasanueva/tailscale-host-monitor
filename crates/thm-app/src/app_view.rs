//! Root view: tab shell plus a placeholder body that proves the async
//! tailnet wiring end to end. T5–T9 replace the body with the real tabs.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use thm_core::TailnetSnapshot;

use crate::theme::Status;

/// Top-level tabs, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTab {
    Host,
    Fleet,
    Nodes,
    About,
}

impl AppTab {
    pub const ALL: [AppTab; 4] = [AppTab::Host, AppTab::Fleet, AppTab::Nodes, AppTab::About];

    pub fn label(self) -> &'static str {
        match self {
            AppTab::Host => "Host",
            AppTab::Fleet => "Fleet",
            AppTab::Nodes => "Nodes",
            AppTab::About => "About",
        }
    }
}

pub struct AppView {
    focus_handle: FocusHandle,
    tab: AppTab,
    tailnet: Option<TailnetSnapshot>,
    _tailnet_task: Task<()>,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let tailnet_task = cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_spawn(async move { thm_core::collect_tailnet_snapshot() })
                .await;
            // The view may already be gone (window closed); nothing to do then.
            let _ = this.update(cx, |view, cx| {
                view.tailnet = Some(snapshot);
                cx.notify();
            });
        });

        Self { focus_handle, tab: AppTab::Host, tailnet: None, _tailnet_task: tailnet_task }
    }

    fn render_tailnet(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snapshot) = &self.tailnet else {
            return v_flex()
                .gap_2()
                .child(div().text_color(Status::Unknown.color(cx)).child("Reading tailnet…"));
        };

        let backend = match snapshot.backend_state.as_str() {
            "Running" => Status::Pass,
            "Unavailable" | "Invalid" => Status::Fail,
            _ => Status::Warn,
        };
        let online = snapshot.devices.iter().filter(|d| d.online).count();
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;

        let summary = h_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_1()
                    .child(div().text_color(muted).child("Backend"))
                    .child(div().text_color(backend.color(cx)).child(snapshot.backend_state.clone())),
            )
            .child(div().child(format!(
                "{} devices · {online} online",
                snapshot.devices.len()
            )))
            .when_some(snapshot.version.clone(), |el, version| {
                el.child(div().text_color(muted).child(format!("tailscale {version}")))
            });

        let error = (!snapshot.error.is_empty())
            .then(|| div().text_color(Status::Fail.color(cx)).child(snapshot.error.clone()));

        let rows = snapshot.devices.iter().map(|device| {
            let (status, label) =
                if device.online { (Status::Pass, "online") } else { (Status::Idle, "offline") };
            h_flex()
                .gap_2()
                .py_1()
                .border_b_1()
                .border_color(border)
                .child(div().flex_1().child(device.name.clone()))
                .when(device.is_self, |el| el.child(Status::Unknown.tag().small().child("SELF")))
                .child(status.tag().small().child(label))
        });

        v_flex()
            .gap_3()
            .flex_1()
            .min_h_0()
            .child(summary)
            .children(error)
            .child(
                div()
                    .id("tailnet-devices")
                    .flex_1()
                    .min_h_0()
                    .child(v_flex().children(rows))
                    .overflow_y_scrollbar(),
            )
    }
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = AppTab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);

        v_flex()
            .key_context("AppView")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p_4()
            .gap_4()
            .child(
                TabBar::new("app-tabs")
                    .segmented()
                    .selected_index(selected)
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        if let Some(tab) = AppTab::ALL.get(*ix) {
                            this.tab = *tab;
                            cx.notify();
                        }
                    }))
                    .children(AppTab::ALL.map(|t| Tab::new().label(t.label()))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .child(
                        div()
                            .text_lg()
                            .child(format!("{} — placeholder", self.tab.label())),
                    )
                    .child(self.render_tailnet(cx)),
            )
    }
}
