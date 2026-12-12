//! Keyboard shortcuts (S3h). Bindings live in the `AppView` key context and
//! exclude focused text inputs (`!Input`), so typing in the Nodes search box
//! never triggers a shortcut. `cmd-r` also works from an input, and Escape
//! there leaves the input (a second Escape goes back to Host).
//!
//! A focused terminal session (`Terminal` context) gets every key except
//! Cmd chords: the app's non-Cmd bindings exclude it, and Tab / Shift-Tab
//! (the kit Root's focus cycling) are disabled inside it.

use gpui_kit::{KeyBinding, NoAction};

gpui_kit::actions!(
    thm,
    [
        SelectHost1,
        SelectHost2,
        SelectHost3,
        SelectHost4,
        SelectHost5,
        SelectHost6,
        SelectHost7,
        SelectHost8,
        SelectHost9,
        PrevView,
        NextView,
        RefreshSelected,
        RefreshAll,
        OpenSsh,
        OpenBtop,
        TogglePrivacy,
        SearchNodes,
        OpenConfig,
        BackToHost,
        CloseTerminalTab,
    ]
);

/// Key context set on the root view.
pub const ROOT_CONTEXT: &str = "AppView";
/// Context predicate for single-key shortcuts: not while an input or a
/// terminal has focus.
pub const SHORTCUT_CONTEXT: &str = "AppView && !Input && !Terminal";
/// Context predicate for Cmd chords that inputs keep (they work in a terminal).
pub const CMD_SHORTCUT_CONTEXT: &str = "AppView && !Input";
/// Context predicate for non-Cmd keys that also work inside inputs.
pub const OUTSIDE_TERMINAL_CONTEXT: &str = "AppView && !Terminal";
/// Key context of a terminal session view.
pub const TERMINAL_CONTEXT: &str = "Terminal";
/// Keys other components bind that a focused terminal sends to its program.
const TERMINAL_PASSTHROUGH: &[&str] = &["tab", "shift-tab"];
/// Closes the selected terminal tab while a terminal has focus.
pub const CLOSE_TERMINAL_KEY: &str = "cmd-w";

/// What a shortcut does, independent of gpui action types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Select the Nth (zero-based) monitored host and show Host.
    SelectHost(usize),
    PrevView,
    NextView,
    /// Refresh the selected host and rescan the tailnet.
    RefreshSelected,
    /// Refresh every monitored host and rescan the tailnet.
    RefreshAll,
    Ssh,
    Btop,
    TogglePrivacy,
    /// Show Nodes and focus its search field.
    SearchNodes,
    OpenConfig,
    BackToHost,
}

/// `(keystroke, command, works while a text input is focused)`.
pub const KEYMAP: &[(&str, Command, bool)] = &[
    ("1", Command::SelectHost(0), false),
    ("2", Command::SelectHost(1), false),
    ("3", Command::SelectHost(2), false),
    ("4", Command::SelectHost(3), false),
    ("5", Command::SelectHost(4), false),
    ("6", Command::SelectHost(5), false),
    ("7", Command::SelectHost(6), false),
    ("8", Command::SelectHost(7), false),
    ("9", Command::SelectHost(8), false),
    ("left", Command::PrevView, false),
    ("right", Command::NextView, false),
    ("r", Command::RefreshSelected, false),
    ("cmd-r", Command::RefreshSelected, true),
    ("shift-r", Command::RefreshAll, false),
    ("t", Command::Ssh, false),
    ("b", Command::Btop, false),
    ("p", Command::TogglePrivacy, false),
    ("/", Command::SearchNodes, false),
    ("e", Command::OpenConfig, false),
    // Bound outside the `!Input` guard at shell depth, so a focused input
    // handles Escape first; when it propagates, the shell leaves the input.
    ("escape", Command::BackToHost, true),
];

#[allow(dead_code, reason = "About view (T9)")]
/// Shortcut reference for the About view (artboard `SHORTCUTS`).
pub const SHORTCUT_HELP: &[(&str, &str)] = &[
    ("1 – 9", "Select monitored host"),
    ("← / →", "Previous / next view"),
    ("r", "Refresh selected host"),
    ("R", "Refresh every host"),
    ("T", "Open SSH in a terminal tab"),
    ("B", "Run btop › htop › top in a terminal tab"),
    ("P", "Toggle privacy mask"),
    ("/", "Search nodes"),
    ("E", "Open config.json"),
    ("Esc", "Back to Host"),
    ("⌘W", "Close the focused terminal tab"),
];

/// The context a KEYMAP binding gets. Cmd chords stay with the app in a
/// focused terminal; other keys never fire there. `in_input` lets a binding
/// also fire while a text input has focus:
///
/// | | in inputs | not in inputs |
/// |---|---|---|
/// | Cmd chord | `AppView` | `AppView && !Input` |
/// | other key | `AppView && !Terminal` | `AppView && !Input && !Terminal` |
fn context_for(key: &str, in_input: bool) -> &'static str {
    let cmd = key.starts_with("cmd-") || key.contains("-cmd-");
    match (cmd, in_input) {
        (true, true) => ROOT_CONTEXT,
        (true, false) => CMD_SHORTCUT_CONTEXT,
        (false, true) => OUTSIDE_TERMINAL_CONTEXT,
        (false, false) => SHORTCUT_CONTEXT,
    }
}

