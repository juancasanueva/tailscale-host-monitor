//! On/off switch (gpui-kit `Switch`).

use std::rc::Rc;

use gpui::{
    App, ElementId, Hsla, IntoElement, MouseButton, Pixels, RenderOnce, SharedString, StyleRefinement, Styled, Window,
    div, prelude::*, px,
};

use crate::button::{Handler, Size};
use crate::theme::ActiveTheme as _;
use crate::tooltip::tooltip;

/// Track width, track height and thumb size for a switch size.
pub fn switch_metrics(size: Size) -> (Pixels, Pixels, Pixels) {
    match size {
        Size::XSmall | Size::Small => (px(28.), px(16.), px(12.)),
        Size::Medium => (px(36.), px(20.), px(16.)),
    }
}

/// A toggle; `on_click` receives the new value (`!checked`).
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    disabled: bool,
    label: Option<SharedString>,
    color: Option<Hsla>,
    size: Size,
    tooltip: Option<SharedString>,
    on_click: Option<Handler<bool>>,
    style: StyleRefinement,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            checked: false,
            disabled: false,
            label: None,
            color: None,
            size: Size::Medium,
            tooltip: None,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Text right of the track.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Track colour when on (default: theme `switch_on`).
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    pub fn small(mut self) -> Self {
        self.size = Size::Small;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Accepted for gpui-kit parity (no accessibility tree in gpui 0.2.2).
    pub fn accessibility_label(self, _label: impl Into<SharedString>) -> Self {
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for Switch {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (w, h, knob) = switch_metrics(self.size);
        let inset = (h - knob) / 2.;
        let on = self.checked;
        let track = if on { self.color.unwrap_or(theme.switch_on) } else { theme.hover };
        let checked = self.checked;
        let mut el = div().id(self.id).flex().flex_row().items_center().gap(px(8.)).flex_none();
        el.style().refine(&self.style);
        el.child(
            div()
                .flex_none()
                .w(w)
                .h(h)
                .rounded(h)
                .border_1()
                .border_color(if on { track } else { theme.control_border })
                .bg(track)
                .child(
                    div()
                        .absolute()
                        .top(inset - px(1.))
                        .left(if on { w - knob - inset - px(1.) } else { inset - px(1.) })
                        .size(knob)
                        .rounded(knob)
                        .bg(theme.switch_thumb),
                ),
        )
        .when_some(self.label, |el, label| {
            el.child(div().text_size(theme.text_size).text_color(theme.muted_foreground).child(label))
        })
        .when_some(self.tooltip, |el, text| el.tooltip(tooltip(text)))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .map(|el| {
            if self.disabled {
                el.opacity(0.5)
            } else {
                el.cursor_pointer().when_some(self.on_click, |el, handler| {
                    el.on_click(move |_, window, cx| handler(&!checked, window, cx))
                })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::switch_metrics;
    use crate::button::Size;
    use gpui::px;

    #[test]
    fn thumb_fits_inside_the_track() {
        for size in [Size::Small, Size::Medium] {
            let (w, h, knob) = switch_metrics(size);
            assert!(knob < h && h < w, "{size:?}");
        }
        assert_eq!(switch_metrics(Size::Small), (px(28.), px(16.), px(12.)));
    }
}
