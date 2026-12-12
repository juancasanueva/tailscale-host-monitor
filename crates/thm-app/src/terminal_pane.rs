//! Terminal pane (S2, S3): one tab per terminal session, shown below the
//! main area while at least one session exists. [`Tabs`] is the pure tab
//! bookkeeping; [`TerminalPane`] owns the sessions for `AppView`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::AppState;
use crate::system::BTOP_COMMAND;
use crate::terminal::{TerminalEvent, TerminalSession};
use crate::theme;

/// Tabs with one selected item (pure bookkeeping, no gpui).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tabs<T> {
    items: Vec<T>,
    selected: usize,
}

impl<T> Default for Tabs<T> {
    fn default() -> Self {
        Self { items: Vec::new(), selected: 0 }
    }
}

impl<T> Tabs<T> {
    /// Append `item` and select it; returns its index.
    pub fn push(&mut self, item: T) -> usize {
        self.items.push(item);
        self.selected = self.items.len() - 1;
        self.selected
    }

    /// Select tab `ix`; false when out of range.
    pub fn select(&mut self, ix: usize) -> bool {
        let ok = ix < self.items.len();
        if ok {
            self.selected = ix;
        }
        ok
    }

    /// Remove tab `ix`. Closing the selected tab selects its right
    /// neighbour, or the left one when it was last.
    pub fn remove(&mut self, ix: usize) -> Option<T> {
        if ix >= self.items.len() {
            return None;
        }
        let item = self.items.remove(ix);
        if ix < self.selected || self.selected >= self.items.len() {
            self.selected = self.selected.saturating_sub(1);
        }
        Some(item)
    }

    pub fn selected_index(&self) -> Option<usize> {
        (!self.items.is_empty()).then_some(self.selected)
    }

    pub fn selected(&self) -> Option<&T> {
        self.items.get(self.selected)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.items.iter()
    }
}

/// What a session runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ssh,
    Btop,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Ssh => "ssh",
            Kind::Btop => "btop",
        }
    }
}

/// Tab label: display host (privacy-aware, from `AppState::display_host`),
/// what it runs, and whether it exited.
pub fn tab_label(host: &str, kind: Kind, exited: bool) -> String {
    let label = format!("{host} · {}", kind.word());
    if exited { format!("{label} (exited)") } else { label }
}

/// One open session and its event subscription.
struct Session {
    view: Entity<TerminalSession>,
    _events: Subscription,
}

/// The sessions `AppView` owns; dropping one kills its `ssh`.
#[derive(Default)]
pub struct TerminalPane {
    tabs: Tabs<Session>,
}

impl TerminalPane {
    /// Open `ssh -t -- <target>` (or btop) as a new, selected, focused tab.
    pub fn open(&mut self, target: &str, kind: Kind, window: &mut Window, cx: &mut Context<AppView>) -> Result<(), String> {
        let command = match kind {
            Kind::Ssh => None,
            Kind::Btop => Some(BTOP_COMMAND),
        };
        let view = TerminalSession::open(target, command, cx)?;
        // Exit and title changes only change the tab strip.
        let events = cx.subscribe(&view, |_, _, _: &TerminalEvent, cx| cx.notify());
        window.focus(&view.focus_handle(cx), cx);
        self.tabs.push(Session { view, _events: events });
        cx.notify();
        Ok(())
    }

    /// Show tab `ix` and focus it.
    pub fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<AppView>) {
        if self.tabs.select(ix) {
            self.focus_selected(window, cx);
            cx.notify();
        }
    }

    /// Close tab `ix` (kills its `ssh`). Returns whether the pane is now empty.
    pub fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<AppView>) -> bool {
        let was_focused = self.has_focus(window, cx);
        if self.tabs.remove(ix).is_some() {
            if was_focused {
                self.focus_selected(window, cx);
            }
            cx.notify();
        }
        self.tabs.is_empty()
    }

    /// Index of the selected tab.
    pub fn selected_index(&self) -> Option<usize> {
        self.tabs.selected_index()
    }

    /// Whether a session (or something inside it) has keyboard focus.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.tabs.iter().any(|s| s.view.focus_handle(cx).contains_focused(window, cx))
    }

    fn focus_selected(&self, window: &mut Window, cx: &mut App) {
        if let Some(session) = self.tabs.selected() {
            window.focus(&session.view.focus_handle(cx), cx);
        }
    }
}

