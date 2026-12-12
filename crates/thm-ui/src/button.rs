//! Buttons and button groups (artboard `.btn`, `.btn.sm`, `.ib`, `.seg`).
//!
//! Call sites mirror gpui-kit's builder: `Button::new(id).small().icon(..)
//! .label(..).tooltip(..).on_click(..)`. The caller's [`Styled`] calls
//! apply last, so `.h(..)`, `.px(..)`, `.border_color(..)` win over the
//! size and variant defaults.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, Hsla, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, Window, div, prelude::*, px, transparent_black,
};

use crate::icon::{Icon, IconName};
use crate::theme::{ActiveTheme as _, Theme};
use crate::tooltip::tooltip;

/// Hover group shared by a button and its icon.
const GROUP: &str = "thm-ui-button";

/// A shared event callback (`cx.listener(..)` fits).
pub(crate) type Handler<E> = Rc<dyn Fn(&E, &mut Window, &mut App)>;
type ClickHandler = Handler<ClickEvent>;

/// Control size: height, padding, text and icon size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Size {
    XSmall,
    Small,
    /// 28 px (artboard `.btn`).
    #[default]
    Medium,
}

impl Size {
    /// Height: 20, 24 (`.btn.sm`) or 28 px (`.btn`).
    pub fn height(self) -> Pixels {
        match self {
            Size::XSmall => px(20.),
            Size::Small => px(24.),
            Size::Medium => px(28.),
        }
    }

    /// Horizontal padding.
    pub fn padding_x(self) -> Pixels {
        match self {
            Size::XSmall => px(6.),
            Size::Small => px(9.),
            Size::Medium => px(11.),
        }
    }

    /// Label size (gpui-kit's `text_xs` / `text_sm` / `text_base` at the
    /// app's 13 px rem).
    pub fn text_size(self) -> Pixels {
        match self {
            Size::XSmall => px(10.),
            Size::Small => px(11.5),
            Size::Medium => px(13.),
        }
    }

    pub fn icon_size(self) -> Pixels {
        match self {
            Size::XSmall => px(11.),
            Size::Small => px(12.),
            Size::Medium => px(14.),
        }
    }

    /// Gap between icon, label and children.
    pub fn gap(self) -> Pixels {
        match self {
            Size::XSmall => px(3.),
            Size::Small => px(4.),
            Size::Medium => px(6.),
        }
    }
}

/// Caller-chosen colours (gpui-kit `ButtonCustomVariant`). Unset colours
/// fall back: background transparent, foreground theme text, hover the
/// background, hover text the foreground, active the hover.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ButtonCustomVariant {
    color: Option<Hsla>,
    foreground: Option<Hsla>,
    hover: Option<Hsla>,
    hover_foreground: Option<Hsla>,
    active: Option<Hsla>,
}

impl ButtonCustomVariant {
    /// `cx` is unused; it keeps gpui-kit's `ButtonCustomVariant::new(cx)` call shape.
    pub fn new(_cx: &App) -> Self {
        Self::default()
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    pub fn foreground(mut self, color: impl Into<Hsla>) -> Self {
        self.foreground = Some(color.into());
        self
    }

    pub fn hover(mut self, color: impl Into<Hsla>) -> Self {
        self.hover = Some(color.into());
        self
    }

    pub fn hover_foreground(mut self, color: impl Into<Hsla>) -> Self {
        self.hover_foreground = Some(color.into());
        self
    }

    pub fn active(mut self, color: impl Into<Hsla>) -> Self {
        self.active = Some(color.into());
        self
    }
}

/// Button colour scheme.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ButtonVariant {
    /// Raised surface with a control border.
    #[default]
    Default,
    /// Accent fill.
    Primary,
    /// Transparent until hovered.
    Ghost,
    /// Danger fill.
    Danger,
    Custom(ButtonCustomVariant),
}

/// Resolved colours of one button state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonColors {
    pub bg: Hsla,
    pub fg: Hsla,
    pub border: Hsla,
    pub hover_bg: Hsla,
    pub hover_fg: Hsla,
    pub active_bg: Hsla,
}

