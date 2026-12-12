//! Single-line text input: [`InputState`] (the entity: text, selection,
//! IME, clipboard, events) and [`Input`] (the element: frame, prefix,
//! suffix, clear button). Mirrors gpui-kit's `InputState` / `Input` pair.
//!
//! Adapted from gpui 0.2.2 `examples/input.rs` (Copyright Zed Industries,
//! Apache-2.0, see `THIRD_PARTY_NOTICES.md`); modified for thm-ui (tested
//! `TextEdit`, word movement, clear button, prefix/suffix, horizontal
//! scroll, events, theme). The element's key context is [`KEY_CONTEXT`]
//! (`Input`); [`init`] binds the editing keys in it.

pub mod edit;

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId, IntoElement,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render,
    RenderOnce, ShapedLine, SharedString, Style, StyleRefinement, Styled, Subscription, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative, size,
};

use crate::button::Size;
use crate::icon::{Icon, IconName};
use crate::theme::ActiveTheme as _;
use edit::TextEdit;

/// Key context of the input element (thm-app's shortcuts use `!Input`).
pub const KEY_CONTEXT: &str = "Input";

actions!(
    input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteToStart,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        End,
        SelectToStart,
        SelectToEnd,
        Enter,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
    ]
);

/// The editing key bindings, all in the [`KEY_CONTEXT`] context.
pub fn key_bindings() -> Vec<KeyBinding> {
    let cx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("backspace", Backspace, cx),
        KeyBinding::new("delete", Delete, cx),
        KeyBinding::new("alt-backspace", DeleteWordLeft, cx),
        KeyBinding::new("cmd-backspace", DeleteToStart, cx),
        KeyBinding::new("left", Left, cx),
        KeyBinding::new("right", Right, cx),
        KeyBinding::new("alt-left", WordLeft, cx),
        KeyBinding::new("alt-right", WordRight, cx),
        KeyBinding::new("shift-left", SelectLeft, cx),
        KeyBinding::new("shift-right", SelectRight, cx),
        KeyBinding::new("alt-shift-left", SelectWordLeft, cx),
        KeyBinding::new("alt-shift-right", SelectWordRight, cx),
        KeyBinding::new("cmd-a", SelectAll, cx),
        KeyBinding::new("home", Home, cx),
        KeyBinding::new("end", End, cx),
        KeyBinding::new("cmd-left", Home, cx),
        KeyBinding::new("cmd-right", End, cx),
        KeyBinding::new("up", Home, cx),
        KeyBinding::new("down", End, cx),
        KeyBinding::new("shift-home", SelectToStart, cx),
        KeyBinding::new("shift-end", SelectToEnd, cx),
        KeyBinding::new("cmd-shift-left", SelectToStart, cx),
        KeyBinding::new("cmd-shift-right", SelectToEnd, cx),
        KeyBinding::new("enter", Enter, cx),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, cx),
        KeyBinding::new("cmd-v", Paste, cx),
        KeyBinding::new("cmd-x", Cut, cx),
        KeyBinding::new("cmd-c", Copy, cx),
    ]
}

/// Register the input key bindings (called by [`crate::init`]).
pub fn init(cx: &mut App) {
    cx.bind_keys(key_bindings());
}

/// Events an [`InputState`] emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// The text changed (typing, paste, cut, IME commit, clear, `set_value`).
    Change,
    /// Enter was pressed.
    PressEnter,
    Focus,
    Blur,
}

