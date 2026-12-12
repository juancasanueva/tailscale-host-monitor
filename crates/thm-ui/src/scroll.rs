//! Vertical scrolling with a drawn scrollbar thumb (gpui draws none).
//!
//! ```ignore
//! div().id("side-scroll").flex_1().min_h_0().overflow_y_scrollbar().child(list)
//! ```
//!
//! The element itself scrolls (`overflow_y_scroll` + a [`ScrollHandle`]
//! kept across frames under its id); a zero-size canvas painted last draws
//! the thumb from the handle's live bounds and offset.

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, IntoElement, ParentElement, Pixels, RenderOnce, ScrollHandle, Stateful,
    StyleRefinement, Styled, Window, canvas, fill, point, prelude::*, px, size,
};

use crate::theme::ActiveTheme as _;

/// Thumb width.
const THUMB_W: f32 = 6.;
/// Gap between the thumb and the right edge.
const THUMB_INSET: f32 = 2.;
/// Smallest thumb height.
const THUMB_MIN_H: f32 = 24.;

/// Vertical thumb `(top, height)` relative to the viewport top, or `None`
/// when nothing overflows. `offset_y` is gpui's scroll offset (0 at the
/// top, `-max_offset` at the bottom).
pub fn thumb_geometry(viewport: f32, max_offset: f32, offset_y: f32) -> Option<(f32, f32)> {
    if viewport <= 0.0 || max_offset <= 0.5 {
        return None;
    }
    let content = viewport + max_offset;
    let height = (viewport * viewport / content).max(THUMB_MIN_H.min(viewport));
    let progress = (-offset_y / max_offset).clamp(0.0, 1.0);
    Some(((viewport - height) * progress, height))
}

/// Adds [`overflow_y_scrollbar`](ScrollableElement::overflow_y_scrollbar)
/// to stateful divs.
pub trait ScrollableElement {
    /// Scroll vertically and draw a thin scrollbar thumb.
    fn overflow_y_scrollbar(self) -> ScrollArea;
}

impl ScrollableElement for Stateful<Div> {
    fn overflow_y_scrollbar(self) -> ScrollArea {
        ScrollArea { div: self, handle: None }
    }
}

/// A vertically scrolling stateful div with a scrollbar.
#[derive(IntoElement)]
pub struct ScrollArea {
    div: Stateful<Div>,
    handle: Option<ScrollHandle>,
}

impl ScrollArea {
    /// Use the caller's handle (to scroll programmatically) instead of one
    /// kept under the element id.
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl Styled for ScrollArea {
    fn style(&mut self) -> &mut StyleRefinement {
        self.div.style()
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.div.extend(elements);
    }
}

impl RenderOnce for ScrollArea {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = match self.handle {
            Some(handle) => handle,
            None => {
                let id = self.div.interactivity().element_id.clone().unwrap_or(ElementId::Name("thm-ui-scroll".into()));
                window.use_keyed_state(id, cx, |_, _| ScrollHandle::new()).read(cx).clone()
            }
        };
        let color = cx.theme().scrollbar_thumb;
        let thumb_handle = handle.clone();
        self.div.overflow_y_scroll().track_scroll(&handle).child(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let viewport: Bounds<Pixels> = thumb_handle.bounds();
                    let max = f32::from(thumb_handle.max_offset().height);
                    let offset = f32::from(thumb_handle.offset().y);
                    if let Some((top, height)) = thumb_geometry(f32::from(viewport.size.height), max, offset) {
                        let origin = point(
                            viewport.right() - px(THUMB_W + THUMB_INSET),
                            viewport.top() + px(top),
                        );
                        window.paint_quad(
                            fill(Bounds::new(origin, size(px(THUMB_W), px(height))), color).corner_radii(px(THUMB_W / 2.)),
                        );
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_0(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::thumb_geometry;

    #[test]
    fn no_thumb_without_overflow() {
        assert_eq!(thumb_geometry(300.0, 0.0, 0.0), None);
        assert_eq!(thumb_geometry(0.0, 100.0, 0.0), None);
    }

    #[test]
    fn thumb_is_proportional_and_tracks_the_offset() {
        // 300 px viewport over 600 px content: half-height thumb.
        assert_eq!(thumb_geometry(300.0, 300.0, 0.0), Some((0.0, 150.0)));
        assert_eq!(thumb_geometry(300.0, 300.0, -150.0), Some((75.0, 150.0)));
        assert_eq!(thumb_geometry(300.0, 300.0, -300.0), Some((150.0, 150.0)));
        // Overscroll stays inside the track.
        assert_eq!(thumb_geometry(300.0, 300.0, -900.0), Some((150.0, 150.0)));
        assert_eq!(thumb_geometry(300.0, 300.0, 40.0), Some((0.0, 150.0)));
    }

    #[test]
    fn long_content_keeps_a_minimum_thumb() {
        let (top, height) = thumb_geometry(200.0, 20_000.0, -20_000.0).unwrap();
        assert_eq!(height, 24.0);
        assert_eq!(top, 176.0);
    }
}