/// Colours of `variant`; `selected` presses Default and Ghost buttons
/// (segment controls). Custom variants carry their own pressed look.
pub fn button_colors(variant: ButtonVariant, selected: bool, theme: &Theme) -> ButtonColors {
    let t = theme;
    let clear = transparent_black();
    match variant {
        ButtonVariant::Default | ButtonVariant::Ghost if selected => ButtonColors {
            bg: t.hover,
            fg: t.foreground,
            border: if variant == ButtonVariant::Ghost { clear } else { t.control_border },
            hover_bg: t.hover,
            hover_fg: t.foreground,
            active_bg: t.hover,
        },
        ButtonVariant::Default => ButtonColors {
            bg: t.raised,
            fg: t.foreground,
            border: t.control_border,
            hover_bg: t.hover,
            hover_fg: t.foreground,
            active_bg: t.hover,
        },
        ButtonVariant::Ghost => ButtonColors {
            bg: clear,
            fg: t.muted_foreground,
            border: clear,
            hover_bg: t.raised,
            hover_fg: t.foreground,
            active_bg: t.hover,
        },
        ButtonVariant::Primary => ButtonColors {
            bg: t.accent,
            fg: t.accent_foreground,
            border: t.accent,
            hover_bg: t.accent_hover,
            hover_fg: t.accent_foreground,
            active_bg: t.accent_active,
        },
        ButtonVariant::Danger => ButtonColors {
            bg: t.danger,
            fg: t.danger_foreground,
            border: t.danger,
            hover_bg: t.danger_hover,
            hover_fg: t.danger_foreground,
            active_bg: t.danger_active,
        },
        ButtonVariant::Custom(c) => {
            let bg = c.color.unwrap_or(clear);
            let fg = c.foreground.unwrap_or(t.foreground);
            let hover_bg = c.hover.unwrap_or(bg);
            ButtonColors {
                bg,
                fg,
                border: clear,
                hover_bg,
                hover_fg: c.hover_foreground.unwrap_or(fg),
                active_bg: c.active.unwrap_or(hover_bg),
            }
        }
    }
}

/// A clickable control with an optional icon, label and extra children.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<Icon>,
    children: Vec<AnyElement>,
    variant: Option<ButtonVariant>,
    size: Option<Size>,
    selected: bool,
    disabled: bool,
    loading: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    style: StyleRefinement,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            children: Vec::new(),
            variant: None,
            size: None,
            selected: false,
            disabled: false,
            loading: false,
            tooltip: None,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Leading icon (`IconName` or a styled [`Icon`]); a button without a
    /// label or children is a square icon button.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn primary(self) -> Self {
        self.variant(ButtonVariant::Primary)
    }

    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    pub fn danger(self) -> Self {
        self.variant(ButtonVariant::Danger)
    }

    pub fn custom(self, variant: ButtonCustomVariant) -> Self {
        self.variant(ButtonVariant::Custom(variant))
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = Some(variant);
        self
    }

    pub fn with_size(mut self, size: Size) -> Self {
        self.size = Some(size);
        self
    }

    /// 24 px (`.btn.sm`).
    pub fn small(self) -> Self {
        self.with_size(Size::Small)
    }

    /// 20 px (tab close buttons).
    pub fn xsmall(self) -> Self {
        self.with_size(Size::XSmall)
    }

    /// Pressed look (segment controls, toggles).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Alias of [`Button::selected`] (gpui-kit `toggled`).
    pub fn toggled(self, toggled: bool) -> Self {
        self.selected(toggled)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Spinner instead of the icon; clicks are ignored while loading.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Accepted for gpui-kit parity; buttons never take keyboard focus.
    pub fn tab_stop(self, _tab_stop: bool) -> Self {
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    fn chain_click(mut self, after: ClickHandler) -> Self {
        let before = self.on_click.take();
        self.on_click = Some(Rc::new(move |event, window, cx| {
            if let Some(before) = &before {
                before(event, window, cx);
            }
            after(event, window, cx);
        }));
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let size = self.size.unwrap_or_default();
        let c = button_colors(self.variant.unwrap_or_default(), self.selected, theme);
        let interactive = !self.disabled && !self.loading;
        let icon_only = self.label.is_none() && self.children.is_empty();
        let icon = if self.loading { Some(Icon::new(IconName::LoaderCircle).spinning(true)) } else { self.icon };
        let icon = icon.map(|icon| {
            let mut styled = Icon::new(icon.name()).spinning(icon.is_spinning()).size(size.icon_size()).text_color(c.fg);
            styled.style().refine(&icon.style_refinement());
            if interactive { styled.group_hover_color(GROUP, c.hover_fg) } else { styled }
        });

        let mut el = div()
            .id(self.id)
            .group(GROUP)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(size.gap())
            .h(size.height())
            .px(size.padding_x())
            .rounded(theme.radius)
            .border_1()
            .border_color(c.border)
            .bg(c.bg)
            .text_color(c.fg)
            .text_size(size.text_size())
            .font_weight(gpui::FontWeight::MEDIUM)
            .whitespace_nowrap()
            .when(icon_only, |el| el.w(size.height()).px_0());
        el.style().refine(&self.style);
        el.children(icon)
            .children(self.label)
            .children(self.children)
            // Claim the press so window drag regions leave it alone.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when_some(self.tooltip, |el, text| el.tooltip(tooltip(text)))
            .map(|el| {
                if interactive {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(c.hover_bg).text_color(c.hover_fg))
                        .active(move |s| s.bg(c.active_bg))
                        .when_some(self.on_click, |el, handler| el.on_click(move |e, w, cx| handler(e, w, cx)))
                } else {
                    el.opacity(if self.disabled { 0.5 } else { 1.0 })
                }
            })
    }
}