/// Text input state; render it with [`Input::new`].
pub struct InputState {
    focus_handle: FocusHandle,
    edit: TextEdit,
    placeholder: SharedString,
    last_layout: Option<ShapedLine>,
    /// Text origin and size from the last paint (origin includes scrolling).
    last_bounds: Option<Bounds<Pixels>>,
    scroll_x: Pixels,
    is_selecting: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<InputEvent> for InputState {}

impl InputState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, |_, _, cx| cx.emit(InputEvent::Focus)),
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.is_selecting = false;
                cx.emit(InputEvent::Blur);
                cx.notify();
            }),
        ];
        Self {
            focus_handle,
            edit: TextEdit::default(),
            placeholder: SharedString::default(),
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
            _subscriptions: subscriptions,
        }
    }

    /// Text shown while empty.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Initial text (no event).
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.edit.set_text(&value.into());
        self
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Current text.
    pub fn value(&self) -> SharedString {
        SharedString::from(self.edit.text().to_owned())
    }

    /// Replace the text (caret at the end); emits [`InputEvent::Change`]
    /// when it differs.
    pub fn set_value(&mut self, value: impl Into<SharedString>, _window: &mut Window, cx: &mut Context<Self>) {
        let value = value.into();
        let changed = self.edit.text() != value.as_ref();
        self.edit.set_text(&value);
        self.edited(changed, cx);
    }

    /// Move keyboard focus here.
    pub fn focus(&self, window: &mut Window, _cx: &mut App) {
        window.focus(&self.focus_handle);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Selected byte range of [`InputState::value`].
    pub fn selected_range(&self) -> Range<usize> {
        self.edit.selected_range()
    }

    fn edited(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            cx.emit(InputEvent::Change);
        }
        cx.notify();
    }

    fn moved(&mut self, f: impl FnOnce(&mut TextEdit), cx: &mut Context<Self>) {
        f(&mut self.edit);
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.edit.previous_boundary(self.edit.cursor());
        let changed = self.edit.delete_towards(to);
        self.edited(changed, cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.edit.next_boundary(self.edit.cursor());
        let changed = self.edit.delete_towards(to);
        self.edited(changed, cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.edit.previous_word(self.edit.cursor());
        let changed = self.edit.delete_towards(to);
        self.edited(changed, cx);
    }

    fn delete_to_start(&mut self, _: &DeleteToStart, _: &mut Window, cx: &mut Context<Self>) {
        let changed = self.edit.delete_towards(0);
        self.edited(changed, cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(TextEdit::left, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(TextEdit::right, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.move_to(e.previous_word(e.cursor())), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.move_to(e.next_word(e.cursor())), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.select_to(e.previous_boundary(e.cursor())), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.select_to(e.next_boundary(e.cursor())), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.select_to(e.previous_word(e.cursor())), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.select_to(e.next_word(e.cursor())), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(TextEdit::select_all, cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.move_to(0), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.move_to(e.text().len()), cx);
    }

    fn select_to_start(&mut self, _: &SelectToStart, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.select_to(0), cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(|e| e.select_to(e.text().len()), cx);
    }

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::PressEnter);
    }

    fn show_character_palette(&mut self, _: &ShowCharacterPalette, window: &mut Window, _: &mut Context<Self>) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let changed = self.edit.replace(None, &text);
            self.edited(changed, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.edit.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.edit.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
            let changed = self.edit.replace(None, "");
            self.edited(changed, cx);
        }
    }

    fn clear(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.set_value("", window, cx);
        self.focus(window, cx);
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle);
        let ix = self.index_for_mouse_position(event.position);
        match event.click_count {
            2 => self.edit.select_range(self.edit.word_range_at(ix)),
            n if n >= 3 => self.edit.select_all(),
            _ => {
                self.is_selecting = true;
                if event.modifiers.shift { self.edit.select_to(ix) } else { self.edit.move_to(ix) }
            }
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            let ix = self.index_for_mouse_position(event.position);
            self.moved(|e| e.select_to(ix), cx);
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref()) else {
            return 0;
        };
        if self.edit.text().is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left()).min(self.edit.text().len())
    }
}

impl Focusable for InputState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for InputState {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Input::new(&cx.entity())
    }
}

impl EntityInputHandler for InputState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.edit.range_from_utf16(&range_utf16);
        let range = range.start.min(self.edit.text().len())..range.end.min(self.edit.text().len());
        actual_range.replace(self.edit.range_to_utf16(&range));
        self.edit.text().get(range).map(str::to_owned)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.edit.range_to_utf16(&self.edit.selected_range()),
            reversed: self.edit.is_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.edit.marked_range().map(|range| self.edit.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.edit.unmark();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|r| self.edit.range_from_utf16(&r));
        let changed = self.edit.replace(range, new_text);
        self.edited(changed, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|r| self.edit.range_from_utf16(&r));
        // The new selection is relative to the inserted text.
        let selected = new_selected_range_utf16.map(|r| {
            let inserted = TextEdit::new(new_text);
            inserted.range_from_utf16(&r)
        });
        self.edit.replace_and_mark(range, new_text, selected);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = self.edit.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let line = self.last_layout.as_ref()?;
        let ix = line.index_for_x(point.x - bounds.left())?;
        Some(self.edit.offset_to_utf16(ix))
    }
}

