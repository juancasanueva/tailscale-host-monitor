//! Nodes manager (T6): search and filter tailnet machines, choose which
//! are monitored, remove stale targets. Placeholder until T6; the search
//! input and [`NodesView::focus_search`] (the `/` shortcut hook) already exist.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::IconName;
use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::AppState;
use crate::views::placeholder;

pub struct NodesView {
    /// Search field (hostname, DNS name, IP, OS, tag).
    pub search: Entity<InputState>,
}

impl NodesView {
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search hostname, DNS name, IP, OS or tag"));
        Self { search }
    }

    /// `/` shortcut: focus the search field (the shell already switched to Nodes).
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    pub fn render(&mut self, state: &AppState, _window: &mut Window, _cx: &mut Context<AppView>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Input::new(&self.search).prefix(gpui_kit::component::Icon::new(IconName::Search)).cleanable(true))
            .child(placeholder(
                "Nodes",
                format!("{} tailnet nodes · {} monitored.", state.devices().len(), state.monitored().len()),
            ))
            .into_any_element()
    }
}
