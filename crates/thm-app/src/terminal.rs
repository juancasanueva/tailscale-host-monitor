//! Embedded terminal (S4, S5): `ssh -t -- <host> [command]` on a local PTY,
//! emulated by libghostty-vt and painted as a cell grid on a gpui canvas.
//!
//! [`TerminalSession`] is a focusable view. Program output arrives from a
//! reader thread and is fed to the emulator on the UI thread (libghostty
//! handles are `!Send`); keys are encoded by libghostty and written back.
//! While focused it takes every key except Cmd chords (see `keys.rs`).
//!
//! The input-method handler follows gpui-cn (Apache-2.0), itself derived
//! from Herdr (Apache-2.0).

// TODO(T2): drop once the terminal pane opens sessions.
#![allow(dead_code, reason = "the terminal pane (T2) opens sessions")]

mod emulator;
mod input;
mod pty;

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;

use crate::keys::TERMINAL_CONTEXT;
use crate::theme;
use emulator::{Cell, CursorShape, Effects, Emulator, Rgb, Screen};

const FONT_FAMILY: &str = "Menlo";
const FONT_SIZE: f32 = 12.;
/// Row height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.3;
/// Grid until the first layout measures the pane.
const INITIAL_GRID: (u16, u16) = (80, 24);

/// What a session reports to its owner (tab labels, close-on-exit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The program set its title (OSC 0 / OSC 2).
    TitleChanged(String),
    /// The program exited; its final screen stays visible.
    Exited,
}

/// One terminal tab's session. Dropping it kills `ssh`.
pub struct TerminalSession {
    host: String,
    command: Option<String>,
    focus: FocusHandle,
    emu: Emulator,
    pty: pty::Pty,
    /// Cached snapshot; `None` after anything changed the screen.
    screen: Option<Rc<Screen>>,
    grid: (u16, u16),
    /// Grid origin and cell size from the last layout.
    layout: Option<(Point<Pixels>, Size<Pixels>)>,
    title: Option<String>,
    exited: bool,
    /// Text an input method is composing (not drawn; the IME shows it).
    marked: Option<String>,
    /// Sub-line wheel delta carried to the next scroll event.
    scroll_rest: f32,
    _output: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalSession {}

impl TerminalSession {
    /// Start `ssh -t -- <host> [command]`: `command` is `None` for an
    /// interactive login or `Some(system::BTOP_COMMAND)`. Refuses hosts
    /// `system::valid_ssh_host` rejects. Focus it with
    /// `window.focus(&session.focus_handle(cx), cx)`.
    pub fn open(host: &str, command: Option<&str>, cx: &mut App) -> Result<Entity<Self>, String> {
        let (cols, rows) = INITIAL_GRID;
        let emu = Emulator::new(cols, rows, rgb_of(theme::TX), rgb_of(theme::BG))?;
        let pty = pty::Pty::spawn(host, command, cols, rows)?;
        let inbox = pty.inbox();
        Ok(cx.new(|cx| {
            let output = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                loop {
                    let (bytes, closed) = inbox.next().await;
                    let alive = this
                        .update(cx, |session, cx| {
                            session.output(&bytes, cx);
                            if closed {
                                session.finish(cx);
                            }
                        })
                        .is_ok();
                    if closed || !alive {
                        break;
                    }
                }
            });
            Self {
                host: host.to_owned(),
                command: command.map(str::to_owned),
                focus: cx.focus_handle(),
                emu,
                pty,
                screen: None,
                grid: (cols, rows),
                layout: None,
                title: None,
                exited: false,
                marked: None,
                scroll_rest: 0.,
                _output: output,
            }
        }))
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// The remote command (`None` for an interactive login).
    pub fn command(&self) -> Option<&str> {
        self.command.as_deref()
    }

