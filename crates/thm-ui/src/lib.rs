//! Hand-built widgets for Tailscale Host Monitor on Zed's official `gpui`
//! 0.2.2 crate (replacing gpui-kit's components).
//!
//! Call [`init`] once at startup and serve [`Assets`] from the application:
//!
//! ```ignore
//! gpui::Application::new().with_assets(thm_ui::Assets).run(|cx| {
//!     thm_ui::init(cx);
//!     thm_ui::Theme::set(my_theme, cx); // optional; defaults to the dark palette
//! });
//! ```

pub mod button;
pub mod icon;
pub mod input;
pub mod progress;
pub mod scroll;
pub mod splitter;
pub mod switch;
pub mod tabs;
pub mod text;
pub mod theme;
pub mod toast;
pub mod tooltip;

pub use button::{Button, ButtonCustomVariant, ButtonGroup, ButtonVariant, Size};
pub use icon::{Assets, Icon, IconName};
pub use input::{Input, InputEvent, InputState};
pub use progress::{Progress, Skeleton};
pub use scroll::{ScrollArea, ScrollableElement};
pub use splitter::{SplitState, VSplit, v_split};
pub use switch::Switch;
pub use tabs::{Tab, TabBar};
pub use text::{Text, truncated, wrapped};
pub use theme::{ActiveTheme, Theme};
pub use toast::Toasts;
pub use tooltip::{Tooltip, tooltip};

/// Install the default theme (unless the app already set one) and the text
/// input key bindings.
pub fn init(cx: &mut gpui::App) {
    if !cx.has_global::<Theme>() {
        cx.set_global(Theme::default());
    }
    input::init(cx);
}
