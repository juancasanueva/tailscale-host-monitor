//! Tailscale Host Monitor — a regular macOS window app (Dock icon, app menu),
//! not a menu bar extra.

// Lets GPUI derive/macro output (`gpui::…` paths) resolve through the Kit.
extern crate gpui_kit as gpui;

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

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use crate::app_view::AppView;

pub const APP_NAME: &str = "Tailscale Host Monitor";

gpui_kit::actions!(thm, [Quit, Hide, HideOthers, ShowAll, Minimize]);

fn set_app_menus(cx: &mut App) {
    cx.set_menus([
        Menu::new(APP_NAME).items([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(format!("Hide {APP_NAME}"), Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {APP_NAME}"), Quit),
        ]),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize)]),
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
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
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
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                quit(cx);
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1280.), px(820.)), cx)),
            window_min_size: Some(size(px(960.), px(640.))),
            // Transparent title bar: the sidebar header and toolbar draw the
            // chrome (artboard 01) and move the window themselves.
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(18.), px(19.))),
            }),
            app_owns_titlebar_drag: true,
            kind: WindowKind::Normal,
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| AppView::new(window, cx)))
            .detach_and_log_err(cx);
        cx.activate(true);
    });
}