    /// The latest title the program set.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn has_exited(&self) -> bool {
        self.exited
    }

    fn output(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if !bytes.is_empty() {
            let effects = self.emu.write(bytes);
            self.apply(effects, cx);
            cx.notify();
        }
    }

    fn apply(&mut self, effects: Effects, cx: &mut Context<Self>) {
        self.screen = None;
        if !self.exited {
            self.pty.write(effects.reply);
        }
        if let Some(title) = effects.title.filter(|t| self.title.as_ref() != Some(t)) {
            self.title = Some(title.clone());
            cx.emit(TerminalEvent::TitleChanged(title));
        }
    }

    /// The program side closed: keep the screen, note the exit, hide the cursor.
    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.exited {
            return;
        }
        self.exited = true;
        let note = match self.pty.exit_code() {
            Some(code) if code != 0 => format!("[process exited: {code}]"),
            _ => "[process exited]".to_owned(),
        };
        self.emu.write(format!("\x1b[0m\r\n\x1b[2m{note}\x1b[0m\x1b[?25l").as_bytes());
        self.screen = None;
        cx.emit(TerminalEvent::Exited);
        cx.notify();
    }

    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.exited || bytes.is_empty() {
            return;
        }
        self.emu.scroll_to_bottom();
        self.screen = None;
        self.pty.write(bytes);
        cx.notify();
    }

    fn snapshot(&mut self) -> Rc<Screen> {
        if let Some(screen) = &self.screen {
            return screen.clone();
        }
        let screen = Rc::new(self.emu.screen().unwrap_or_default());
        self.screen = Some(screen.clone());
        screen
    }

    /// Record the laid-out grid; resize emulator and PTY when it changed.
    fn layout(&mut self, origin: Point<Pixels>, cell: Size<Pixels>, grid: (u16, u16), cx: &mut Context<Self>) -> Rc<Screen> {
        self.layout = Some((origin, cell));
        if grid != self.grid {
            self.grid = grid;
            let (w, h) = (f32::from(cell.width).round() as u16, f32::from(cell.height).round() as u16);
            let effects = self.emu.resize(grid.0, grid.1, w.into(), h.into());
            self.pty.resize(grid.0, grid.1, w, h);
            self.apply(effects, cx);
        }
        self.snapshot()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let Some(key) = input::key_input(&event.keystroke) else {
            return;
        };
        // Consumed here, so the platform does not also insert it as text.
        cx.stop_propagation();
        let bytes = self.emu.encode_key(&key, event.is_held);
        self.send(bytes, cx);
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some((_, cell)) = self.layout else {
            return;
        };
        let line = f32::from(cell.height);
        let lines = f32::from(event.delta.pixel_delta(cell.height).y) / line + self.scroll_rest;
        if !lines.is_finite() {
            self.scroll_rest = 0.;
            return;
        }
        let whole = lines.trunc();
        self.scroll_rest = lines - whole;
        if whole != 0. {
            self.emu.scroll(-(whole as isize));
            self.screen = None;
            cx.notify();
        }
    }
}

impl Focusable for TerminalSession {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalSession {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        div()
            .id("terminal")
            .key_context(TERMINAL_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(theme::BG)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| window.focus(&this.focus, cx)),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(grid(cx.entity(), self.focus.clone(), focused))
    }
}

/// Font and cell metrics for one frame.
struct Metrics {
    font: Font,
    font_size: Pixels,
    cell: Size<Pixels>,
}

impl Metrics {
    fn measure(window: &Window) -> Self {
        let font = font(FONT_FAMILY);
        let font_size = px(FONT_SIZE);
        let text = window.text_system();
        let id = text.resolve_font(&font);
        let width = text.advance(id, font_size, 'm').map_or(px(FONT_SIZE * 0.6), |a| a.width);
        Self { font, font_size, cell: size(width, px((FONT_SIZE * LINE_HEIGHT).round())) }
    }
}

/// Columns and rows that fit `width` × `height` with cells of `cell_w` ×
/// `cell_h` (at least 1 × 1).
pub fn grid_size(width: f32, height: f32, cell_w: f32, cell_h: f32) -> (u16, u16) {
    // `as` saturates and maps NaN to 0.
    let fit = |len: f32, cell: f32| if cell > 0. { ((len / cell).floor() as u16).max(1) } else { 1 };
    (fit(width, cell_w), fit(height, cell_h))
}

