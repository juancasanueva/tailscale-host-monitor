//! Host cockpit (T7): alert list first, then facts, vitals, disks and
//! workloads for the selected host. Placeholder until T7.

use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::AppState;
use crate::views::placeholder;

pub struct HostView {}

impl HostView {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {}
    }

    pub fn render(&mut self, state: &AppState, _window: &mut Window, _cx: &mut Context<AppView>) -> AnyElement {
        match state.selected() {
            Some(target) => placeholder(
                format!("Host cockpit — {}", state.display_host(target)),
                "Alerts, vitals, disks and workloads for the selected host.",
            ),
            None => placeholder("No host selected", "Pick machines to monitor in Nodes, then select one in the sidebar."),
        }
        .into_any_element()
    }
}
