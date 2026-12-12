//! Tab strip (gpui-kit `TabBar` / `Tab`).
//!
//! ```ignore
//! TabBar::new("terminal-tabs")
//!     .selected_index(ix)
//!     .on_click(cx.listener(|this, ix: &usize, window, cx| ..))
//!     .children(tabs.map(|t| Tab::new().label(t.label).suffix(close_button)))
//! ```
//!
//! A press on a tab's suffix (its close button) never selects the tab.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, IntoElement, MouseButton, RenderOnce, SharedString, StyleRefinement, Styled, Window,
    div, prelude::*, px,
};

use crate::button::{Handler, Size};
use crate::theme::ActiveTheme as _;

/// One tab: label plus optional prefix and suffix elements.
#[derive(Default)]
pub struct Tab {
    label: Option<SharedString>,
    prefix: Option<AnyElement>,
    suffix: Option<AnyElement>,
}

impl Tab {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.prefix = Some(prefix.into_any_element());
        self
    }

    /// Trailing element, typically a close button; pressing it does not
    /// select the tab.
    pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
        self.suffix = Some(suffix.into_any_element());
        self
    }
}

/// A row of [`Tab`]s with one selected.
#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    tabs: Vec<Tab>,
    selected: usize,
    size: Size,
    on_click: Option<Handler<usize>>,
    style: StyleRefinement,
}

impl TabBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tabs: Vec::new(),
            selected: 0,
            size: Size::Medium,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn child(mut self, tab: Tab) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn children(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    pub fn selected_index(mut self, ix: usize) -> Self {
        self.selected = ix;
        self
    }

    /// 30 px strip instead of 34 px.
    pub fn small(mut self) -> Self {
        self.size = Size::Small;
        self
    }

    /// Called with the index of a clicked tab.
    pub fn on_click(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for TabBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for TabBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let height = if self.size == Size::Medium { px(34.) } else { px(30.) };
        let mut bar = div()
            .id(self.id)
            .flex()
            .flex_row()
            .flex_none()
            .items_end()
            .h(height)
            .w_full()
            .overflow_x_scroll()
            .bg(theme.surface)
            .border_b_1()
            .border_color(theme.border);
        bar.style().refine(&self.style);
        let selected = self.selected;
        let on_click = self.on_click;
        bar.children(self.tabs.into_iter().enumerate().map(|(ix, tab)| {
            let active = ix == selected;
            let on_click = on_click.clone();
            div()
                .id(("thm-ui-tab", ix))
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h_full()
                .pl(px(12.))
                .pr(if tab.suffix.is_some() { px(6.) } else { px(12.) })
                .border_r_1()
                .border_color(theme.border)
                .text_size(theme.text_size_small)
                .whitespace_nowrap()
                .cursor_pointer()
                .map(|el| {
                    if active {
                        el.relative().bg(theme.background).text_color(theme.foreground).child(
                            div().absolute().top_0().left_0().right_0().h(px(2.)).bg(theme.accent),
                        )
                    } else {
                        el.text_color(theme.muted_foreground)
                            .hover(|s| s.bg(theme.raised).text_color(theme.foreground))
                    }
                })
                .children(tab.prefix)
                .children(tab.label)
                .when_some(tab.suffix, |el, suffix| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            // The tab's click needs this press; keep it from bubbling.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(suffix),
                    )
                })
                .when_some(on_click, |el, handler| el.on_click(move |_, window, cx| handler(&ix, window, cx)))
        }))
    }
}