fn grid(session: Entity<TerminalSession>, focus: FocusHandle, focused: bool) -> impl IntoElement {
    let input = session.clone();
    canvas(
        move |bounds, window, cx| {
            let metrics = Metrics::measure(window);
            let grid = grid_size(
                bounds.size.width.into(),
                bounds.size.height.into(),
                metrics.cell.width.into(),
                metrics.cell.height.into(),
            );
            let screen = session.update(cx, |s, cx| s.layout(bounds.origin, metrics.cell, grid, cx));
            (metrics, screen)
        },
        move |bounds, (metrics, screen), window, cx| {
            window.handle_input(&focus, ElementInputHandler::new(bounds, input), cx);
            paint(&screen, bounds, &metrics, focused, window, cx);
        },
    )
    .size_full()
}

fn color(c: Rgb) -> Hsla {
    Rgba { r: f32::from(c.r) / 255., g: f32::from(c.g) / 255., b: f32::from(c.b) / 255., a: 1. }.into()
}

fn rgb_of(c: Hsla) -> Rgb {
    let c = c.to_rgb();
    let byte = |v: f32| (v * 255.).round().clamp(0., 255.) as u8;
    Rgb { r: byte(c.r), g: byte(c.g), b: byte(c.b) }
}

fn columns(cell: &Cell) -> u16 {
    if cell.wide { 2 } else { 1 }
}

fn same_look(a: &Cell, b: &Cell) -> bool {
    (a.fg, a.bold, a.italic, a.faint, a.underline, a.strike) == (b.fg, b.bold, b.italic, b.faint, b.underline, b.strike)
}

fn paint(screen: &Screen, bounds: Bounds<Pixels>, m: &Metrics, focused: bool, window: &mut Window, cx: &mut App) {
    window.paint_quad(fill(bounds, color(screen.bg)));
    let cell_bounds = |col: u16, row: usize, cols: u16| {
        Bounds::new(
            point(bounds.origin.x + m.cell.width * f32::from(col), bounds.origin.y + m.cell.height * row as f32),
            size(m.cell.width * f32::from(cols), m.cell.height),
        )
    };
    for (y, line) in screen.rows.iter().enumerate() {
        // Backgrounds, merged across adjacent cells of one colour.
        let mut run: Option<(u16, u16, Rgb)> = None;
        for cell in line.iter().map(Some).chain([None]) {
            let next = cell.and_then(|c| c.bg.map(|bg| (c.col, c.col + columns(c), bg)));
            match (run, next) {
                (Some((start, end, a)), Some((col, stop, b))) if end == col && a == b => run = Some((start, stop, a)),
                (previous, next) => {
                    if let Some((start, end, bg)) = previous {
                        window.paint_quad(fill(cell_bounds(start, y, end - start), color(bg)));
                    }
                    run = next;
                }
            }
        }
        // Text, one shaped run per stretch of narrow cells with one look.
        let mut i = 0;
        while i < line.len() {
            let first = &line[i];
            let mut text = String::new();
            let mut j = i;
            while j < line.len()
                && (j == i
                    || (!first.wide && !line[j].wide && line[j].col == line[j - 1].col + 1 && same_look(first, &line[j])))
            {
                text.push_str(if line[j].text.is_empty() { " " } else { &line[j].text });
                j += 1;
            }
            if !text.trim().is_empty() || first.underline || first.strike {
                paint_text(text, first, color(first.fg), cell_bounds(first.col, y, 1).origin, m, window, cx);
            }
            i = j;
        }
    }
    let Some(cursor) = screen.cursor else {
        return;
    };
    let under = screen.cell(cursor.col, usize::from(cursor.row));
    let at = cell_bounds(cursor.col, usize::from(cursor.row), under.map_or(1, columns));
    let tint = color(cursor.color);
    match if focused { cursor.shape } else { CursorShape::Hollow } {
        CursorShape::Block => {
            window.paint_quad(fill(at, tint));
            if let Some(cell) = under.filter(|c| !c.text.is_empty()) {
                paint_text(cell.text.clone(), cell, color(screen.bg), at.origin, m, window, cx);
            }
        }
        CursorShape::Hollow => window.paint_quad(outline(at, tint, BorderStyle::Solid)),
        CursorShape::Bar => window.paint_quad(fill(Bounds::new(at.origin, size(px(2.), at.size.height)), tint)),
        CursorShape::Underline => window.paint_quad(fill(
            Bounds::new(point(at.origin.x, at.bottom() - px(2.)), size(at.size.width, px(2.))),
            tint,
        )),
    }
}

