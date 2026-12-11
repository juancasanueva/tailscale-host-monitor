# gpui-kit 0.13 API cheat sheet (explorer, 2026-12-11; GH main == 0.13.0, pins gpui-pre =0.3.16)

Source: ~/.cargo/registry/src/index.crates.io-*/gpui-kit-0.13.0 ; GitHub longbridge/gpui-kit (crates/component/src, examples/system_monitor).

## Entry
```rust
extern crate gpui_kit as gpui;   // lets derive/macro output resolve
use gpui_kit::*;                 // gpui re-exports (Window, Context, div, px, size, …)
use gpui_kit::component::{ActiveTheme, Sizable, Theme, ThemeMode, h_flex, v_flex, button::{Button, ButtonVariants}};
use gpui_kit::prelude::FluentBuilder as _;
actions!(thm, [Quit, Refresh]);
fn main() {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1100.), px(760.)), cx)),
            titlebar: Some(TitlebarOptions { title: Some("Tailscale Host Monitor".into()), ..Default::default() }),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |window, cx| {   // mounts Root itself
            Theme::change(ThemeMode::Dark, Some(window), cx);
            cx.new(|cx| AppView::new(window, cx))
        }).detach_and_log_err(cx);
    });
}
```
Custom titlebar: `..TitleBar::window_options()` + render `TitleBar::new().child(..)`.

## Async
```rust
self._poll = cx.spawn(async move |this, cx| {   // WeakEntity<Self>, &mut AsyncApp
    loop {
        cx.background_executor().timer(Duration::from_secs(30)).await;
        let out = cx.background_spawn(async move { blocking_work() }).await;
        if this.update(cx, |s, cx| { s.apply(out); cx.notify(); }).is_err() { break; }
    }
}); // keep Task in a field or .detach()
```
`cx.spawn_in(window, async move |this, cx| this.update_in(cx, |s, window, cx| ..))`.

## Components (gpui_kit::component::…)
- Button: `Button::new(id).label(..).icon(IconName::X).tooltip("..").on_click(cx.listener(|this,_,_,cx| ..))`; ButtonVariants `.primary() .secondary() .ghost() .danger() .warning() .success() .info() .link() .text() .outline()`; `.loading(b) .toggled(b) .compact()`; Sizable `.xsmall() .small() .large()`.
- TabBar: `TabBar::new("tabs").segmented()` (`.underline() .pill() .outline()`), `.selected_index(ix).on_click(cx.listener(|this, ix: &usize, w, cx| ..)).child(Tab::new().label("Fleet"))`.
- Input: `cx.new(|cx| InputState::new(window, cx).placeholder("Filter…"))`; `Input::new(&s).small().cleanable(true).prefix(..)`; `cx.subscribe(&s, |this, input, ev: &InputEvent, cx| ..)` with `InputEvent::{Change, PressEnter{..}, Focus, Blur}`; `input.read(cx).value()`; `set_value(v, window, cx)`.
- Table: `table::{DataTable, TableState, TableDelegate, Column, ColumnSort, TableEvent}`. Delegate: `columns_count(&self,&App)`, `rows_count(&self,&App)`, `column(&self, col, &App) -> Column`, `render_td(&mut self,row,col,&mut Window,&mut Context<TableState<Self>>) -> impl IntoElement`; optional `perform_sort`, `render_tr`, `render_empty`, `context_menu`. `Column::new("cpu","CPU").width(80.).sortable().text_right()`. `cx.new(|cx| TableState::new(d, window, cx))`; `DataTable::new(&state).stripe(true).small()`; `TableEvent::DoubleClickedCell(row,col)`.
- Tag: `tag::Tag::success()/warning()/danger()/info()/secondary()/custom(color, fg, border)` `.outline() .rounded_full() .small()` `.child("TEXT")`. Badge: `badge::Badge::new().count(n).dot().color(..)`.
- Progress: `progress::Progress::new("id").value(0..=100f32).color(..)`; `ProgressCircle::new(id).value(..).color(..)`.
- Tooltip: `.tooltip(move |w,cx| Tooltip::new(text.clone()).build(w,cx))` on id'd elements; Button/Switch `.tooltip("str")`.
- Switch: `switch::Switch::new(id).checked(b).label(..).on_click(|checked:&bool, w, cx| ..)`; Checkbox similar.
- Scroll: `div().id("x").overflow_y_scroll()`; with bar `use component::scroll::ScrollableElement;` `.overflow_y_scrollbar()`.
- Notifications: `use component::WindowExt; window.push_notification(Notification::warning("msg").title("..").autohide(true), cx)`; `.system()` / `.in_app_and_system()` deliver macOS system notifications.
- Theme: `cx.theme().{background, foreground, muted, muted_foreground, border, primary, secondary, accent, success, warning, danger, info, red, green, blue, yellow, chart_1..5, tab_bar, title_bar}`; `Theme::change(ThemeMode::Dark, Some(window), cx)`; `cx.theme().is_dark()`.

## Actions & focus
`actions!(ns,[A])`; `cx.bind_keys([KeyBinding::new("cmd-r", Refresh, Some("AppView"))])` + `.key_context("AppView")` + `.on_action(cx.listener(|this, _: &Refresh, window, cx| ..))`. Needs `focus_handle` + `.track_focus(&self.focus_handle)` + focus on start + `impl Focusable`.

## Custom drawing / charts
```rust
canvas(|_b,_w,_cx| (), move |bounds: Bounds<Pixels>, _, window, _cx| {
    let mut p = PathBuilder::stroke(px(1.5)); // PathBuilder::fill()
    p.move_to(point(x,y)); p.line_to(point(x2,y2));
    if let Ok(path) = p.build() { window.paint_path(path, color); }
}).absolute().inset_0()
```
Arcs: draw as polylines (arc_to signature unverified). Charts: `chart::LineChart::new(vec).x(|d|..).y(|d|..).stroke(color).linear().x_axis(false).y_axis(false).grid(false)`; AreaChart in examples/system_monitor.

## Build
Rust ≥ 1.100, edition 2024. gpui-kit enables runtime_shaders (no Metal toolchain needed — unverified). Suggested:
```toml
[profile.dev.package]
gpui-pre = { opt-level = 3 }
gpui-component = { opt-level = 3 }
taffy = { opt-level = 3 }
```