/// Buttons in a row sharing a variant and size (gpui-kit `ButtonGroup`).
/// [`ButtonGroup::on_click`] receives `vec![index]` of the clicked button.
#[derive(IntoElement)]
pub struct ButtonGroup {
    id: ElementId,
    buttons: Vec<Button>,
    variant: Option<ButtonVariant>,
    size: Option<Size>,
    on_click: Option<Handler<Vec<usize>>>,
    style: StyleRefinement,
}

impl ButtonGroup {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), buttons: Vec::new(), variant: None, size: None, on_click: None, style: StyleRefinement::default() }
    }

    pub fn child(mut self, button: Button) -> Self {
        self.buttons.push(button);
        self
    }

    pub fn children(mut self, buttons: impl IntoIterator<Item = Button>) -> Self {
        self.buttons.extend(buttons);
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = Some(ButtonVariant::Ghost);
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = Some(variant);
        self
    }

    pub fn small(mut self) -> Self {
        self.size = Some(Size::Small);
        self
    }

    pub fn xsmall(mut self) -> Self {
        self.size = Some(Size::XSmall);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&Vec<usize>, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for ButtonGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ButtonGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut el = div().id(self.id).flex().flex_row().items_center();
        el.style().refine(&self.style);
        let on_click = self.on_click;
        el.children(self.buttons.into_iter().enumerate().map(|(ix, mut button)| {
            if button.variant.is_none() {
                button.variant = self.variant;
            }
            if button.size.is_none() {
                button.size = self.size;
            }
            match &on_click {
                Some(handler) => {
                    let handler = handler.clone();
                    button.chain_click(Rc::new(move |_, window, cx| handler(&vec![ix], window, cx)))
                }
                None => button,
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{ButtonCustomVariant, ButtonVariant, Size, button_colors};
    use crate::theme::Theme;
    use gpui::{px, transparent_black};

    #[test]
    fn sizes_match_the_artboard_controls() {
        assert_eq!(Size::default(), Size::Medium);
        assert_eq!((Size::Medium.height(), Size::Medium.padding_x()), (px(28.), px(11.)));
        assert_eq!((Size::Small.height(), Size::Small.padding_x()), (px(24.), px(9.)));
        assert_eq!(Size::XSmall.height(), px(20.));
    }

    #[test]
    fn default_and_ghost_buttons_press_when_selected() {
        let t = Theme::default();
        let plain = button_colors(ButtonVariant::Default, false, &t);
        assert_eq!((plain.bg, plain.fg, plain.border), (t.raised, t.foreground, t.control_border));
        let pressed = button_colors(ButtonVariant::Default, true, &t);
        assert_eq!(pressed.bg, t.hover);
        let ghost = button_colors(ButtonVariant::Ghost, false, &t);
        assert_eq!((ghost.bg, ghost.border, ghost.hover_bg), (transparent_black(), transparent_black(), t.raised));
        assert_eq!(button_colors(ButtonVariant::Ghost, true, &t).bg, t.hover);
    }

    #[test]
    fn primary_and_danger_use_their_fills() {
        let t = Theme::default();
        let p = button_colors(ButtonVariant::Primary, false, &t);
        assert_eq!((p.bg, p.hover_bg, p.active_bg), (t.accent, t.accent_hover, t.accent_active));
        let d = button_colors(ButtonVariant::Danger, true, &t);
        assert_eq!((d.bg, d.fg), (t.danger, t.danger_foreground), "selected does not change danger");
    }

    #[test]
    fn custom_variants_fall_back_to_their_own_colours() {
        let t = Theme::default();
        let (red, blue) = (crate::theme::hex(0xff0000), crate::theme::hex(0x0000ff));
        let only_bg = ButtonCustomVariant::default().color(red);
        let c = button_colors(ButtonVariant::Custom(only_bg), true, &t);
        assert_eq!((c.bg, c.fg, c.hover_bg, c.hover_fg, c.active_bg), (red, t.foreground, red, t.foreground, red));
        let full = ButtonCustomVariant::default().color(red).foreground(blue).hover(blue).hover_foreground(red).active(red);
        let c = button_colors(ButtonVariant::Custom(full), false, &t);
        assert_eq!((c.bg, c.fg, c.hover_bg, c.hover_fg, c.active_bg), (red, blue, blue, red, red));
    }
}
