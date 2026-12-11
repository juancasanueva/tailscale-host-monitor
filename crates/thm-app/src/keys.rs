//! Keyboard shortcuts (S3h). Bindings live in the `AppView` key context and
//! exclude focused text inputs (`!Input`), so typing in the Nodes search box
//! never triggers a shortcut. `cmd-r` also works from an input, and Escape
//! there leaves the input (a second Escape goes back to Host).

use gpui_kit::KeyBinding;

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
    ]
);

/// Key context set on the root view.
pub const ROOT_CONTEXT: &str = "AppView";
/// Context predicate for single-key shortcuts: not while an input has focus.
pub const SHORTCUT_CONTEXT: &str = "AppView && !Input";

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
    ("T", "Open SSH in Terminal"),
    ("B", "Run btop › htop › top over SSH"),
    ("P", "Toggle privacy mask"),
    ("/", "Search nodes"),
    ("E", "Open config.json"),
    ("Esc", "Back to Host"),
];

fn binding(key: &'static str, command: Command, in_input: bool) -> KeyBinding {
    let context = Some(if in_input { ROOT_CONTEXT } else { SHORTCUT_CONTEXT });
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

/// Every shortcut binding; register once with `cx.bind_keys`.
pub fn bindings() -> Vec<KeyBinding> {
    KEYMAP.iter().map(|(key, command, in_input)| binding(key, *command, *in_input)).collect()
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
        assert_eq!(bindings().len(), KEYMAP.len());
    }
}
