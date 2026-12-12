//! Tooltip view for gpui's native `.tooltip(|window, cx| AnyView)`.
//!
//! ```ignore
//! div().id("x").tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
//! div().id("x").tooltip(thm_ui::tooltip("Refresh (r)"));
//! ```

use gpui::{AnyView, App, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use crate::theme::ActiveTheme as _;

/// A small text bubble shown next to the pointer.
pub struct Tooltip {
    text: SharedString,
}

impl Tooltip {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into() }
    }

    /// The view gpui shows; matches gpui-kit's `Tooltip::new(..).build(window, cx)`.
    pub fn build(self, _window: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| self).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // Tooltips open at the pointer; the margin keeps the bubble off the cursor.
        div().pl(px(10.)).pt(px(16.)).child(
            div()
                .max_w(px(360.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(5.))
                .border_1()
                .border_color(theme.control_border)
                .bg(theme.surface)
                .shadow_md()
                .text_color(theme.foreground)
                .text_size(theme.text_size_small)
                .child(self.text.clone()),
        )
    }
}

/// One-liner for `.tooltip(..)` on any stateful element.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}
