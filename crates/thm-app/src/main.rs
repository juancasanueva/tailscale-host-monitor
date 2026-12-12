//! Tailscale Host Monitor — a regular macOS window app (Dock icon, app menu),
//! not a menu bar extra.

mod app_view;
mod format;
mod keys;
mod privacy;
mod queue;
mod scheduler;
mod sidebar;
mod state;
mod system;
mod terminal;
mod terminal_pane;
mod theme;
mod toolbar;
mod views;

use gpui::*;

use crate::app_view::AppView;

pub const APP_NAME: &str = "Tailscale Host Monitor";

actions!(thm, [Quit, Hide, HideOthers, ShowAll, Minimize]);

fn set_app_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: APP_NAME.into(),
            items: vec![
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(format!("Hide {APP_NAME}"), Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action(format!("Quit {APP_NAME}"), Quit),
            ],
        },
        Menu { name: "Window".into(), items: vec![MenuItem::action("Minimize", Minimize)] },
    ]);
}

/// Quit after killing any SSH fetch or tailscale scan still running and
/// hanging up every terminal tab's `ssh`, so no child outlives the app.
fn quit(cx: &mut App) {
    kill_children();
    cx.quit();
}

fn kill_children() {
    thm_core::runner::kill_all_in_flight();
    terminal::kill_all();
}

fn main() {
    Application::new().with_assets(thm_ui::Assets).run(|cx: &mut App| {
        thm_ui::init(cx);
        theme::apply(cx);

        cx.on_action(|_: &Quit, cx: &mut App| quit(cx));
        cx.on_action(|_: &Hide, cx: &mut App| cx.hide());
        cx.on_action(|_: &HideOthers, cx: &mut App| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx: &mut App| cx.unhide_other_apps());
        cx.on_action(|_: &Minimize, cx: &mut App| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.minimize_window());
            }
        });
        // Bind before set_menus so the menu shows the shortcuts.
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
        cx.bind_keys(keys::bindings());
        set_app_menus(cx);

        // Dock / system quit paths that bypass the Quit action.
        cx.on_app_quit(|_| {
            kill_children();
            async {}
        })
        .detach();

        // A single-window app: closing the window quits.
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                quit(cx);
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(1280.), px(820.)), cx)),
            window_min_size: Some(size(px(960.), px(640.))),
            // Transparent title bar: the sidebar header and toolbar draw the
            // chrome (artboard 01). AppKit still drags the window from the
            // native titlebar strip at the top of both (see
            // `AppView::drag_region`).
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(18.), px(19.))),
            }),
            kind: WindowKind::Normal,
            ..Default::default()
        };
        if let Err(error) = cx.open_window(options, |window, cx| cx.new(|cx| AppView::new(window, cx))) {
            eprintln!("{APP_NAME}: could not open the window: {error:#}");
            quit(cx);
            return;
        }
        cx.activate(true);
    });
}
