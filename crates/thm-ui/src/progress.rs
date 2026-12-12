//! Progress bar (gpui-kit `Progress`) and loading skeleton (`Skeleton`).

use gpui::{
    Animation, AnimationExt as _, App, ElementId, Hsla, IntoElement, Pixels, RenderOnce, SharedString, StyleRefinement,
    Styled, Window, div, prelude::*, pulsating_between, px, relative,
};

use crate::button::Size;
use crate::theme::ActiveTheme as _;

/// Clamp a percentage to 0–100 (NaN → 0).
pub fn clamp_percent(value: f32) -> f32 {
    if value.is_nan() { 0.0 } else { value.clamp(0.0, 100.0) }
}

/// A horizontal bar filled to `value` percent.
#[derive(IntoElement)]
pub struct Progress {
    id: ElementId,
    value: f32,
    color: Option<Hsla>,
    height: Pixels,
    style: StyleRefinement,
}

impl Progress {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), value: 0.0, color: None, height: px(8.), style: StyleRefinement::default() }
    }

    /// Fill percentage, clamped to 0–100.
    pub fn value(mut self, value: f32) -> Self {
        self.value = clamp_percent(value);
        self
    }

    /// Fill colour (default: theme accent).
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Bar height.
    pub fn with_size(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }

    /// 6 px tall.
    pub fn small(self) -> Self {
        self.with_size(Self::height_for(Size::Small))
    }

    /// 4 px tall.
    pub fn xsmall(self) -> Self {
        self.with_size(Self::height_for(Size::XSmall))
    }

    /// Bar height for a size.
    pub fn height_for(size: Size) -> Pixels {
        match size {
            Size::XSmall => px(4.),
            Size::Small => px(6.),
            Size::Medium => px(8.),
        }
    }

    pub fn current(&self) -> f32 {
        self.value
    }

    /// Accepted for gpui-kit parity (no accessibility tree in gpui 0.2.2).
    pub fn accessibility_label(self, _label: impl Into<SharedString>) -> Self {
        self
    }
}

impl Styled for Progress {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Progress {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let mut el = div().id(self.id).w_full().h(self.height).rounded(self.height).bg(theme.hover).overflow_hidden();
        el.style().refine(&self.style);
        el.child(
            div()
                .h_full()
                .w(relative(self.value / 100.0))
                .rounded(self.height)
                .bg(self.color.unwrap_or(theme.accent)),
        )
    }
}

/// A pulsing placeholder block; size it with [`Styled`].
#[derive(IntoElement, Default)]
pub struct Skeleton {
    style: StyleRefinement,
}

impl Skeleton {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Styled for Skeleton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Skeleton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut el = div().w_full().h(px(16.)).rounded(px(4.)).bg(cx.theme().raised);
        el.style().refine(&self.style);
        el.with_animation(
            "thm-ui-skeleton",
            Animation::new(std::time::Duration::from_secs(2)).repeat().with_easing(pulsating_between(0.45, 1.0)),
            |el, delta| el.opacity(delta),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Progress, clamp_percent};

    #[test]
    fn percentages_are_clamped() {
        assert_eq!(clamp_percent(-5.0), 0.0);
        assert_eq!(clamp_percent(42.5), 42.5);
        assert_eq!(clamp_percent(140.0), 100.0);
        assert_eq!(clamp_percent(f32::NAN), 0.0);
        assert_eq!(clamp_percent(f32::INFINITY), 100.0);
        assert_eq!(Progress::new("p").value(250.0).current(), 100.0);
    }
}
