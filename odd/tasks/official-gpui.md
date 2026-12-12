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
| T0 | S1–S4 | explore | in progress | |

## Log

- **L1** (user, verbatim): "This app is build using GPUI-KIt, but I actually wanted to use GPUI https://github.com/zed-industries/gpui  . I thought it was the same thing but its not. Redo it with GPUI"
- **L2** (user decisions): approach "Official gpui, no gpui-kit (Recommended)"; version "crates.io gpui 0.2.2 (Recommended)".
- **L3** (evidence): gpui-kit 0.13 = Longbridge component library (repository longbridge/gpui-kit) over `gpui-pre` 0.3.16 ("Zed's GPU-accelerated UI framework (gpui-pre snapshot of zed@344bcda)"). thm-app: 18 files import gpui_kit (component modules: button ×9, tooltip ×5, scroll ×3, switch ×2, progress ×2, tab, skeleton, notification, input; plus FluentBuilder, actions, Keystroke/Modifiers, open_window, init, block_on, assets), ~10.3k LOC. AtticTree uses `gpui = { version = "0.2.2", default-features = false, features = ["font-kit", "runtime_shaders"] }`.
