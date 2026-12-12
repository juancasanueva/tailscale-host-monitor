//! libghostty-vt wrapper: feeds program output, snapshots the visible
//! screen for painting and encodes keys. Every libghostty handle is
//! `!Send`, so an [`Emulator`] stays on the gpui foreground thread.
//!
//! The render-state row/cell walk follows gpui-cn (Apache-2.0), itself
//! derived from Herdr (Apache-2.0).

use ghostty_vt::key::{self, Encoder};
use ghostty_vt::render::{CellIteration, CellIterator, CursorVisualStyle, RowIterator};
use ghostty_vt::screen::CellWide;
use ghostty_vt::style::Underline;
use ghostty_vt::terminal::{ClipboardWritePolicy, ScrollViewport};
use ghostty_vt::{Event, RenderState, Terminal, TerminalOptions};

pub use ghostty_vt::style::RgbColor as Rgb;

use super::input::KeyInput;

type Result<T> = std::result::Result<T, String>;

fn fault(error: ghostty_vt::Error) -> String {
    format!("libghostty-vt: {error:?}")
}

/// One cell to paint; the spacer halves of wide characters are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub col: u16,
    /// Grapheme cluster; empty for a blank cell.
    pub text: String,
    pub fg: Rgb,
    /// Background, when it differs from the screen's.
    pub bg: Option<Rgb>,
    /// Takes two columns.
    pub wide: bool,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub underline: bool,
    pub strike: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Hollow,
    Bar,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub shape: CursorShape,
    pub color: Rgb,
}

/// The visible screen (viewport) at one point in time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screen {
    pub fg: Rgb,
    pub bg: Rgb,
    pub rows: Vec<Vec<Cell>>,
    /// Present while visible and inside the viewport.
    pub cursor: Option<Cursor>,
}

impl Screen {
    /// Text of row `y`, trailing blanks trimmed.
    #[cfg(test)]
    pub fn row_text(&self, y: usize) -> String {
        let mut text = String::new();
        for cell in self.rows.get(y).into_iter().flatten() {
            text.push_str(if cell.text.is_empty() { " " } else { &cell.text });
        }
        text.trim_end().to_owned()
    }

    /// The cell starting at column `col` of row `y`.
    pub fn cell(&self, col: u16, y: usize) -> Option<&Cell> {
        self.rows.get(y)?.iter().find(|c| c.col == col)
    }
}

/// Side effects of program output that the session acts on.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// Replies for the program (device attributes, mode reports, ...).
    pub reply: Vec<u8>,
    /// The latest title set with OSC 0 / OSC 2.
    pub title: Option<String>,
}

pub struct Emulator {
    terminal: Terminal,
    render: RenderState,
    rows: RowIterator,
    cells: CellIterator,
    encoder: Encoder,
}

impl Emulator {
    /// A `cols` × `rows` terminal with default colours `fg` on `bg`.
    pub fn new(cols: u16, rows: u16, fg: Rgb, bg: Rgb) -> Result<Self> {
        let options = TerminalOptions { cols: cols.max(1), rows: rows.max(1), ..TerminalOptions::default() };
        let mut terminal = Terminal::new(options).map_err(fault)?;
        terminal.set_default_fg_color(Some(fg)).map_err(fault)?;
        terminal.set_default_bg_color(Some(bg)).map_err(fault)?;
        terminal.set_default_cursor_color(Some(fg)).map_err(fault)?;
        // A remote program must not write the local clipboard.
        terminal.set_clipboard_write_policy(ClipboardWritePolicy::Deny);
        Ok(Self {
            terminal,
            render: RenderState::new().map_err(fault)?,
            rows: RowIterator::new().map_err(fault)?,
            cells: CellIterator::new().map_err(fault)?,
            encoder: Encoder::new().map_err(fault)?,
        })
    }

    /// Feed program output.
    pub fn write(&mut self, bytes: &[u8]) -> Effects {
        self.terminal.vt_write(bytes);
        self.drain()
    }

    fn drain(&mut self) -> Effects {
        let mut effects = Effects::default();
        for event in self.terminal.events() {
            match event {
                Event::PtyWrite(bytes) => effects.reply.extend_from_slice(&bytes),
                Event::TitleChanged(title) => effects.title = Some(title),
                _ => {}
            }
        }
        effects
    }

