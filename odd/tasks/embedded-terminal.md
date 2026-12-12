# Embedded terminal (libghostty) — replaces the external Terminal.app

Branch `feat/embedded-terminal`. SSH and btop open inside the app in a bottom pane
(vertical stack, horizontal splitter) with one tab per session, emulated by libghostty-vt.

## Specs

- **S1** — "I dont want an external terminal, I want an embeded terminal" → the SSH and BTOP actions (toolbar buttons, Fleet row SSH button, `T`/`B` shortcuts) no longer launch Terminal.app; they open a session inside the app window.
- **S2** — "in a pane below, with a horizontal splitter" → the terminal pane sits below the main content area; a draggable horizontal divider resizes content vs terminal. Decision L3: the pane spans the main area in every view (Host, Fleet, Nodes, About), not only Host.
- **S3** — "and multiple tabs if we open more than one terminal" → each opened session is a tab (labelled with host and `ssh`/`btop`); tabs can be selected and closed; closing the last tab hides the pane.
- **S4** — "Make the ternimal using libghostty" → terminal emulation (VT parsing, screen grid, colors, cursor, key encoding) uses libghostty-vt through the `ghostty-vt` crate (decision L3: official prebuilt, no Zig); the PTY runs `ssh -t -- <host> [btop || htop || top]` with the existing `valid_ssh_host` guard.
- **S5** — (derived from S1) a focused terminal receives every key (letters, digits, arrows, Escape, Ctrl chords) instead of the app's single-key shortcuts; Cmd chords stay with the app.

## Tasks

| ID | Specs | Route | Status | Commit |
|----|-------|-------|--------|--------|
| T1 | S4 S5 | worker | done (88 tests, clippy clean) | see L5 |
| T1b | S4 S5 | worker | pending | |
| T2 | S1 S2 S3 | worker | done (92 tests, clippy clean) | see L7 |
| T3 | S1–S5 | inline | pending | |

- T1 — `terminal` module: PTY session (portable-pty, reader thread → channel), ghostty-vt `Terminal` + render snapshot painted as a cell grid on a gpui canvas, key encoding, resize, title/exit handling; unit tests for argv/key mapping.
- T1b — review-f0523724f7eecac1 advisories: output task starves UI (R4-001: yield/cap per update), kill ssh off the UI thread (R3-kill/R4-002), IME dead keys/composition bypassed by on_key_down (R3-ime), Cmd chords now fire inside inputs (R3-cmd-chords), exit code race (R3-exit/R4-003), snapshot error swallowed (R3-snapshot/R4-004), resize desync (R4-005), document build-time download + GHOSTTY_RELEASE_DIR (R4-006).
- T2 — pane: `v_resizable` split under the toolbar, `TabBar` with closable tabs, `AppView::open_ssh/open_btop` open tabs; remove Terminal.app osascript path; README/About shortcut copy.
- T3 — functional check in the running app (open ssh + btop tabs, type, resize, close), lint, tests, docs.

## Log

- **L1** (user, verbatim): "When we are looking at a machine, we get an SSH and BTOP buttons that open an external terminal. I dont want an external terminal, I want an embeded terminal, in a pane below, with a horizontal splitter, and multiple tabs if we open more than one terminal.  Make the ternimal using libghostty"
- **L2** (evidence): explorer — Rust bindings: `libghostty-vt` 0.2.2 (needs Zig 0.17, not installed) and `ghostty-vt` 0.9.0+ghostty-vt.1.0.1 (gpui-cn; downloads official prebuilt XCFramework, sha256-checked). gpui-component 0.13 has `v_resizable`/`ResizableState` and `TabBar`/`Tab` (no built-in close; dock pattern uses an `IconName::Close` suffix button). gpui-cn has a reference gpui terminal on gpui-kit 0.8.1 (not usable as a dependency). Shortcuts use context `AppView && !Input`.
- **L3** (user decisions): binding = "ghostty-vt crate (prebuilt, no Zig)"; pane scope = "Below the main area in every view".
- **L4** (evidence): spike `cargo build -p thm-app` with `ghostty-vt = "0.9"` + `portable-pty = "0.9"` succeeds in 43 s (prebuilt libghostty-vt 1.0.1 downloaded and linked, no Zig). Reference implementation for porting: gpui-cn 0.9.0 `src/terminal/` (Apache-2.0), unpacked at `/tmp/thm-ref/gpui-cn`.
- **L5** (evidence): T1 worker — `terminal` module (terminal.rs, emulator.rs, input.rs, pty.rs), key contexts `AppView && !Input && !Terminal` / Escape `AppView && !Terminal`, Tab passthrough in `Terminal`. `cargo test -p thm-app` 88 passed; clippy clean. Deferred: selection/copy, mouse reporting, Option-as-Alt, IME preedit drawing. Not yet exercised live (T3).
- **L6** (evidence): native review lineage review-f0523724f7eecac1 on 4015051..fb3b105 (risk, resilience, reliability) approved and acknowledged; 11 advisories → T1b. Slice boundary: fb3b105 alone (1359 authored lines; port of a terminal widget, own slice because of risk item 5).
- **L7** (evidence): T2 worker — `terminal_pane.rs` (Tabs model + TerminalPane), v_resizable split (280 px default, 120 px min), closable tabs labelled `<display host> ssh|btop` (privacy-aware, program titles not shown), Cmd-W closes the selected tab, Terminal.app osascript path removed, README/help copy updated. 92 tests, clippy clean. Not yet exercised live (T3).