/// The pane: a tab strip over the selected session (`None` without sessions).
pub fn render(pane: &TerminalPane, state: &AppState, cx: &mut Context<AppView>) -> Option<Div> {
    let selected = pane.tabs.selected()?.view.clone();
    let tabs = pane.tabs.iter().enumerate().map(|(ix, session)| {
        let s = session.view.read(cx);
        let kind = if s.command().is_some() { Kind::Btop } else { Kind::Ssh };
        let label = tab_label(&state.display_host(s.host()), kind, s.has_exited());
        Tab::new().label(label).suffix(
            Button::new(("close-tab", ix))
                .icon(IconName::Close)
                .xsmall()
                .ghost()
                .tab_stop(false)
                .tooltip("Close (kills the session)")
                .on_click(cx.listener(move |this, _, window, cx| {
                    // Close without also selecting the tab.
                    cx.stop_propagation();
                    this.close_terminal_tab(ix, window, cx);
                })),
        )
    });
    Some(
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::BG)
            .border_t_1()
            .border_color(theme::BD)
            .child(
                TabBar::new("terminal-tabs")
                    .small()
                    .selected_index(pane.tabs.selected_index().unwrap_or(0))
                    .on_click(cx.listener(|this, ix: &usize, window, cx| this.terminals.select(*ix, window, cx)))
                    .children(tabs),
            )
            .child(div().flex_1().min_h_0().child(selected)),
    )
}

#[cfg(test)]
mod tests {
    use super::{Kind, Tabs, tab_label};

    fn tabs(n: usize) -> Tabs<usize> {
        let mut tabs = Tabs::default();
        for i in 0..n {
            tabs.push(i);
        }
        tabs
    }

    #[test]
    fn new_tabs_are_selected() {
        let mut t = Tabs::default();
        assert_eq!((t.selected_index(), t.selected()), (None, None));
        assert_eq!(t.push("a"), 0);
        assert_eq!(t.push("b"), 1);
        assert_eq!((t.selected_index(), t.selected()), (Some(1), Some(&"b")));
    }

    #[test]
    fn select_ignores_out_of_range() {
        let mut t = tabs(3);
        assert!(t.select(0));
        assert!(!t.select(3));
        assert_eq!(t.selected(), Some(&0));
    }

    #[test]
    fn closing_the_selected_tab_selects_a_neighbour() {
        let mut t = tabs(3);
        t.select(1);
        assert_eq!(t.remove(1), Some(1));
        assert_eq!(t.selected(), Some(&2), "right neighbour");
        assert_eq!(t.remove(1), Some(2));
        assert_eq!(t.selected(), Some(&0), "left neighbour when it was last");
    }

    #[test]
    fn closing_another_tab_keeps_the_selection() {
        let mut t = tabs(3);
        t.select(2);
        assert_eq!(t.remove(0), Some(0));
        assert_eq!(t.selected(), Some(&2));
        t.select(0);
        assert_eq!(t.remove(1), Some(2));
        assert_eq!(t.selected(), Some(&1));
        assert_eq!(t.remove(7), None);
        assert_eq!(t.iter().copied().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn closing_the_last_tab_empties_the_pane() {
        let mut t = tabs(1);
        assert_eq!(t.remove(0), Some(0));
        assert!(t.is_empty());
        assert_eq!((t.selected_index(), t.selected()), (None, None));
        assert_eq!(t.push(9), 0);
        assert_eq!(t.selected(), Some(&9));
    }

    #[test]
    fn labels_show_host_kind_and_exit() {
        assert_eq!(tab_label("nas", Kind::Ssh, false), "nas · ssh");
        assert_eq!(tab_label("host-2", Kind::Btop, false), "host-2 · btop");
        assert_eq!(tab_label("nas", Kind::Ssh, true), "nas · ssh (exited)");
    }
}
