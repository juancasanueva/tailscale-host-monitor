//! Fleet matrix (T8): every monitored host with link, CPU, memory, worst
//! disk and workloads; sortable; click → Host. Placeholder until T8.

use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::AppState;
use crate::views::placeholder;

pub struct FleetView {}

impl FleetView {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {}
    }

    pub fn render(&mut self, state: &AppState, _window: &mut Window, _cx: &mut Context<AppView>) -> AnyElement {
        placeholder(
            "Fleet",
            format!("{} monitored hosts · sortable matrix of link, CPU, memory, disk and workloads.", state.monitored().len()),
        )
        .into_any_element()
    }
}
