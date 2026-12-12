# Official GPUI — replace gpui-kit with Zed's `gpui` crate

Branch `feat/official-gpui`. The UI layer (`crates/thm-app`) moves from gpui-kit 0.13 (Longbridge components on the `gpui-pre` snapshot of Zed's GPUI) to the official `gpui` 0.2.2 crate from crates.io, like AtticTree, with hand-built widgets. `thm-core` is untouched.

## Specs

- **S1** — "This app is build using GPUI-KIt, but I actually wanted to use GPUI https://github.com/zed-industries/gpui . I thought it was the same thing but its not. Redo it with GPUI" → no `gpui-kit`, `gpui-pre`, `gpui-component` or `gpui-base` crate remains in `Cargo.lock`; `thm-app` depends on `gpui = "0.2.2"` (decision L2).
- **S2** — Decision L2: "Official gpui, no gpui-kit (Recommended)" — "hand-build the widgets (buttons, tooltips, switch, progress, tabs, splitter, text input, toasts, scroll, icons) keeping the current look."
- **S3** — Decision L2: "crates.io gpui 0.2.2 (Recommended)" — "Same published release AtticTree uses (with font-kit and runtime_shaders)".
- **S4** — (derived, no regression) every existing feature keeps working: Host/Fleet/Nodes/About views, sidebar, toolbar, shortcuts, privacy mode, notifications/toasts, config, the embedded libghostty terminal pane (tabs, splitter, focus, keys, IME), and the notarized `make release` flow.

## Tasks

| ID | Specs | Route | Status | Commit |
|----|-------|-------|--------|--------|
| T0 | S1–S4 | explore | done | see L4 |
| T1 | S1 S2 S3 | worker | pending | |
| T2 | S1–S4 | worker | pending | |
| T3 | S4 | inline + user | pending | |

- T1 — new crate `crates/thm-ui` on `gpui = { version = "0.2.2", default-features = false, features = ["font-kit", "runtime_shaders"] }`: theme global, SVG icons + `AssetSource`, Button (variants/sizes/icon/selected/disabled/ghost/danger/segment + tooltip helper), Tooltip view, Switch, Progress, Skeleton, TabBar with closable tabs, scroll area with a drawn scrollbar, toast layer with autohide, vertical splitter (fixed bottom panel, min sizes, drag), TextInput (selection, IME, clipboard, clear, prefix/suffix, `Input` key context). API close to gpui-kit's call sites. Unit tests for pure logic; builds alone.
- T2 — port `crates/thm-app` to gpui 0.2.2 + thm-ui; remove gpui-kit/gpui-pre/gpui-component/gpui-base from the lockfile; startup/menus/on_window_closed, keys.rs tests (no kit `Root`/`Resizable`/`TabPanel` contexts), theme (drop `Theme::update`, stroke caps), shell, views, terminal API diffs (`window.focus(&h)`, `ShapedLine::paint`, `block_on`, `on_next_frame` wake-up), window drag via the native titlebar.
- T3 — live check by the user, notarized `make release` build, reviews, merge.

## Log

- **L1** (user, verbatim): "This app is build using GPUI-KIt, but I actually wanted to use GPUI https://github.com/zed-industries/gpui  . I thought it was the same thing but its not. Redo it with GPUI"
- **L2** (user decisions): approach "Official gpui, no gpui-kit (Recommended)"; version "crates.io gpui 0.2.2 (Recommended)".
- **L3** (evidence): gpui-kit 0.13 = Longbridge component library (repository longbridge/gpui-kit) over `gpui-pre` 0.3.16 ("Zed's GPU-accelerated UI framework (gpui-pre snapshot of zed@344bcda)"). thm-app: 18 files import gpui_kit (component modules: button ×9, tooltip ×5, scroll ×3, switch ×2, progress ×2, tab, skeleton, notification, input; plus FluentBuilder, actions, Keystroke/Modifiers, open_window, init, block_on, assets), ~10.3k LOC. AtticTree uses `gpui = { version = "0.2.2", default-features = false, features = ["font-kit", "runtime_shaders"] }`.
- **L4** (evidence): explorer map — hard parts: TextInput (base on gpui 0.2.2 `examples/input.rs`, Apache-2.0), splitter, toasts, tooltips (~45 call sites; G has native `.tooltip(|w,cx| AnyView)`), scrollbar (G draws none), ~15 icons (need SVG + AssetSource). API breaks: `ShapedLine::paint` (no align args), `window.focus(&h)` (no cx, 6 sites), `StrokeOptions` is lyon's (no `line_cap` field; `widgets.rs:35-50`), `cx.open_window` returns `Result`, `on_window_closed(FnMut(&mut App))`, `set_menus(Vec<Menu>)` struct literals, no `block_on`, no `app_owns_titlebar_drag`, `start_window_move` is a no-op on macOS (drag only via native titlebar). AtticTree (MIT, same author) only offers plain div buttons/chips, toast pattern, startup/menu code.
