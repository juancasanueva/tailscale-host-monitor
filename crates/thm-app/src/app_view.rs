//! Root view: owns [`AppState`], the scheduler tasks and the view modules,
//! renders the shell (sidebar, toolbar, main pane) and exposes the command
//! API the views call from their listeners.

use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{ResizableState, resizable_panel, v_resizable};
use gpui_kit::*;
use thm_core::config::AppConfig;

use crate::keys::{self, Command};
use crate::scheduler::{is_due, SaveState};
use crate::state::{AppState, View};
use crate::system;
use crate::terminal_pane::{self, FocusAfterClose, Kind, TerminalPane};
use crate::theme;
use crate::views::Views;
use crate::{sidebar, toolbar};

pub struct AppView {
    focus_handle: FocusHandle,
    pub state: AppState,
    pub views: Views,
    /// Terminal sessions shown as tabs below the main area (S2, S3).
    pub(crate) terminals: TerminalPane,
    /// Content / terminal split; kept while the pane is hidden so the
    /// divider position survives closing the last tab.
    split: Entity<ResizableState>,
    /// A press on a drag region armed a window move (see [`AppView::drag_region`]).
    drag_armed: bool,
    pub(crate) config_save: SaveState,
    pub(crate) fetch_task: Option<Task<()>>,
    pub(crate) tailnet_task: Option<Task<()>>,
    pub(crate) cache_task: Option<Task<()>>,
    pub(crate) config_task: Option<Task<()>>,
    _scheduler: Option<Task<()>>,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut view = Self {
            focus_handle,
            state: AppState::load(),
            views: Views::new(window, cx),
            terminals: TerminalPane::default(),
            split: cx.new(|_| ResizableState::default()),
            drag_armed: false,
            config_save: SaveState::default(),
            fetch_task: None,
            tailnet_task: None,
            cache_task: None,
            config_task: None,
            _scheduler: None,
        };
        view._scheduler = Some(view.start_scheduler(cx));
        view
    }

    // ---- commands (views call these from listeners) ----

    /// Show a main-pane view.
    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.state.view = view;
        cx.notify();
    }

    /// Apply `edit` to the config, persist it, and re-render.
    pub fn update_config<R>(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut AppConfig) -> R) -> R {
        let result = edit(&mut self.state.config);
        self.save_config(cx);
        cx.notify();
        result
    }

    /// Select a monitored host and show the Host view; fetches it first
    /// when its data is older than the host cadence.
    pub fn select_host(&mut self, target: &str, cx: &mut Context<Self>) {
        if !self.state.is_monitored(target) {
            return;
        }
        if self.state.config.active_host != target {
            let target = target.to_owned();
            self.update_config(cx, |c| c.active_host = target);
        }
        self.state.view = View::Host;
        let every = std::time::Duration::from_secs(self.state.config.host_scan_secs);
        let fresh = !is_due(self.state.fetched_at.get(target).copied(), std::time::Instant::now(), every);
        if self.state.sweep.done && self.state.can_fetch(target) && !fresh {
            let in_flight = self.state.in_flight.clone();
            self.state.queue.push_front(target, in_flight.as_deref());
            self.pump(cx);
        }
        cx.notify();
    }

    /// Refresh one host over SSH (front of the queue) and rescan the tailnet.
    pub fn refresh_host(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.state.display_host(target);
        self.scan_tailnet(cx);
        if self.state.can_fetch(target) {
            let in_flight = self.state.in_flight.clone();
            self.state.queue.push_front(target, in_flight.as_deref());
            self.pump(cx);
            self.announce(format!("Refreshing {name} over SSH…"), window, cx);
        } else if self.state.device_for(target).is_some_and(|d| !d.supports_metrics) {
            self.announce(format!("{name}: Tailscale status refreshed (no SSH vitals)"), window, cx);
        } else {
            let why = if self.state.is_stale(target) { "not on tailnet" } else { "offline" };
            self.announce(format!("{name}: cannot refresh — {why}"), window, cx);
        }
        cx.notify();
    }

    /// Refresh every fetchable monitored host and rescan the tailnet.
    pub fn refresh_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scan_tailnet(cx);
        let hosts = self.state.fetchable_hosts();
        let in_flight = self.state.in_flight.clone();
        for host in &hosts {
            self.state.queue.push_back(host, in_flight.as_deref());
        }
        self.state.last_all_hosts = Some(std::time::Instant::now());
        self.pump(cx);
        let plural = if hosts.len() == 1 { "" } else { "s" };
        self.announce(format!("Refreshing {} online Linux host{plural} · one SSH fetch at a time", hosts.len()), window, cx);
        cx.notify();
    }

    /// Run `tailscale status --json` now.
    pub fn rescan_tailnet(&mut self, cx: &mut Context<Self>) {
        self.scan_tailnet(cx);
        cx.notify();
    }

    /// Open `ssh -t -- <host>` in a new terminal tab (online hosts only).
    pub fn open_ssh(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.state.display_host(target);
        if !self.state.can_ssh(target) {
            let why = if self.state.is_stale(target) { "not on the tailnet" } else { "offline" };
            return self.announce(format!("SSH unavailable — {name} is {why}"), window, cx);
        }
        self.open_terminal(target, Kind::Ssh, format!("Opening ssh -t -- {name}"), window, cx);
    }

    /// Open a terminal tab running btop › htop › top (online Linux hosts only).
    pub fn open_btop(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.state.display_host(target);
        if !self.state.can_btop(target) {
            let why = match self.state.device_for(target) {
                Some(d) if !d.supports_metrics => format!("is {}", d.kind),
                _ => "is offline".to_owned(),
            };
            return self.announce(format!("btop needs an online Linux host — {name} {why}"), window, cx);
        }
        self.open_terminal(target, Kind::Btop, format!("Opening btop on {name}"), window, cx);
    }

    fn open_terminal(&mut self, target: &str, kind: Kind, opening: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.terminals.open(target, kind, window, cx) {
            Ok(()) => self.announce(opening, window, cx),
            Err(error) => self.announce(error, window, cx),
        }
    }

    /// Close terminal tab `ix` (kills its session). Focus follows
    /// [`terminal_pane::focus_after_close`]: closing the last tab hides the
    /// pane and gives focus back to the shell when it was in the pane (or
    /// nowhere, as when the closed session's element just vanished).
    pub fn close_terminal_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.close(ix, window, cx) == FocusAfterClose::Shell {
            self.focus_shell(window, cx);
        }
        // `notify` wakes the frame source only when the window was clean
        // (gpui-pre window.rs:185-188); `on_next_frame` always wakes it
        // (window.rs:3302-3307), so the strip and pane repaint right away.
        let this = cx.entity_id();
        window.on_next_frame(move |_, cx| cx.notify(this));
    }

    /// Toggle privacy mode (persisted as `privacyMode`).
    pub fn toggle_privacy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.update_config(cx, |c| {
            c.privacy_mode = !c.privacy_mode;
            c.privacy_mode
        });
        let msg = if on { "Privacy mode on — names, IPs, mounts and workloads masked" } else { "Privacy mode off" };
        self.announce(msg, window, cx);
    }

    /// Open config.json in the default editor (created with defaults first).
    pub fn open_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.state.config_path.clone() else {
            return self.announce("No config path (HOME is not set)", window, cx);
        };
        if !path.exists()
            && let Err(error) = self.state.config.save(&path)
        {
            return self.announce(format!("Could not create the config: {error}"), window, cx);
        }
        match system::open_in_editor(&path) {
            Ok(()) => self.announce("Opening config.json in your default editor", window, cx),
            Err(error) => self.announce(error, window, cx),
        }
    }

    #[allow(dead_code, reason = "view API, called by T6–T9 views")]
    /// Start or stop monitoring a tailnet target (a device `ssh_host`).
    pub fn toggle_monitored(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.state.display_host(target);
        if self.state.is_monitored(target) {
            self.remove_target(target, cx);
            return self.announce(format!("Stopped monitoring {name}"), window, cx);
        }
        let added = target.to_owned();
        self.update_config(cx, |c| {
            c.monitored_hosts.push(added.clone());
            if c.active_host.is_empty() {
                c.active_host = added;
            }
        });
        if self.state.sweep.done && self.state.can_fetch(target) {
            let in_flight = self.state.in_flight.clone();
            self.state.queue.push_back(target, in_flight.as_deref());
            self.pump(cx);
        }
        self.announce(format!("Monitoring {name}"), window, cx);
    }

    #[allow(dead_code, reason = "view API, called by T6–T9 views")]
    /// Remove a monitored target (also stale "not on tailnet" ones) and its data.
    pub fn remove_target(&mut self, target: &str, cx: &mut Context<Self>) {
        let removed = target.to_owned();
        self.update_config(cx, |c| {
            c.monitored_hosts.retain(|h| *h != removed);
            if c.active_host == removed {
                c.active_host = c.monitored_hosts.first().cloned().unwrap_or_default();
            }
        });
        self.state.prune_unmonitored(std::time::Instant::now());
        self.state.snapshots.remove(target);
        self.state.previous.remove(target);
        self.state.history.remove(target);
        self.schedule_cache_save(cx);
    }

    #[allow(dead_code, reason = "view API, called by T6–T9 views")]
    /// Mute or unmute a whole host.
    pub fn toggle_host_mute(&mut self, target: &str, cx: &mut Context<Self>) -> bool {
        let target = target.to_owned();
        self.update_config(cx, |c| c.mutes.toggle_host(&target))
    }

    #[allow(dead_code, reason = "view API, called by T6–T9 views")]
    /// Mute or unmute one alert id on a host; numbers stay visible.
    pub fn toggle_warning_mute(&mut self, target: &str, id: &str, cx: &mut Context<Self>) -> bool {
        let (target, id) = (target.to_owned(), id.to_owned());
        self.update_config(cx, |c| c.mutes.toggle(&target, &id))
    }

    /// Show a short in-app toast (artboard `announce`).
    pub fn announce(&self, message: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(Notification::info(message.into()).autohide(true), cx);
    }

    /// Execute a keyboard command.
    pub fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.state.selected().map(str::to_owned);
        match command {
            Command::SelectHost(index) => {
                if let Some(target) = self.state.monitored().get(index).cloned() {
                    self.select_host(&target, cx);
                }
            }
            Command::PrevView => self.set_view(self.state.view.prev(), cx),
            Command::NextView => self.set_view(self.state.view.next(), cx),
            Command::RefreshSelected => match selected {
                Some(target) => self.refresh_host(&target, window, cx),
                None => self.rescan_tailnet(cx),
            },
            Command::RefreshAll => self.refresh_all(window, cx),
            Command::Ssh => {
                if let Some(target) = selected {
                    self.open_ssh(&target, window, cx);
                }
            }
            Command::Btop => {
                if let Some(target) = selected {
                    self.open_btop(&target, window, cx);
                }
            }
            Command::TogglePrivacy => self.toggle_privacy(window, cx),
            Command::SearchNodes => {
                self.set_view(View::Nodes, cx);
                self.views.nodes.focus_search(window, cx);
            }
            Command::OpenConfig => self.open_config(window, cx),
            Command::BackToHost => {
                let in_input = window.context_stack().iter().any(|c| c.contains("Input"));
                if in_input {
                    // First Escape leaves the text field (artboard: blur).
                    self.focus_shell(window, cx);
                } else {
                    self.set_view(View::Host, cx);
                }
            }
        }
    }

    /// Give keyboard focus back to the shell (after leaving a text input),
    /// so single-key shortcuts work again.
    pub fn focus_shell(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    // ---- window chrome ----

    /// Make `el` a window drag region (transparent title bar): a press that
    /// no control claimed moves the window; a double click zooms/minimizes
    /// per the system setting.
    pub(crate) fn drag_region(el: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, window, _| this.drag_armed = !window.default_prevented()),
        )
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| this.drag_armed = false))
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
            if event.pressed_button != Some(MouseButton::Left) {
                this.drag_armed = false;
            } else if this.drag_armed {
                this.drag_armed = false;
                window.start_window_move();
            }
        }))
        .on_click(|event, window, _| {
            if event.click_count() >= 2 {
                window.titlebar_double_click();
            }
        })
    }
}