    /// `(cols, rows)`.
    #[cfg(test)]
    pub fn size(&self) -> (u16, u16) {
        (self.terminal.cols().unwrap_or(1), self.terminal.rows().unwrap_or(1))
    }

    /// Resize the grid; the primary screen reflows.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) -> Result<Effects> {
        self.terminal.resize(cols.max(1), rows.max(1), cell_w.max(1), cell_h.max(1)).map_err(fault)?;
        Ok(self.drain())
    }

    /// Scroll the viewport by `lines` (negative = towards older output).
    pub fn scroll(&mut self, lines: isize) {
        self.terminal.scroll_viewport(ScrollViewport::Delta(lines));
    }

    /// Follow the newest output again.
    pub fn scroll_to_bottom(&mut self) {
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
    }

    /// Bytes the program receives for a key press, under the terminal's
    /// current modes (cursor-key application mode, Kitty flags, ...).
    pub fn encode_key(&mut self, input: &KeyInput, repeat: bool) -> Vec<u8> {
        // libghostty's legacy encoder sends Ctrl-I, Ctrl-M and Ctrl-[ as CSI-u
        // sequences (to tell them from Tab, Enter and Escape), which shells
        // that never asked for the kitty protocol do not understand.
        let legacy = self.terminal.kitty_keyboard_flags().is_ok_and(|flags| flags.is_empty());
        if let Some(byte) = legacy_ctrl_byte(input).filter(|_| legacy) {
            return vec![byte];
        }
        let Ok(mut event) = key::Event::new() else {
            return Vec::new();
        };
        event
            .set_action(if repeat { key::Action::Repeat } else { key::Action::Press })
            .set_key(input.key)
            .set_mods(input.mods)
            .set_utf8(input.text.as_deref());
        if let Some(ch) = input.unshifted {
            event.set_unshifted_codepoint(ch);
        }
        self.encoder.set_options_from_terminal(&self.terminal);
        let mut out = Vec::new();
        let _ = self.encoder.encode_to_vec(&event, &mut out);
        out
    }

    /// Snapshot the viewport with resolved RGB colours.
    pub fn screen(&mut self) -> Result<Screen> {
        let snapshot = self.render.update(&self.terminal).map_err(fault)?;
        let colors = snapshot.colors().map_err(fault)?;
        let (fg, bg) = (colors.foreground, colors.background);
        let raw = snapshot.cursor().map_err(fault)?;
        let cursor = raw.viewport.filter(|_| raw.visible).map(|at| Cursor {
            col: at.x,
            row: at.y,
            shape: match raw.visual_style {
                CursorVisualStyle::Bar => CursorShape::Bar,
                CursorVisualStyle::Underline => CursorShape::Underline,
                CursorVisualStyle::BlockHollow => CursorShape::Hollow,
                _ => CursorShape::Block,
            },
            color: colors.cursor.unwrap_or(fg),
        });
        let mut rows = Vec::new();
        let mut row_iter = self.rows.update(&snapshot).map_err(fault)?;
        while let Some(row) = row_iter.next() {
            let mut line = Vec::new();
            let mut cells = self.cells.update(row).map_err(fault)?;
            let mut col = 0u16;
            while let Some(cell) = cells.next() {
                let wide = cell.raw_cell().and_then(|c| c.wide()).map_err(fault)?;
                if !matches!(wide, CellWide::SpacerTail | CellWide::SpacerHead) {
                    line.push(read_cell(cell, col, wide == CellWide::Wide, fg, bg)?);
                }
                col = col.saturating_add(1);
            }
            rows.push(line);
        }
        snapshot.clean().map_err(fault)?;
        Ok(Screen { fg, bg, rows, cursor })
    }
}

/// The C0 byte a plain Ctrl chord sends on a classic terminal: Ctrl-A..Z
/// are 0x01..0x1A, Ctrl-[, Ctrl-\ and Ctrl-] are ESC, FS and GS.
fn legacy_ctrl_byte(input: &KeyInput) -> Option<u8> {
    if input.mods != key::Mods::CTRL {
        return None;
    }
    match input.unshifted? {
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        _ => None,
    }
}

