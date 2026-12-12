//! gpui keystrokes → libghostty-vt key input, and which chords stay with
//! the app (Cmd chords).
//!
//! The key-name table and the platform-chord policy are derived from
//! gpui-cn (Apache-2.0), itself derived from Herdr (Apache-2.0).

use ghostty_vt::key::{Key, Mods};
use gpui_kit::Keystroke;

/// One key press for the terminal's key encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    /// Text the key produces, never a control character (the encoder
    /// derives Ctrl sequences from `key` and `mods`).
    pub text: Option<String>,
    /// The key's own character, for single-character key names.
    pub unshifted: Option<char>,
    pub mods: Mods,
}

/// Translate a keystroke; `None` for Cmd chords, which stay with the app.
pub fn key_input(keystroke: &Keystroke) -> Option<KeyInput> {
    let m = keystroke.modifiers;
    if m.platform {
        return None;
    }
    let mut mods = Mods::empty();
    mods.set(Mods::SHIFT, m.shift);
    mods.set(Mods::CTRL, m.control);
    mods.set(Mods::ALT, m.alt);
    let name = keystroke.key.as_str();
    let single = name.chars().count() == 1;
    let text = keystroke
        .key_char
        .as_deref()
        .filter(|t| !t.is_empty())
        .or(single.then_some(name))
        .filter(|t| !t.chars().any(char::is_control))
        .map(str::to_owned);
    Some(KeyInput { key: key_code(name), text, unshifted: name.chars().next().filter(|_| single), mods })
}

/// Map a gpui key name to a libghostty key code.
pub fn key_code(name: &str) -> Key {
    let offset = |base: Key, index: u8| Key::try_from(base as i32 + i32::from(index)).unwrap_or(Key::Unidentified);
    if let [byte] = name.as_bytes() {
        if byte.is_ascii_alphabetic() {
            return offset(Key::A, byte.to_ascii_lowercase() - b'a');
        }
        if byte.is_ascii_digit() {
            return offset(Key::Digit0, byte - b'0');
        }
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=25).contains(n)) {
        return offset(Key::F1, n - 1);
    }
    match name {
        "enter" | "return" => Key::Enter,
        "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "space" | " " => Key::Space,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        "-" => Key::Minus,
        "=" => Key::Equal,
        "[" => Key::BracketLeft,
        "]" => Key::BracketRight,
        "\\" => Key::Backslash,
        ";" => Key::Semicolon,
        "'" => Key::Quote,
        "," => Key::Comma,
        "." => Key::Period,
        "/" => Key::Slash,
        "`" => Key::Backquote,
        _ => Key::Unidentified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(source: &'static str) -> Option<KeyInput> {
        key_input(&Keystroke::parse(source).expect("keystroke"))
    }

    #[test]
    fn gpui_key_names_map_to_ghostty_keys() {
        assert_eq!(key_code("a"), Key::A);
        assert_eq!(key_code("Z"), Key::Z);
        assert_eq!(key_code("0"), Key::Digit0);
        assert_eq!(key_code("9"), Key::Digit9);
        assert_eq!(key_code("f1"), Key::F1);
        assert_eq!(key_code("f12"), Key::F12);
        assert_eq!(key_code("enter"), Key::Enter);
        assert_eq!(key_code("escape"), Key::Escape);
        assert_eq!(key_code("tab"), Key::Tab);
        assert_eq!(key_code("backspace"), Key::Backspace);
        assert_eq!(key_code("space"), Key::Space);
        assert_eq!(key_code("up"), Key::ArrowUp);
        assert_eq!(key_code("down"), Key::ArrowDown);
        assert_eq!(key_code("left"), Key::ArrowLeft);
        assert_eq!(key_code("right"), Key::ArrowRight);
        assert_eq!(key_code("pageup"), Key::PageUp);
        assert_eq!(key_code("delete"), Key::Delete);
        assert_eq!(key_code("/"), Key::Slash);
        assert_eq!(key_code("-"), Key::Minus);
        assert_eq!(key_code("f99"), Key::Unidentified);
        assert_eq!(key_code("volumeup"), Key::Unidentified);
    }

    #[test]
    fn cmd_chords_are_not_claimed() {
        assert_eq!(input("cmd-c"), None);
        assert_eq!(input("cmd-r"), None);
        assert_eq!(input("cmd-shift-t"), None);
    }

    #[test]
    fn other_chords_become_key_input() {
        let ctrl_c = input("ctrl-c").expect("ctrl-c");
        assert_eq!((ctrl_c.key, ctrl_c.mods), (Key::C, Mods::CTRL));
        assert_eq!(ctrl_c.unshifted, Some('c'));
        let escape = input("escape").expect("escape");
        assert_eq!((escape.key, escape.text, escape.unshifted), (Key::Escape, None, None));
        let shift_tab = input("shift-tab").expect("shift-tab");
        assert_eq!((shift_tab.key, shift_tab.mods), (Key::Tab, Mods::SHIFT));
        let alt_left = input("alt-left").expect("alt-left");
        assert_eq!((alt_left.key, alt_left.mods), (Key::ArrowLeft, Mods::ALT));
        assert_eq!(input("t").expect("t").text.as_deref(), Some("t"));
    }

    #[test]
    fn typed_text_wins_and_control_characters_are_dropped() {
        let mut keystroke = Keystroke::parse("shift-a").expect("keystroke");
        keystroke.key_char = Some("A".into());
        let a = key_input(&keystroke).expect("shift-a");
        assert_eq!((a.text.as_deref(), a.unshifted, a.mods), (Some("A"), Some('a'), Mods::SHIFT));
        let mut enter = Keystroke::parse("enter").expect("keystroke");
        enter.key_char = Some("\r".into());
        assert_eq!(key_input(&enter).expect("enter").text, None);
    }
}
