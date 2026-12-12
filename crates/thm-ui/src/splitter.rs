//! Vertical split: a flexible top panel over a fixed-height bottom panel,
//! resized by dragging the divider (replaces gpui-kit's `v_resizable` with
//! a `.fixed()` bottom `resizable_panel`).
//!
//! ```ignore
//! let split = cx.new(|_| SplitState::new(px(280.)).min_sizes(px(120.), px(120.)));
//! v_split("main-split", &split, content, pane)
//! ```
//!
//! Only a divider drag (past gpui's drag threshold) writes the height;
//! rendering, clicking the divider, or resizing the window never does. A
//! container too small for both panels shrinks the bottom panel in layout
//! only, down to its minimum.

use gpui::{
    AnyElement, App, Context, ElementId, Empty, Entity, EntityId, IntoElement, Pixels, Render, RenderOnce,
    StyleRefinement, Styled, Window, div, prelude::*, px,
};

use crate::theme::ActiveTheme as _;

/// Height of the divider's grab area.
pub const DIVIDER_H: f32 = 5.;

/// Bottom panel height for a drag: the pointer stays at the same spot of
/// the divider (`grab` px below its top edge) and the bottom panel starts
/// below the divider.
pub fn bottom_for_pointer(container_bottom: f32, pointer_y: f32, grab: f32, divider: f32) -> f32 {
    container_bottom - (pointer_y - grab + divider)
}

/// Clamp a bottom panel height so both panels keep their minimum within a
/// container of height `total`; the bottom minimum wins when both cannot fit.
pub fn clamp_bottom(requested: f32, total: f32, divider: f32, min_top: f32, min_bottom: f32) -> f32 {
    let max_bottom = (total - divider - min_top).max(min_bottom);
    requested.clamp(min_bottom, max_bottom)
}

/// The divider position; owned by the app so it survives the bottom panel
/// being hidden.
pub struct SplitState {
    bottom: Pixels,
    min_top: Pixels,
    min_bottom: Pixels,
    grab: Pixels,
}

impl SplitState {
    /// Start with a bottom panel `bottom` px tall (minimums 0).
    pub fn new(bottom: Pixels) -> Self {
        Self { bottom, min_top: px(0.), min_bottom: px(0.), grab: px(0.) }
    }

    /// Smallest heights of the top and bottom panels.
    pub fn min_sizes(mut self, top: Pixels, bottom: Pixels) -> Self {
        self.min_top = top;
        self.min_bottom = bottom;
        self.bottom = self.bottom.max(bottom);
        self
    }

    pub fn bottom_height(&self) -> Pixels {
        self.bottom
    }

    pub fn set_bottom_height(&mut self, height: Pixels, cx: &mut Context<Self>) {
        self.bottom = height.max(self.min_bottom);
        cx.notify();
    }

    /// Apply a drag move inside a container spanning `top..bottom`.
    fn drag_to(&mut self, container_top: Pixels, container_bottom: Pixels, pointer_y: Pixels) {
        let total = f32::from(container_bottom - container_top);
        let requested =
            bottom_for_pointer(f32::from(container_bottom), f32::from(pointer_y), f32::from(self.grab), DIVIDER_H);
        self.bottom =
            px(clamp_bottom(requested, total, DIVIDER_H, f32::from(self.min_top), f32::from(self.min_bottom)));
    }
}

/// Drag payload: which split is being dragged.
#[derive(Debug, Clone, Copy)]
struct DividerDrag(EntityId);

/// Invisible drag preview.
struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The split element; build it with [`v_split`].
#[derive(IntoElement)]
pub struct VSplit {
    id: ElementId,
    state: Entity<SplitState>,
    top: AnyElement,
    bottom: AnyElement,
    style: StyleRefinement,
}

/// `top` fills the space above a `state`-sized `bottom` panel.
pub fn v_split(
    id: impl Into<ElementId>,
    state: &Entity<SplitState>,
    top: impl IntoElement,
    bottom: impl IntoElement,
) -> VSplit {
    VSplit {
        id: id.into(),
        state: state.clone(),
        top: top.into_any_element(),
        bottom: bottom.into_any_element(),
        style: StyleRefinement::default(),
    }
}

impl Styled for VSplit {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for VSplit {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let line = theme.border;
        let hot = theme.accent;
        let s = self.state.read(cx);
        let (bottom, min_top, min_bottom) = (s.bottom, s.min_top, s.min_bottom);
        let id = self.state.entity_id();
        let on_move = self.state.clone();
        let on_grab = self.state.clone();

        let mut el = div().id(self.id).size_full().flex().flex_col();
        el.style().refine(&self.style);
        el.on_drag_move::<DividerDrag>(move |event, _, cx| {
            if event.drag(cx).0 != id {
                return;
            }
            let (top, bottom) = (event.bounds.top(), event.bounds.bottom());
            let y = event.event.position.y;
            on_move.update(cx, |state, cx| {
                state.drag_to(top, bottom, y);
                cx.notify();
            });
        })
        .child(div().flex_1().min_h(min_top).overflow_hidden().child(self.top))
        .child(
            div()
                .id("thm-ui-split-divider")
                .flex_none()
                .h(px(DIVIDER_H))
                .w_full()
                .flex()
                .flex_col()
                .justify_center()
                .cursor_row_resize()
                .group("thm-ui-split-divider")
                .child(div().h(px(1.)).w_full().bg(line).group_hover("thm-ui-split-divider", move |s| s.bg(hot)))
                .on_drag(DividerDrag(id), move |_, offset, _, cx| {
                    on_grab.update(cx, |state, _| state.grab = offset.y);
                    cx.new(|_| NoPreview)
                }),
        )
        .child(div().flex_shrink().h(bottom).min_h(min_bottom).overflow_hidden().child(self.bottom))
    }
}

#[cfg(test)]
mod tests {
    use super::{DIVIDER_H, bottom_for_pointer, clamp_bottom};

    #[test]
    fn pointer_keeps_its_spot_on_the_divider() {
        // Container bottom at 800; grabbed 2 px into a 5 px divider at y=500.
        assert_eq!(bottom_for_pointer(800.0, 500.0, 2.0, DIVIDER_H), 297.0);
        // Moving the pointer up 100 px grows the bottom panel by 100 px.
        assert_eq!(bottom_for_pointer(800.0, 400.0, 2.0, DIVIDER_H), 397.0);
    }

    #[test]
    fn heights_respect_both_minimums() {
        // total 600, divider 5, min top 120 → bottom at most 475.
        assert_eq!(clamp_bottom(300.0, 600.0, 5.0, 120.0, 120.0), 300.0);
        assert_eq!(clamp_bottom(900.0, 600.0, 5.0, 120.0, 120.0), 475.0);
        assert_eq!(clamp_bottom(10.0, 600.0, 5.0, 120.0, 120.0), 120.0);
    }

    #[test]
    fn bottom_minimum_wins_in_a_tiny_container() {
        assert_eq!(clamp_bottom(300.0, 200.0, 5.0, 120.0, 120.0), 120.0);
    }
}