/// Horizontal scroll so the caret at `cursor_x` stays inside `width`.
pub fn scroll_for_cursor(scroll: f32, cursor_x: f32, line_width: f32, width: f32) -> f32 {
    const CARET: f32 = 2.0;
    if line_width + CARET <= width {
        return 0.0;
    }
    let scroll = if cursor_x < scroll {
        cursor_x
    } else if cursor_x + CARET > scroll + width {
        cursor_x + CARET - width
    } else {
        scroll
    };
    scroll.clamp(0.0, (line_width + CARET - width).max(0.0))
}

/// Paints the text, selection and caret, and registers the IME handler.
struct TextElement {
    input: Entity<InputState>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = cx.theme().clone();
        let input = self.input.read(cx);
        let content = SharedString::from(input.edit.text().to_owned());
        let selected = input.edit.selected_range();
        let cursor = input.edit.cursor();
        let style = window.text_style();

        let (display, color) = if content.is_empty() {
            (input.placeholder.clone(), theme.subtle_foreground)
        } else {
            (content, style.color)
        };
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.edit.marked_range().filter(|_| !input.edit.text().is_empty()) {
            Some(marked) => vec![
                TextRun { len: marked.start, ..run.clone() },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle { color: Some(run.color), thickness: px(1.0), wavy: false }),
                    ..run.clone()
                },
                TextRun { len: display.len() - marked.end, ..run },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(display, font_size, &runs, None);

        let (cursor_x, line_width) = if input.edit.text().is_empty() {
            (px(0.), px(0.))
        } else {
            (line.x_for_index(cursor), line.width)
        };
        let scroll = px(scroll_for_cursor(
            f32::from(input.scroll_x),
            f32::from(cursor_x),
            f32::from(line_width),
            f32::from(bounds.size.width),
        ));
        let origin = point(bounds.left() - scroll, bounds.top());
        let (selection, cursor) = if selected.is_empty() {
            (None, Some(fill(Bounds::new(point(origin.x + cursor_x, bounds.top()), size(px(1.5), bounds.size.height)), theme.caret)))
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(origin.x + line.x_for_index(selected.start), bounds.top()),
                        point(origin.x + line.x_for_index(selected.end), bounds.bottom()),
                    ),
                    theme.selection,
                )),
                None,
            )
        };
        self.input.update(cx, |input, _| input.scroll_x = scroll);
        PrepaintState { line: Some(line), origin, cursor, selection }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        let text_bounds = Bounds::new(prepaint.origin, bounds.size);
        window.handle_input(&focus_handle, ElementInputHandler::new(text_bounds, self.input.clone()), cx);
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection);
        }
        let Some(line) = prepaint.line.take() else { return };
        line.paint(prepaint.origin, window.line_height(), window, cx).ok();
        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(text_bounds);
        });
    }
}

/// The input frame around an [`InputState`] (gpui-kit `Input`).
#[derive(IntoElement)]
pub struct Input {
    state: Entity<InputState>,
    prefix: Option<AnyElement>,
    suffix: Option<AnyElement>,
    cleanable: bool,
    disabled: bool,
    size: Size,
    large: bool,
    style: StyleRefinement,
}

impl Input {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            prefix: None,
            suffix: None,
            cleanable: false,
            disabled: false,
            size: Size::Medium,
            large: false,
            style: StyleRefinement::default(),
        }
    }

    /// Leading element (e.g. a search icon).
    pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.prefix = Some(prefix.into_any_element());
        self
    }

    /// Trailing element (e.g. a kbd hint).
    pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
        self.suffix = Some(suffix.into_any_element());
        self
    }

    /// Show a clear button while there is text.
    pub fn cleanable(mut self, cleanable: bool) -> Self {
        self.cleanable = cleanable;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// 28 px tall, small text.
    pub fn small(mut self) -> Self {
        self.size = Size::Small;
        self
    }

    /// 36 px tall.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// Accepted for gpui-kit parity (no accessibility tree in gpui 0.2.2).
    pub fn aria_label(self, _label: impl Into<SharedString>) -> Self {
        self
    }
}

impl Styled for Input {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Input {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = self.state.read(cx);
        let focus = state.focus_handle.clone();
        let focused = focus.is_focused(window);
        let empty = state.edit.text().is_empty();
        let (height, text_size) = match (self.large, self.size) {
            (true, _) => (px(36.), theme.text_size),
            (false, Size::Medium) => (px(32.), theme.text_size),
            (false, _) => (px(28.), theme.text_size_small),
        };
        let s = &self.state;

