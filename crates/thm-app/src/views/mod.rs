//! Main-pane views. Each module owns exactly one view; later tasks fill
//! them in independently, so the shell depends only on this contract.
//!
//! # View contract
//!
//! Every view module exports one struct (`HostView`, `FleetView`,
//! `NodesView`, `AboutView`) with:
//!
//! ```ignore
//! impl XView {
//!     /// Called once by the shell when the window opens. Create any
//!     /// gpui-kit entities the view needs here (`InputState`,
//!     /// `TableState<Delegate>`, …) with `cx.new(..)`.
//!     pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self;
//!
//!     /// Called on every shell render while the view is current. Returns
//!     /// the main-pane content; the shell already provides the scroll
//!     /// container, 16/20 px padding and 12 px vertical gap between
//!     /// top-level children, and the toolbar/sidebar.
//!     pub fn render(&mut self, state: &AppState, window: &mut Window, cx: &mut Context<AppView>) -> AnyElement;
//! }
//! ```
//!
//! Rules:
//! - Read data only from `&AppState` (see `state.rs`): config, tailnet
//!   devices, snapshots/previous/history, judgements (`summary`,
//!   `indicator`, `issues`, `host_summary`, `fleet_level`) and capabilities
//!   (`can_ssh`, `can_btop`, `can_fetch`, `is_stale`).
//! - Mutate only through `AppView` commands inside listeners, e.g.
//!   `cx.listener(|this: &mut AppView, _, window, cx| this.select_host(&t, cx))`.
//!   Commands: `set_view`, `select_host`, `refresh_host`, `refresh_all`,
//!   `rescan_tailnet`, `open_ssh`, `open_btop`, `toggle_privacy`,
//!   `open_config`, `toggle_monitored`, `remove_target`,
//!   `toggle_host_mute`, `toggle_warning_mute`, `update_config` (any other
//!   config edit: cadences, order, `mute_all`), `announce` (toast),
//!   `focus_shell` (return keyboard focus to the shell).
//!   View-local UI state (sort mode, filters, scroll) lives on the view
//!   struct and is reachable as `this.views.<view>` inside listeners.
//! - Privacy (S3g): show host names via `state.display_host` /
//!   `state.display_device`, IPs via `state.display_ip`, DNS via
//!   `state.display_dns`, and metric rows / workloads / errors via
//!   thm-core's `health::display_*` helpers with `state.privacy()`.
//!   `crate::privacy` has the raw maskers.
//! - Status visuals come from `crate::theme` (`glyph`, `status_tag`,
//!   `status_color`, `chip`, `count_badge`, `kbd`, palette constants);
//!   never show status by colour alone.
//! - Text inputs automatically suspend single-key shortcuts (bindings use
//!   `AppView && !Input`).
//! - `NodesView::focus_search` is the `/` shortcut hook; keep its signature.

pub mod about;
pub mod fleet;
pub mod host;
pub mod nodes;

use gpui_kit::*;

use crate::app_view::AppView;
use crate::state::{AppState, View};
use crate::theme;

pub use about::AboutView;
pub use fleet::FleetView;
pub use host::HostView;
pub use nodes::NodesView;

/// All views, owned by [`AppView`] (`this.views`).
pub struct Views {
    pub host: HostView,
    pub fleet: FleetView,
    pub nodes: NodesView,
    pub about: AboutView,
}

impl Views {
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        Self {
            host: HostView::new(window, cx),
            fleet: FleetView::new(window, cx),
            nodes: NodesView::new(window, cx),
            about: AboutView::new(window, cx),
        }
    }

    /// Content of the current view.
    pub fn render(&mut self, state: &AppState, window: &mut Window, cx: &mut Context<AppView>) -> AnyElement {
        match state.view {
            View::Host => self.host.render(state, window, cx),
            View::Fleet => self.fleet.render(state, window, cx),
            View::Nodes => self.nodes.render(state, window, cx),
            View::About => self.about.render(state, window, cx),
        }
    }
}

/// Placeholder panel used until a view is implemented.
pub fn placeholder(heading: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    panel()
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).mb(px(4.)).child(heading.into()))
        .child(div().text_color(theme::TX2).child(detail.into()))
}

/// Panel surface (artboard `.panel`).
pub fn panel() -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .bg(theme::S1)
        .border_1()
        .border_color(theme::BD)
        .rounded(px(10.))
        .py(px(12.))
        .px(px(14.))
}