fn binding(key: &'static str, command: Command, in_input: bool) -> KeyBinding {
    let context = Some(context_for(key, in_input));
    match command {
        Command::SelectHost(0) => KeyBinding::new(key, SelectHost1, context),
        Command::SelectHost(1) => KeyBinding::new(key, SelectHost2, context),
        Command::SelectHost(2) => KeyBinding::new(key, SelectHost3, context),
        Command::SelectHost(3) => KeyBinding::new(key, SelectHost4, context),
        Command::SelectHost(4) => KeyBinding::new(key, SelectHost5, context),
        Command::SelectHost(5) => KeyBinding::new(key, SelectHost6, context),
        Command::SelectHost(6) => KeyBinding::new(key, SelectHost7, context),
        Command::SelectHost(7) => KeyBinding::new(key, SelectHost8, context),
        Command::SelectHost(_) => KeyBinding::new(key, SelectHost9, context),
        Command::PrevView => KeyBinding::new(key, PrevView, context),
        Command::NextView => KeyBinding::new(key, NextView, context),
        Command::RefreshSelected => KeyBinding::new(key, RefreshSelected, context),
        Command::RefreshAll => KeyBinding::new(key, RefreshAll, context),
        Command::Ssh => KeyBinding::new(key, OpenSsh, context),
        Command::Btop => KeyBinding::new(key, OpenBtop, context),
        Command::TogglePrivacy => KeyBinding::new(key, TogglePrivacy, context),
        Command::SearchNodes => KeyBinding::new(key, SearchNodes, context),
        Command::OpenConfig => KeyBinding::new(key, OpenConfig, context),
        Command::BackToHost => KeyBinding::new(key, BackToHost, context),
    }
}

/// Every shortcut binding plus the terminal passthrough; register once with
/// `cx.bind_keys`.
pub fn bindings() -> Vec<KeyBinding> {
    KEYMAP
        .iter()
        .map(|(key, command, in_input)| binding(key, *command, *in_input))
        .chain(TERMINAL_PASSTHROUGH.iter().map(|key| KeyBinding::new(key, NoAction, Some(TERMINAL_CONTEXT))))
        .chain([KeyBinding::new(CLOSE_TERMINAL_KEY, CloseTerminalTab, Some(TERMINAL_CONTEXT))])
        .collect()
}