fn paint_text(text: String, look: &Cell, fg: Hsla, origin: Point<Pixels>, m: &Metrics, window: &mut Window, cx: &mut App) {
    let mut font = m.font.clone();
    if look.bold {
        font.weight = FontWeight::BOLD;
    }
    if look.italic {
        font.style = FontStyle::Italic;
    }
    let fg = if look.faint { fg.opacity(0.6) } else { fg };
    let run = TextRun {
        len: text.len(),
        font,
        color: fg,
        background_color: None,
        underline: look.underline.then_some(UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false }),
        strikethrough: look.strike.then_some(StrikethroughStyle { thickness: px(1.), color: Some(fg) }),
    };
    // Force every glyph onto the cell grid (wide cells hold one glyph).
    let force = (!look.wide).then_some(m.cell.width);
    let line = window.text_system().shape_line(text.into(), m.font_size, &[run], force);
    let _ = line.paint(origin, m.cell.height, TextAlign::Left, None, window, cx);
}

impl EntityInputHandler for TerminalSession {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let utf16: Vec<u16> = self.marked.as_deref().unwrap_or_default().encode_utf16().collect();
        let start = range.start.min(utf16.len());
        let end = range.end.clamp(start, utf16.len());
        if (start..end) != range {
            *adjusted = Some(start..end);
        }
        Some(String::from_utf16_lossy(&utf16[start..end]))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let len = self.marked.as_deref().map_or(0, |t| t.encode_utf16().count());
        Some(UTF16Selection { range: len..len, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_deref().map(|t| 0..t.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            cx.notify();
        }
    }

    /// Committed input-method text goes to the program as typed.
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.send(text.as_bytes().to_vec(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    /// The candidate window follows the cursor cell.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (origin, cell) = self.layout?;
        let (col, row) = self.screen.as_ref().and_then(|s| s.cursor).map_or((0, 0), |c| (c.col, c.row));
        Some(Bounds::new(
            point(origin.x + cell.width * f32::from(col), origin.y + cell.height * f32::from(row)),
            cell,
        ))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the `gpui_kit::*` glob would shadow `#[test]`.
    use super::{Rgb, color, grid_size, rgb_of, theme};

    #[test]
    fn grid_size_floors_to_whole_cells_with_a_minimum_of_one() {
        assert_eq!(grid_size(800., 400., 8., 16.), (100, 25));
        assert_eq!(grid_size(805., 415., 8., 16.), (100, 25));
        assert_eq!(grid_size(3., 3., 8., 16.), (1, 1));
        assert_eq!(grid_size(0., 0., 8., 16.), (1, 1));
        assert_eq!(grid_size(800., 400., 0., 0.), (1, 1));
        assert_eq!(grid_size(f32::NAN, 400., 8., 16.), (1, 25));
        assert_eq!(grid_size(1e9, 1e9, 1., 1.), (u16::MAX, u16::MAX));
    }

    #[test]
    fn theme_colours_round_trip_through_rgb() {
        assert_eq!(rgb_of(theme::BG), Rgb { r: 0x11, g: 0x13, b: 0x18 });
        assert_eq!(rgb_of(theme::TX), Rgb { r: 0xe8, g: 0xeb, b: 0xf1 });
        assert_eq!(rgb_of(color(Rgb { r: 0x7c, g: 0xb4, b: 0xff })), Rgb { r: 0x7c, g: 0xb4, b: 0xff });
    }
}
