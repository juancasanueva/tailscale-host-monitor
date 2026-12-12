//! gpui keystrokes → terminal input: which keys libghostty-vt encodes,
//! which are text for the platform input handler, and which chords stay
//! with the app (Cmd chords).
//!
//! The key-name table and the platform-chord policy are derived from
//! gpui-cn (Apache-2.0), itself derived from Herdr (Apache-2.0).

use ghostty_vt::key::{Key, Mods};
use gpui::Keystroke;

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
    let ch = ctrl_char(typed, &keystroke.key);
    let key = ch.map_or_else(|| key_code(&keystroke.key), |c| key_code(&c.to_string()));
    let text = ch.filter(|c| !c.is_control()).map(String::from);
    Route::Encode(KeyInput { key, text, unshifted: ch, mods })
}

/// The character a Ctrl chord is named after.
///
/// gpui 0.2.2 on macOS never reports `key_char` while Control is held
/// (`platform/mac/events.rs:417`) and names the key after the layout's
/// character for the hardware keycode (`events.rs:392`), so on macOS this is
/// the key name. A
/// typed character the key table knows wins when a platform does report
/// one. Ctrl chords ignore case, so the result is lowercased once.
fn ctrl_char(typed: Option<&str>, name: &str) -> Option<char> {
    let known = |c: &char| !c.is_control() && key_code(&c.to_string()) != Key::Unidentified;
    single_char(typed).filter(known).or_else(|| single_char(Some(name))).map(|c| c.to_ascii_lowercase())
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
    use gpui::Modifiers;

    /// A keystroke with exactly these fields (see [`mac_ctrl`] for the shape
    /// macOS gives Ctrl chords): `mods` is a `-`-joined list of `ctrl`,
    /// `alt`, `shift` and `cmd`.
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

    /// A Ctrl chord as gpui 0.2.2's macOS `parse_keystroke` reports it:
    /// `key` is the layout character for the keycode
    /// (`platform/mac/events.rs:392`), `key_char` is `None` while Control is
    /// held (events.rs:417), and Shift stays set with a lowercase key
    /// (events.rs:428).
    fn mac_ctrl(layout_char: &str, shift: bool) -> Keystroke {
        ks(if shift { "ctrl-shift" } else { "ctrl" }, layout_char, None)
    }

    fn ctrl_route(keystroke: &Keystroke) -> (Key, Option<char>, Mods) {
        match route(keystroke) {
            Route::Encode(input) => (input.key, input.unshifted, input.mods),
            other => panic!("expected Encode, got {other:?}"),
        }
    }

    #[test]
    fn mac_ctrl_chords_are_named_after_the_keycode() {
        // Real hardware keycode 32 on a US layout: Ctrl-U.
        assert_eq!(ctrl_route(&mac_ctrl("u", false)), (Key::U, Some('u'), Mods::CTRL));
        assert_eq!(ctrl_route(&mac_ctrl("u", true)), (Key::U, Some('u'), Mods::CTRL | Mods::SHIFT));
        assert_eq!(ctrl_route(&mac_ctrl("[", false)), (Key::BracketLeft, Some('['), Mods::CTRL));
        // A synthetic event with keycode 0 (the gentle-screen tool, L9) is
        // reported as "a": the intended letter never reaches the app, so it
        // can only be encoded as Ctrl-A.
        assert_eq!(ctrl_route(&mac_ctrl("a", false)), (Key::A, Some('a'), Mods::CTRL));
    }

    #[test]
    fn ctrl_char_lowercases_once_and_prefers_a_known_typed_character() {
        assert_eq!(ctrl_char(None, "u"), Some('u'));
        assert_eq!(ctrl_char(Some("L"), "a"), Some('l'));
        assert_eq!(ctrl_char(None, "U"), Some('u'));
        // Unknown or control characters fall back to the key name.
        assert_eq!(ctrl_char(Some("é"), "e"), Some('e'));
        assert_eq!(ctrl_char(Some("\u{15}"), "u"), Some('u'));
        assert_eq!(ctrl_char(None, "space"), None);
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