#[cfg_attr(not(test), allow(dead_code, reason = "pure lookup for tests and help"))]
/// Command bound to `key`, if any (pure lookup used by tests and help).
pub fn command_for(key: &str) -> Option<Command> {
    KEYMAP.iter().find(|(k, _, _)| *k == key).map(|(_, c, _)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_select_hosts_one_to_nine() {
        for n in 1..=9usize {
            assert_eq!(command_for(&n.to_string()), Some(Command::SelectHost(n - 1)));
        }
        assert_eq!(command_for("0"), None);
    }

    #[test]
    fn spec_keys_map_to_their_commands() {
        assert_eq!(command_for("left"), Some(Command::PrevView));
        assert_eq!(command_for("right"), Some(Command::NextView));
        assert_eq!(command_for("r"), Some(Command::RefreshSelected));
        assert_eq!(command_for("cmd-r"), Some(Command::RefreshSelected));
        assert_eq!(command_for("shift-r"), Some(Command::RefreshAll));
        assert_eq!(command_for("t"), Some(Command::Ssh));
        assert_eq!(command_for("b"), Some(Command::Btop));
        assert_eq!(command_for("p"), Some(Command::TogglePrivacy));
        assert_eq!(command_for("/"), Some(Command::SearchNodes));
        assert_eq!(command_for("e"), Some(Command::OpenConfig));
        assert_eq!(command_for("escape"), Some(Command::BackToHost));
    }

    #[test]
    fn keys_are_unique_and_only_cmd_r_and_escape_work_inside_inputs() {
        for (i, (key, _, _)) in KEYMAP.iter().enumerate() {
            assert!(KEYMAP[i + 1..].iter().all(|(k, _, _)| k != key), "duplicate {key}");
        }
        let in_input: Vec<&str> = KEYMAP.iter().filter(|(_, _, i)| *i).map(|(k, _, _)| *k).collect();
        assert_eq!(in_input, ["cmd-r", "escape"]);
    }

    #[test]
    fn bindings_parse() {
        assert_eq!(bindings().len(), KEYMAP.len() + TERMINAL_PASSTHROUGH.len() + 1);
    }

    use gpui_kit::{KeyContext, Keymap, Keystroke};

    /// Action names the app keymap (plus the kit Root's Tab binding)
    /// resolves for `key` with the given context stack, outermost first.
    fn resolve(key: &'static str, stack: &[&str]) -> Vec<&'static str> {
        let mut all = bindings();
        // gpui-kit's Root binds Tab to focus cycling; stand in with any action.
        all.push(KeyBinding::new("tab", NextView, Some("Root")));
        let keymap = Keymap::new(all);
        let stack: Vec<KeyContext> = stack.iter().map(|c| KeyContext::parse(c).expect("context")).collect();
        let input = [Keystroke::parse(key).expect("keystroke")];
        keymap.bindings_for_input(&input, &stack).0.iter().map(|b| b.action().name()).collect()
    }

    #[test]
    fn a_focused_terminal_gets_every_key_but_cmd_chords() {
        let terminal = ["Root", ROOT_CONTEXT, TERMINAL_CONTEXT];
        for (key, _, _) in KEYMAP.iter().filter(|(k, _, _)| !k.starts_with("cmd-")) {
            assert!(resolve(key, &terminal).is_empty(), "{key} must reach the terminal");
        }
        for key in ["tab", "shift-tab", "ctrl-c", "up", "a"] {
            assert!(resolve(key, &terminal).is_empty(), "{key} must reach the terminal");
        }
        assert_eq!(resolve("cmd-r", &terminal), ["thm::RefreshSelected"]);
        assert_eq!(resolve("cmd-w", &terminal), ["thm::CloseTerminalTab"]);
        assert!(resolve("cmd-w", &["Root", ROOT_CONTEXT]).is_empty(), "cmd-w only inside a terminal");
    }

    #[test]
    fn app_shortcuts_still_work_outside_the_terminal() {
        let shell = ["Root", ROOT_CONTEXT];
        assert_eq!(resolve("t", &shell), ["thm::OpenSsh"]);
        assert_eq!(resolve("escape", &shell), ["thm::BackToHost"]);
        assert_eq!(resolve("tab", &shell), ["thm::NextView"]);
        let input = ["Root", ROOT_CONTEXT, "Input"];
        assert!(resolve("t", &input).is_empty());
        assert_eq!(resolve("escape", &input), ["thm::BackToHost"]);
        assert_eq!(resolve("cmd-r", &input), ["thm::RefreshSelected"]);
    }

    /// Action names `key` resolves to with the given context stack when it is
    /// the only binding, under the context [`context_for`] gives a KEYMAP
    /// entry with this `in_input` flag.
    fn resolve_extra(key: &'static str, in_input: bool, stack: &[&str]) -> Vec<&'static str> {
        let keymap = Keymap::new(vec![KeyBinding::new(key, NextView, Some(context_for(key, in_input)))]);
        let stack: Vec<KeyContext> = stack.iter().map(|c| KeyContext::parse(c).expect("context")).collect();
        let input = [Keystroke::parse(key).expect("keystroke")];
        keymap.bindings_for_input(&input, &stack).0.iter().map(|b| b.action().name()).collect()
    }

    #[test]
    fn a_cmd_chord_not_meant_for_inputs_stays_out_of_inputs() {
        let input = ["Root", ROOT_CONTEXT, "Input"];
        assert!(resolve_extra("cmd-x", false, &input).is_empty());
        // Cmd chords stay with the app in a terminal (S5) and the shell.
        assert_eq!(resolve_extra("cmd-x", false, &["Root", ROOT_CONTEXT, TERMINAL_CONTEXT]), ["thm::NextView"]);
        assert_eq!(resolve_extra("cmd-x", false, &["Root", ROOT_CONTEXT]), ["thm::NextView"]);
        // An input-safe Cmd chord works everywhere.
        assert_eq!(resolve_extra("cmd-x", true, &input), ["thm::NextView"]);
    }

    #[test]
    fn a_terminal_nested_in_the_pane_still_gets_every_key() {
        let nested = ["Root", ROOT_CONTEXT, "Resizable", "TabPanel", TERMINAL_CONTEXT];
        for (key, _, _) in KEYMAP.iter().filter(|(k, _, _)| !k.starts_with("cmd-")) {
            assert!(resolve(key, &nested).is_empty(), "{key} must reach the terminal");
        }
        for key in ["tab", "shift-tab", "escape", "left", "ctrl-c"] {
            assert!(resolve(key, &nested).is_empty(), "{key} must reach the terminal");
        }
        let ctrl_chords = ('a'..='z').map(|c| format!("ctrl-{c}")).chain(["ctrl-[", "ctrl-]", "ctrl-\\"].map(String::from));
        for chord in ctrl_chords {
            let key: &'static str = Box::leak(chord.into_boxed_str());
            assert!(resolve(key, &nested).is_empty(), "{key} must reach the terminal");
        }
        assert_eq!(resolve("cmd-r", &nested), ["thm::RefreshSelected"]);
        assert_eq!(resolve("cmd-w", &nested), ["thm::CloseTerminalTab"]);
    }
}
