//! Every thm-ui widget in one window: `cargo run -p thm-ui --example gallery`.

use gpui::{
    App, Application, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, Render, SharedString, Subscription,
    Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, size,
};
use thm_ui::{
    ActiveTheme as _, Button, ButtonCustomVariant, ButtonGroup, Icon, IconName, Input, InputEvent, InputState, Progress,
    ScrollableElement as _, Skeleton, SplitState, Switch, Tab, TabBar, Toasts, Tooltip, v_split,
};

actions!(gallery, [Quit]);

struct Gallery {
    focus: FocusHandle,
    search: Entity<InputState>,
    toasts: Entity<Toasts>,
    split: Entity<SplitState>,
    switch_on: bool,
    segment: usize,
    tabs: Vec<SharedString>,
    tab: usize,
    clicks: usize,
    _search_changed: Subscription,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search hostname, DNS name, IP, OS or tag"));
        let _search_changed = cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
            if *event == InputEvent::PressEnter {
                let query = this.search.read(cx).value();
                this.toasts.update(cx, |t, cx| t.push(format!("Searched for “{query}”"), cx));
            }
            cx.notify();
        });
        Self {
            focus: cx.focus_handle(),
            search,
            toasts: cx.new(|_| Toasts::new()),
            split: cx.new(|_| SplitState::new(px(160.)).min_sizes(px(120.), px(80.))),
            switch_on: true,
            segment: 0,
            tabs: vec!["nas · ssh".into(), "pi · btop".into(), "vps · ssh (exited)".into()],
            tab: 0,
            clicks: 0,
            _search_changed,
        }
    }

    fn section(title: &str) -> gpui::Div {
        div().flex().flex_col().gap(px(8.)).child(div().text_size(px(11.)).child(title.to_uppercase()))
    }

    fn row() -> gpui::Div {
        div().flex().flex_row().flex_wrap().items_center().gap(px(8.))
    }
}

impl Focusable for Gallery {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.search.read(cx).value();

        let icons = Self::row().children(
            IconName::ALL.iter().map(|name| Icon::new(*name).size(px(16.)).text_color(theme.muted_foreground)),
        );
        let buttons = Self::row()
            .child(
                Button::new("b-default")
                    .icon(IconName::RefreshCw)
                    .label(format!("Default ({})", self.clicks))
                    .tooltip("Refresh (r)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clicks += 1;
                        cx.notify();
                    })),
            )
            .child(Button::new("b-small").small().icon(IconName::FileText).label("Small"))
            .child(Button::new("b-xsmall").xsmall().label("XSmall"))
            .child(Button::new("b-primary").primary().label("Primary"))
            .child(Button::new("b-ghost").ghost().icon(IconName::Bell).label("Ghost"))
            .child(Button::new("b-danger").small().danger().label("Remove from monitored"))
            .child(Button::new("b-selected").small().icon(IconName::EyeOff).label("Privacy on").selected(true))
            .child(Button::new("b-disabled").icon(IconName::SquareTerminal).label("SSH").disabled(true).tooltip("SSH needs an online host"))
            .child(Button::new("b-loading").icon(IconName::RefreshCw).label("Rescan tailnet").loading(true))
            .child(Button::new("b-icon").ghost().icon(IconName::ChevronUp).tooltip("Move up"))
            .child(
                Button::new("b-custom")
                    .icon(IconName::BellOff)
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(thm_ui::theme::hex(0x2d2412))
                            .foreground(thm_ui::theme::hex(0xf5b94d))
                            .hover(thm_ui::theme::hex(0x65501f)),
                    )
                    .border_color(thm_ui::theme::hex(0x65501f))
                    .tooltip("Unmute host"),
            );
        let segment = ButtonGroup::new("seg")
            .ghost()
            .small()
            .gap(px(2.))
            .children(
                ["Status", "Name", "CPU"]
                    .iter()
                    .enumerate()
                    .map(|(i, label)| Button::new(("seg", i)).label(*label).selected(self.segment == i)),
            )
            .on_click(cx.listener(|this, clicks: &Vec<usize>, _, cx| {
                if let Some(ix) = clicks.first() {
                    this.segment = *ix;
                    cx.notify();
                }
            }));

        let controls = Self::row()
            .child(
                Switch::new("switch")
                    .checked(self.switch_on)
                    .label(if self.switch_on { "On" } else { "Off" })
                    .tooltip("Toggle (P)")
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.switch_on = *on;
                        cx.notify();
                    })),
            )
            .child(Switch::new("switch-small").small().checked(true).color(thm_ui::theme::hex(0x5dd39e)))
            .child(div().w(px(160.)).child(Progress::new("p1").value(64.)))
            .child(div().w(px(160.)).child(Progress::new("p2").xsmall().value(92.).color(theme.danger)))
            .child(Skeleton::new().w(px(120.)).h(px(12.)))
            .child(Skeleton::new().size(px(14.)).rounded(px(7.)))
            .child(
                div()
                    .id("tooltip-target")
                    .px(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .child("Hover me")
                    .tooltip(move |window, cx| Tooltip::new("A native gpui tooltip").build(window, cx)),
            )
            .child(Button::new("toast").small().label("Push toast").on_click(cx.listener(|this, _, _, cx| {
                this.toasts.update(cx, |t, cx| t.push("Refreshing 3 online Linux hosts · one SSH fetch at a time", cx));
            })));

        let input = Input::new(&self.search)
            .prefix(Icon::new(IconName::Search).text_color(theme.subtle_foreground))
            .suffix(div().px(px(6.)).border_1().border_color(theme.control_border).rounded(px(5.)).child("/"))
            .cleanable(true);

        let list = div()
            .id("list")
            .h(px(140.))
            .border_1()
            .border_color(theme.border)
            .overflow_y_scrollbar()
            .child(div().flex().flex_col().children((0..40).map(|i| div().px(px(8.)).py(px(3.)).child(format!("Row {i}")))));

        let tabs = TabBar::new("tabs")
            .small()
            .selected_index(self.tab)
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.tab = *ix;
                cx.notify();
            }))
            .children(self.tabs.iter().enumerate().map(|(ix, label)| {
                Tab::new().label(label.clone()).suffix(
                    Button::new(("close-tab", ix)).icon(IconName::Close).xsmall().ghost().tooltip("Close").on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if ix < this.tabs.len() {
                                this.tabs.remove(ix);
                                this.tab = this.tab.min(this.tabs.len().saturating_sub(1));
                            }
                            cx.notify();
                        }),
                    ),
                )
            }));
        let pane = div()
            .size_full()
            .flex()
            .flex_col()
            .child(tabs)
            .child(div().p(px(10.)).child(self.tabs.get(self.tab).cloned().unwrap_or_else(|| "No tabs".into())));

        let top = div()
            .id("top")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .p(px(20.))
                    .child(Self::section("Icons").child(icons))
                    .child(Self::section("Buttons").child(buttons).child(segment))
                    .child(Self::section("Switch · progress · skeleton · tooltip · toast").child(controls))
                    .child(Self::section(&format!("Input · value “{query}”")).child(input))
                    .child(Self::section("Scroll area").child(list)),
            );

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_size(theme.text_size)
            .child(v_split("split", &self.split, top, pane))
            .child(self.toasts.clone())
    }
}

fn main() {
    Application::new().with_assets(thm_ui::Assets).run(|cx: &mut App| {
        thm_ui::init(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let bounds = Bounds::centered(None, size(px(980.), px(760.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |window, cx| cx.new(|cx| Gallery::new(window, cx)),
        )
        .expect("open the gallery window");
        cx.activate(true);
    });
}
