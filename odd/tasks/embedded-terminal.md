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
| T1b | S4 S5 | worker | done (104 tests, clippy clean) | see L10 |
| T1c | S5 | worker | done (109 tests, clippy clean) | see L13 |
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
- **L8** (evidence): independent verifier on fb3b105 — S4 met, S5 met (keymap level), no blockers. Warnings → T1b: THIRD_PARTY_NOTICES lacks Ghostty's MIT text and the statically linked simdutf/Highway/Wuffs notices; ssh kill runs on the UI thread (~55 ms); exit code race; first release build downloads the XCFramework (offline: `GHOSTTY_RELEASE_DIR`). Suggested regression tests: nested-terminal key resolution, host-guard edge cases, CPR reply/OSC 52 silence.
- **L9** (evidence, T3 live): debug app on omarchy-beelink — SSH button opens tab `omarchy-beelink · ssh`, remote prompt `~ ❯` renders, 280 px pane with divider. Typing `ls --color=always /etc | head -30⏎` via synthetic key events produced `aa aaaaaaaaaaaaa aaaa a aaaa aaaa` and no Enter: every non-space key encoded as `a` (synthetic events carry keycode 0 → gpui key "a" with key_char = the real character). Terminal text is flush against the pane's left edge (no padding).
- **L10** (evidence): T1b worker — `input::route()` (Encode named keys/ctrl chords, Text via platform input handler, Ignore Cmd), 128 KiB output batches with yield, kill+reap on a waiter thread, real exit status, kept screen on snapshot error, resize ordering, Cmd-chord contexts restored, Ghostty/simdutf/Highway/Wuffs notices, README offline-build note, 8/4 px padding, `kill_all` on quit. 104 tests, clippy clean.
- **L11** (evidence, T3 live #2): typed text now arrives with correct characters (`ls --color=always /etc | head -12`, `echo hi`) and padding shows. Synthetic `type` is delivered asynchronously over seconds while a synthetic `key enter` lands immediately, so Enter executed after the first character (`bash: command not found: l`) — ordering artifact of the tool. Defect candidate: synthetic `ctrl+u` alone (no other input pending) did not clear the readline line after 4 s.
- **L12** (evidence): native review lineage review-317d77a11aa6ae07 on fb3b105..7e1f4fa (escalated item 4: kill/reap threads + LIVE registry; lenses resilience, readability, reliability) approved and acknowledged. 11 advisories, follow-ups: R2-001 store Kind on Session; R2-002 close-focus handoff naming; R2-003 stale `context_for` doc; R2-004 title-event comment; R2-005/R3-ctrl-chord-fallback ctrl key choice (→ T1c); R2-006 test-helper doc; R3-close-focus-untested; R3-kill-on-close-unproved (needs live close check); R3-pid-reuse-window (unregister before final reap); R4-001 waiter polls every 50 ms (blocking wait instead). Slice boundary: b0c6ea1 + 7e1f4fa as one review slice.
- **L13** (evidence): T1c worker — gpui-pre-macos `parse_keystroke` (events.rs:440-487) names a Ctrl chord's key from the hardware keycode via the current layout and never sets `key_char`; so a synthetic ctrl chord sent with keycode 0 arrives as Ctrl-A (moves the cursor home — matches "no visible change" in L11). Real keyboards report the layout key. `ctrl_char` helper (R2-005), tests modelling the exact macOS keystroke shape, byte table for ctrl-a..z and `[ \ ]`. 109 tests, clippy clean. Live `cat -v` proof pending (tool click did not open the tab; retry after the verifier finishes).