        let mut el = div()
            .id(("thm-ui-input", s.entity_id()))
            .key_context(KEY_CONTEXT)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .h(height)
            .px(px(10.))
            .rounded(theme.radius)
            .border_1()
            .border_color(if focused { theme.accent } else { theme.control_border })
            .bg(theme.surface)
            .text_size(text_size)
            .text_color(theme.foreground)
            .line_height(text_size * 1.4);
        el.style().refine(&self.style);
        if self.disabled {
            return el.opacity(0.5).children(self.prefix).child(
                div().flex_1().min_w_0().overflow_hidden().text_color(theme.subtle_foreground).child(state.value()),
            );
        }
        el.track_focus(&focus)
            .cursor(CursorStyle::IBeam)
            .on_action(window.listener_for(s, InputState::backspace))
            .on_action(window.listener_for(s, InputState::delete))
            .on_action(window.listener_for(s, InputState::delete_word_left))
            .on_action(window.listener_for(s, InputState::delete_to_start))
            .on_action(window.listener_for(s, InputState::left))
            .on_action(window.listener_for(s, InputState::right))
            .on_action(window.listener_for(s, InputState::word_left))
            .on_action(window.listener_for(s, InputState::word_right))
            .on_action(window.listener_for(s, InputState::select_left))
            .on_action(window.listener_for(s, InputState::select_right))
            .on_action(window.listener_for(s, InputState::select_word_left))
            .on_action(window.listener_for(s, InputState::select_word_right))
            .on_action(window.listener_for(s, InputState::select_all))
            .on_action(window.listener_for(s, InputState::home))
            .on_action(window.listener_for(s, InputState::end))
            .on_action(window.listener_for(s, InputState::select_to_start))
            .on_action(window.listener_for(s, InputState::select_to_end))
            .on_action(window.listener_for(s, InputState::enter))
            .on_action(window.listener_for(s, InputState::show_character_palette))
            .on_action(window.listener_for(s, InputState::paste))
            .on_action(window.listener_for(s, InputState::cut))
            .on_action(window.listener_for(s, InputState::copy))
            .on_mouse_down(MouseButton::Left, window.listener_for(s, InputState::on_mouse_down))
            .on_mouse_up(MouseButton::Left, window.listener_for(s, InputState::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, window.listener_for(s, InputState::on_mouse_up))
            .on_mouse_move(window.listener_for(s, InputState::on_mouse_move))
            .children(self.prefix)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(TextElement { input: self.state.clone() }),
            )
            .when(self.cleanable && !empty, |el| {
                el.child(
                    div()
                        .id("thm-ui-input-clear")
                        .flex_none()
                        .p(px(2.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|st| st.bg(theme.hover))
                        // Keep the press from moving the caret or selection.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(window.listener_for(s, InputState::clear))
                        .child(Icon::new(IconName::Close).size(px(14.)).text_color(theme.subtle_foreground)),
                )
            })
            .children(self.suffix)
    }
}

#[cfg(test)]
mod tests {
    use super::{KEY_CONTEXT, key_bindings, scroll_for_cursor};

    #[test]
    fn short_text_never_scrolls() {
        assert_eq!(scroll_for_cursor(40.0, 50.0, 80.0, 200.0), 0.0);
    }

    #[test]
    fn the_caret_stays_visible() {
        // 500 px of text in a 200 px field, caret at the end.
        assert_eq!(scroll_for_cursor(0.0, 500.0, 500.0, 200.0), 302.0);
        // Caret moves left of the visible window: scroll back to it.
        assert_eq!(scroll_for_cursor(302.0, 100.0, 500.0, 200.0), 100.0);
        // Caret inside the window: keep the scroll.
        assert_eq!(scroll_for_cursor(100.0, 150.0, 500.0, 200.0), 100.0);
    }

    #[test]
    fn every_binding_lives_in_the_input_context() {
        let bindings = key_bindings();
        assert!(bindings.len() >= 20);
        for binding in &bindings {
            let predicate = binding.predicate().map(|p| p.to_string()).unwrap_or_default();
            assert_eq!(predicate, KEY_CONTEXT, "{:?}", binding.keystrokes());
        }
    }
}