fn read_cell(cell: &CellIteration<'_>, col: u16, wide: bool, fg: Rgb, bg: Rgb) -> Result<Cell> {
    let mut text = String::new();
    cell.graphemes_utf8(&mut text).map_err(fault)?;
    let mut out = Cell {
        col,
        text,
        fg: cell.fg_color().map_err(fault)?.unwrap_or(fg),
        bg: cell.bg_color().map_err(fault)?,
        wide,
        bold: false,
        italic: false,
        faint: false,
        underline: false,
        strike: false,
    };
    if cell.has_styling().map_err(fault)? {
        let style = cell.style().map_err(fault)?;
        out.bold = style.bold;
        out.italic = style.italic;
        out.faint = style.faint;
        out.underline = style.underline != Underline::None;
        out.strike = style.strikethrough;
        if style.inverse {
            let fore = out.fg;
            out.fg = out.bg.unwrap_or(bg);
            out.bg = Some(fore);
        }
        if style.invisible {
            out.text.clear();
        }
    }
    out.bg = out.bg.filter(|c| *c != bg);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::input::{Route, route};
    use gpui::Keystroke;

    const FG: Rgb = Rgb { r: 0xe8, g: 0xeb, b: 0xf1 };
    const BG: Rgb = Rgb { r: 0x11, g: 0x13, b: 0x18 };

    fn emulator() -> Emulator {
        Emulator::new(20, 4, FG, BG).expect("libghostty-vt terminal")
    }

    #[test]
    fn output_lands_on_the_grid_with_resolved_colours() {
        let mut emu = emulator();
        emu.write(b"hello \x1b[31mred\x1b[0m\r\n\x1b[1;44mbold\x1b[0m");
        let screen = emu.screen().expect("screen");
        assert_eq!((screen.fg, screen.bg), (FG, BG));
        assert_eq!(screen.rows.len(), 4);
        assert_eq!(screen.row_text(0), "hello red");
        assert_eq!(screen.row_text(1), "bold");
        let h = screen.cell(0, 0).expect("h");
        assert_eq!((h.fg, h.bg, h.bold), (FG, None, false));
        let r = screen.cell(6, 0).expect("r");
        assert_eq!(r.text, "r");
        assert!(r.fg.r > 0x80 && r.fg.g < 0x80, "red, got {:?}", r.fg);
        let b = screen.cell(0, 1).expect("b");
        assert!(b.bold);
        assert!(b.bg.is_some_and(|c| c.b > c.r), "blue background, got {:?}", b.bg);
        let cursor = screen.cursor.expect("cursor");
        assert_eq!((cursor.col, cursor.row, cursor.shape), (4, 1, CursorShape::Block));
    }

    #[test]
    fn inverse_swaps_colours_and_wide_characters_take_two_columns() {
        let mut emu = emulator();
        emu.write("\x1b[7mx\x1b[0m界y".as_bytes());
        let screen = emu.screen().expect("screen");
        let x = screen.cell(0, 0).expect("x");
        assert_eq!((x.fg, x.bg), (BG, Some(FG)));
        let wide = screen.cell(1, 0).expect("wide");
        assert!(wide.wide);
        assert_eq!(wide.text, "界");
        assert_eq!(screen.cell(3, 0).expect("y").text, "y");
        assert_eq!(screen.row_text(0), "x界y");
    }

    #[test]
    fn title_and_replies_are_reported() {
        let mut emu = emulator();
        let effects = emu.write(b"\x1b]2;nas: btop\x07\x1b[c");
        assert_eq!(effects.title.as_deref(), Some("nas: btop"));
        assert!(effects.reply.starts_with(b"\x1b["), "device attributes reply, got {:?}", effects.reply);
    }

    #[test]
    fn cursor_position_reports_are_answered() {
        let mut emu = emulator();
        assert_eq!(emu.write(b"ab\x1b[6n").reply, b"\x1b[1;3R");
    }

    #[test]
    fn clipboard_writes_get_no_reply() {
        let mut emu = emulator();
        let effects = emu.write(b"\x1b]52;c;aGVsbG8=\x07");
        assert!(effects.reply.is_empty(), "OSC 52 must stay silent, got {:?}", effects.reply);
        assert_eq!(effects.title, None);
    }

    #[test]
    fn resize_changes_the_grid() {
        let mut emu = emulator();
        emu.resize(40, 10, 8, 16).expect("resize");
        assert_eq!(emu.size(), (40, 10));
        assert_eq!(emu.screen().expect("screen").rows.len(), 10);
    }

    fn encode(emu: &mut Emulator, source: &'static str) -> Vec<u8> {
        let Route::Encode(input) = route(&Keystroke::parse(source).expect("keystroke")) else {
            panic!("{source} is not an encoded key");
        };
        emu.encode_key(&input, false)
    }

    /// The keystroke gpui 0.2.2 builds on macOS for Ctrl+`key`: `key_char`
    /// stays `None` while Control is held (`platform/mac/events.rs:417`).
    fn ctrl(key: &str) -> Keystroke {
        Keystroke {
            modifiers: gpui::Modifiers { control: true, ..gpui::Modifiers::default() },
            key: key.into(),
            key_char: None,
        }
    }

    fn encode_keystroke(emu: &mut Emulator, keystroke: &Keystroke) -> Vec<u8> {
        let Route::Encode(input) = route(keystroke) else {
            panic!("{keystroke:?} is not an encoded key");
        };
        emu.encode_key(&input, false)
    }

    #[test]
    fn every_ctrl_letter_sends_its_control_byte() {
        let mut emu = emulator();
        let mut expected: Vec<(String, u8)> = ('a'..='z').map(|c| (c.to_string(), c as u8 - b'a' + 1)).collect();
        expected.extend([("[".to_owned(), 0x1b), ("\\".to_owned(), 0x1c), ("]".to_owned(), 0x1d)]);
        let wrong: Vec<String> = expected
            .iter()
            .filter_map(|(key, byte)| {
                let bytes = encode_keystroke(&mut emu, &ctrl(key));
                (bytes != [*byte]).then(|| format!("ctrl-{key}: {:?}", String::from_utf8_lossy(&bytes)))
            })
            .collect();
        assert!(wrong.is_empty(), "wrong control bytes: {wrong:#?}");
    }

    #[test]
    fn kitty_keyboard_mode_keeps_ctrl_chords_unambiguous() {
        let mut emu = emulator();
        // The program pushes kitty flags (disambiguate), as fish 4 does.
        emu.write(b"\x1b[>1u");
        assert_eq!(encode_keystroke(&mut emu, &ctrl("u")), b"\x1b[117;5u");
        assert_eq!(encode_keystroke(&mut emu, &ctrl("i")), b"\x1b[105;5u");
        // ... and pops them again.
        emu.write(b"\x1b[<u");
        assert_eq!(encode_keystroke(&mut emu, &ctrl("u")), [0x15]);
        assert_eq!(encode_keystroke(&mut emu, &ctrl("i")), [0x09]);
    }

    #[test]
    fn ctrl_chords_with_more_modifiers_stay_with_libghostty() {
        let mut emu = emulator();
        let mut ctrl_alt_u = ctrl("u");
        ctrl_alt_u.modifiers.alt = true;
        assert_eq!(encode_keystroke(&mut emu, &ctrl_alt_u), b"\x1b\x15");
    }

    #[test]
    fn keys_encode_to_terminal_input() {
        let mut emu = emulator();
        assert_eq!(encode(&mut emu, "ctrl-c"), [0x03]);
        assert_eq!(encode(&mut emu, "ctrl-a"), [0x01]);
        assert_eq!(encode(&mut emu, "escape"), [0x1b]);
        assert_eq!(encode(&mut emu, "enter"), b"\r");
        assert_eq!(encode(&mut emu, "tab"), b"\t");
        assert_eq!(encode(&mut emu, "backspace"), [0x7f]);
        assert_eq!(encode(&mut emu, "left"), b"\x1b[D");
        // Cursor-key application mode (DECCKM), as full-screen programs set it.
        emu.write(b"\x1b[?1h");
        assert_eq!(encode(&mut emu, "up"), b"\x1bOA");
    }
}