/// Initial terminal pane height (the divider moves it).
const TERMINAL_PANE_H: f32 = 280.;
/// Smallest height of the content and terminal panels.
const MIN_PANEL_H: f32 = 120.;

impl Focusable for AppView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Register one listener per shortcut action, each forwarding its [`Command`].
macro_rules! on_commands {
    ($el:expr, $cx:expr, $($action:ident => $command:expr),* $(,)?) => {
        $el$(.on_action($cx.listener(|this: &mut AppView, _: &keys::$action, window, cx| {
            this.run_command($command, window, cx)
        })))*
    };
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar = sidebar::render(self, window, cx);
        let toolbar = toolbar::render(self, window, cx);
        let content = self.views.render(&self.state, window, cx);
        let pane = terminal_pane::render(&self.terminals, &self.state, cx);

        let content = div()
            .id("content")
            .size_full()
            .overflow_y_scrollbar()
            // A click on the page takes focus back from a terminal, so the
            // single-key shortcuts work again (inputs focus themselves first).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if this.terminals.has_focus(window, cx) {
                        this.focus_shell(window, cx);
                    }
                }),
            )
            .child(div().flex().flex_col().gap(px(12.)).pt(px(16.)).px(px(20.)).pb(px(20.)).child(content));
        let body = match pane {
            Some(pane) => v_resizable("main-split")
                .with_state(&self.split)
                .child(resizable_panel().size_range(px(MIN_PANEL_H)..Pixels::MAX).child(content))
                .child(
                    // Fixed: only a divider drag resizes the pane; a container
                    // change (or free space) goes to the content above.
                    resizable_panel()
                        .size(px(TERMINAL_PANE_H))
                        .size_range(px(MIN_PANEL_H)..Pixels::MAX)
                        .fixed()
                        .child(pane),
                )
                .into_any_element(),
            None => content.into_any_element(),
        };

        let root = div()
            .id("app-root")
            .key_context(keys::ROOT_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_row()
            .bg(theme::BG)
            .text_color(theme::TX)
            .text_size(px(theme::TEXT))
            .child(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(toolbar)
                    .child(div().flex_1().min_h_0().child(body)),
            )
            .on_action(cx.listener(|this, _: &keys::CloseTerminalTab, window, cx| {
                if let Some(ix) = this.terminals.selected_index() {
                    this.close_terminal_tab(ix, window, cx);
                }
            }));

        on_commands!(root, cx,
            SelectHost1 => Command::SelectHost(0),
            SelectHost2 => Command::SelectHost(1),
            SelectHost3 => Command::SelectHost(2),
            SelectHost4 => Command::SelectHost(3),
            SelectHost5 => Command::SelectHost(4),
            SelectHost6 => Command::SelectHost(5),
            SelectHost7 => Command::SelectHost(6),
            SelectHost8 => Command::SelectHost(7),
            SelectHost9 => Command::SelectHost(8),
            PrevView => Command::PrevView,
            NextView => Command::NextView,
            RefreshSelected => Command::RefreshSelected,
            RefreshAll => Command::RefreshAll,
            OpenSsh => Command::Ssh,
            OpenBtop => Command::Btop,
            TogglePrivacy => Command::TogglePrivacy,
            SearchNodes => Command::SearchNodes,
            OpenConfig => Command::OpenConfig,
            BackToHost => Command::BackToHost,
        )
    }
}
