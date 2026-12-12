//! gpui keystrokes → terminal input: which keys libghostty-vt encodes,
//! which are text for the platform input handler, and which chords stay
//! with the app (Cmd chords).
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
    /// The key's own character, for single-character keys.
    pub unshifted: Option<char>,
    pub mods: Mods,
}

/// Where a key-down goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Encode with libghostty-vt and consume it: named keys (Enter, Tab,
    /// arrows, ...) and Ctrl chords.
    Encode(KeyInput),
    /// Leave it to the platform input handler, which commits the typed
    /// text (dead keys and input methods included).
    Text,
    /// A Cmd chord: the app's.
    Ignore,
}

/// Route a keystroke (see [`Route`]).
pub fn route(keystroke: &Keystroke) -> Route {
    let m = keystroke.modifiers;
    if m.platform {
        return Route::Ignore;
    }
    let mut mods = Mods::empty();
    mods.set(Mods::SHIFT, m.shift);
    mods.set(Mods::CTRL, m.control);
    mods.set(Mods::ALT, m.alt);
    let typed = keystroke.key_char.as_deref().filter(|t| !t.is_empty());
    if let Some(key) = named_key(&keystroke.key, typed) {
        return Route::Encode(KeyInput { key, text: None, unshifted: None, mods });
    }
    if !m.control {
        return Route::Text;
    }
    // A Ctrl chord: name the key after the character the layout types
    // when the reported key name disagrees with it.
    let name = keystroke.key.as_str();
    let ch = single_char(typed)
        .filter(|c| !c.is_control() && key_code(&c.to_lowercase().to_string()) != Key::Unidentified)
        .map(|c| c.to_ascii_lowercase())
        .or_else(|| single_char(Some(name)));
    let key = match ch {
        Some(c) => key_code(&c.to_string()),
        None => key_code(name),
    };
    let text = ch.filter(|c| !c.is_control()).map(String::from);
    Route::Encode(KeyInput { key, text, unshifted: ch, mods })
}

fn single_char(text: Option<&str>) -> Option<char> {
    let mut chars = text?.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// Keys libghostty-vt encodes by name: editing and navigation keys, and the
/// control characters a key may type whatever its reported name.
fn named_key(name: &str, typed: Option<&str>) -> Option<Key> {
    let by_char = match single_char(typed) {
        Some('\r' | '\n') => Some(Key::Enter),
        Some('\t') => Some(Key::Tab),
        Some('\u{1b}') => Some(Key::Escape),
        Some('\u{7f}' | '\u{8}') => Some(Key::Backspace),
        _ => None,
    };
    let named = matches!(
        name,
        "enter"
            | "return"
            | "tab"
            | "backspace"
            | "escape"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "delete"
            | "insert"
    ) || name.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok() && key_code(name) != Key::Unidentified);
    by_char.or(named.then(|| key_code(name)))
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
    use gpui_kit::Modifiers;

    /// A keystroke as the platform reports it: `mods` is a `-`-joined list
    /// of `ctrl`, `alt`, `shift`, `cmd`.
    fn ks(mods: &str, key: &str, key_char: Option<&str>) -> Keystroke {
        let has = |m: &str| mods.split('-').any(|x| x == m);
        let modifiers = Modifiers {
            control: has("ctrl"),
            alt: has("alt"),
            shift: has("shift"),
            platform: has("cmd"),
            ..Modifiers::default()
        };
        Keystroke { modifiers, key: key.into(), key_char: key_char.map(Into::into) }
    }

    fn encoded(route: Route) -> (Key, Mods) {
        match route {
            Route::Encode(input) => (input.key, input.mods),
            other => panic!("expected Encode, got {other:?}"),
        }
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
    fn cmd_chords_stay_with_the_app() {
        assert_eq!(route(&ks("cmd", "c", None)), Route::Ignore);
        assert_eq!(route(&ks("cmd", "w", None)), Route::Ignore);
        assert_eq!(route(&ks("cmd-shift", "t", None)), Route::Ignore);
        assert_eq!(route(&ks("cmd", "enter", Some("\n"))), Route::Ignore);
    }

    #[test]
    fn typed_text_goes_to_the_input_handler_never_to_the_key_name() {
        // L9: synthetic events report key "a" whatever was typed.
        assert_eq!(route(&ks("", "a", Some("l"))), Route::Text);
        assert_eq!(route(&ks("", "a", Some("a"))), Route::Text);
        assert_eq!(route(&ks("shift", "a", Some("A"))), Route::Text);
        assert_eq!(route(&ks("shift", "1", Some("!"))), Route::Text);
        assert_eq!(route(&ks("", "space", Some(" "))), Route::Text);
        // Option text and dead keys compose in the input handler.
        assert_eq!(route(&ks("alt", "f", Some("ƒ"))), Route::Text);
        assert_eq!(route(&ks("alt", "e", Some("´"))), Route::Text);
        assert_eq!(route(&ks("", "a", None)), Route::Text);
    }

    #[test]
    fn named_keys_are_encoded() {
        assert_eq!(encoded(route(&ks("", "enter", Some("\n")))), (Key::Enter, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "tab", Some("\t")))), (Key::Tab, Mods::empty()));
        assert_eq!(encoded(route(&ks("shift", "tab", None))), (Key::Tab, Mods::SHIFT));
        assert_eq!(encoded(route(&ks("", "backspace", None))), (Key::Backspace, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "escape", None))), (Key::Escape, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "up", None))), (Key::ArrowUp, Mods::empty()));
        assert_eq!(encoded(route(&ks("alt", "left", None))), (Key::ArrowLeft, Mods::ALT));
        assert_eq!(encoded(route(&ks("", "home", None))), (Key::Home, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "pagedown", None))), (Key::PageDown, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "delete", None))), (Key::Delete, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "insert", None))), (Key::Insert, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "f5", None))), (Key::F5, Mods::empty()));
        let Route::Encode(enter) = route(&ks("", "enter", Some("\n"))) else { unreachable!() };
        assert_eq!((enter.text, enter.unshifted), (None, None));
    }

    #[test]
    fn control_characters_name_the_key_whatever_the_key_name() {
        assert_eq!(encoded(route(&ks("", "a", Some("\r")))), (Key::Enter, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "a", Some("\n")))), (Key::Enter, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "a", Some("\t")))), (Key::Tab, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "a", Some("\u{1b}")))), (Key::Escape, Mods::empty()));
        assert_eq!(encoded(route(&ks("", "a", Some("\u{7f}")))), (Key::Backspace, Mods::empty()));
    }

    #[test]
    fn ctrl_chords_are_encoded_from_the_typed_character() {
        let Route::Encode(ctrl_c) = route(&ks("ctrl", "c", None)) else { panic!("ctrl-c") };
        assert_eq!((ctrl_c.key, ctrl_c.mods, ctrl_c.unshifted), (Key::C, Mods::CTRL, Some('c')));
        assert_eq!(ctrl_c.text.as_deref(), Some("c"));
        // Key name and character disagree (non-US layout, synthetic events).
        let Route::Encode(ctrl_l) = route(&ks("ctrl", "a", Some("l"))) else { panic!("ctrl-l") };
        assert_eq!((ctrl_l.key, ctrl_l.unshifted, ctrl_l.text.as_deref()), (Key::L, Some('l'), Some("l")));
        assert_eq!(encoded(route(&ks("ctrl-alt", "x", None))), (Key::X, Mods::CTRL | Mods::ALT));
        assert_eq!(encoded(route(&ks("ctrl", "space", Some(" ")))), (Key::Space, Mods::CTRL));
    }
}
