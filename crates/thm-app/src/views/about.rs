//! About (T9): app and daemon version, fleet counts, shortcut reference.
//! Placeholder until T9.

use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::AppState;
use crate::views::placeholder;

pub struct AboutView {}

impl AboutView {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {}
    }

    pub fn render(&mut self, state: &AppState, _window: &mut Window, _cx: &mut Context<AppView>) -> AnyElement {
        let daemon = state.tailnet.as_ref().and_then(|t| t.version.clone()).unwrap_or_else(|| "—".into());
        placeholder(
            "About",
            format!("Tailscale Host Monitor {} · tailscale {daemon} · shortcut reference.", env!("CARGO_PKG_VERSION")),
        )
        .into_any_element()
    }
}
