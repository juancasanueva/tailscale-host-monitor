//! Drawing and small controls of the Host cockpit: the 270° arc gauge and
//! sparklines (`canvas` + `PathBuilder`, polylines only), mute toggles and
//! runtime pills (thm-ui `Button`), and text helpers.

use thm_ui::{Button, ButtonCustomVariant, truncated};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use lyon::tessellation::{LineCap, LineJoin};
use thm_core::health::Level;

use crate::theme::{self, ControlSize as _, h_row};

/// Monospace family used for numbers, names and paths (artboard `--mono`).
pub const MONO: &str = "Menlo";

/// Gauge start angle (screen coordinates, y down): bottom-left.
const GAUGE_START: f32 = 0.75 * std::f32::consts::PI;
/// Gauge sweep: three quarters of a turn, open at the bottom.
const GAUGE_SWEEP: f32 = 1.5 * std::f32::consts::PI;

fn arc_points(center: Point<Pixels>, radius: f32, from: f32, sweep: f32) -> Vec<Point<Pixels>> {
    let steps = ((sweep / GAUGE_SWEEP) * 48.0).ceil().max(2.0) as usize;
    (0..=steps)
        .map(|i| {
            let a = from + sweep * i as f32 / steps as f32;
            point(center.x + px(radius * a.cos()), center.y + px(radius * a.sin()))
        })
        .collect()
}

fn stroke_polyline(points: &[Point<Pixels>], width: f32, dash: Option<[f32; 2]>, color: Hsla, window: &mut Window) {
    stroke_polyline_cap(points, width, dash, LineCap::Butt, color, window);
}

fn stroke_polyline_cap(
    points: &[Point<Pixels>],
    width: f32,
    dash: Option<[f32; 2]>,
    cap: LineCap,
    color: Hsla,
    window: &mut Window,
) {
    let Some((first, rest)) = points.split_first() else { return };
    // gpui's `StrokeOptions` is lyon's: caps go through its builder.
    let options = StrokeOptions::default().with_line_width(width).with_line_cap(cap).with_line_join(LineJoin::Round);
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    if let Some([on, off]) = dash {
        path = path.dash_array(&[px(on), px(off)]);
    }
    path.move_to(*first);
    for p in rest {
        path.line_to(*p);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Artboard `ring`: a 270° track with the value arc in the status colour,
/// and the big number plus a caption in the middle.
pub fn gauge(frac: Option<f64>, level: Level, value: String, caption: &'static str) -> Div {
    const SIZE: f32 = 84.;
    const STROKE: f32 = 8.;
    let color = theme::status_color(level);
    let frac = frac.filter(|f| f.is_finite()).map(|f| f.clamp(0.0, 1.0) as f32);
    let arc = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let size = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
            let center = point(bounds.origin.x + px(size / 2.), bounds.origin.y + px(size / 2.));
            let radius = (size - STROKE) / 2.;
            let track = arc_points(center, radius, GAUGE_START, GAUGE_SWEEP);
            stroke_polyline_cap(&track, STROKE, None, LineCap::Round, theme::S3, window);
            if let Some(f) = frac.filter(|f| *f > 0.0) {
                let value = arc_points(center, radius, GAUGE_START, GAUGE_SWEEP * f);
                stroke_polyline_cap(&value, STROKE, None, LineCap::Round, color, window);
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .flex_none()
        .size(px(SIZE))
        .child(arc)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).line_height(px(22.)).child(value))
                .child(div().text_size(px(9.5)).text_color(theme::TX3).child(caption.to_uppercase())),
        )
}

/// Sparkline series: values, colour, dashed stroke, filled area.
pub struct Series {
    pub values: Vec<f64>,
    pub color: Hsla,
    pub dashed: bool,
    pub area: bool,
}

/// Artboard `spark` / `spark2`: polylines over the last samples, scaled to
/// `max` (or 1.2 × the largest sample). Fewer than two samples draws a
/// dashed baseline and a caption instead.
pub fn sparkline(series: Vec<Series>, max: Option<f64>, height: f32) -> Div {
    let enough = series.iter().any(|s| s.values.len() >= 2);
    let peak = series.iter().flat_map(|s| s.values.iter().copied()).filter(|v| v.is_finite()).fold(0.0, f64::max);
    let max = max.unwrap_or(peak * 1.2);
    let max = if max > 0.0 { max } else { 1.0 };
    let body = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let o = bounds.origin;
            if !enough {
                let base = [point(o.x, o.y + px(h - 1.5)), point(o.x + px(w), o.y + px(h - 1.5))];
                stroke_polyline(&base, 1., Some([3., 3.]), theme::BD2, window);
                return;
            }
            for s in &series {
                if s.values.len() < 2 {
                    continue;
                }
                let step = w / (s.values.len() - 1) as f32;
                let pts: Vec<Point<Pixels>> = s
                    .values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let v = if v.is_finite() { (*v / max).clamp(0.0, 1.0) as f32 } else { 0.0 };
                        point(o.x + px(i as f32 * step), o.y + px(h - 1.5 - v * (h - 4.)))
                    })
                    .collect();
                if s.area {
                    let mut fill = PathBuilder::fill();
                    let mut poly = vec![point(o.x, o.y + px(h))];
                    poly.extend(pts.iter().copied());
                    poly.push(point(o.x + px(w), o.y + px(h)));
                    fill.add_polygon(&poly, true);
                    if let Ok(path) = fill.build() {
                        window.paint_path(path, s.color.opacity(0.10));
                    }
                }
                stroke_polyline(&pts, 1.6, s.dashed.then_some([4., 3.]), s.color, window);
            }
        },
    )
    .size_full();
    div().w_full().h(px(height)).child(body)
}

/// Axis captions under a sparkline: `left` and `right` text.
pub fn axis(left: impl IntoElement, right: impl IntoElement) -> Div {
    h_row().justify_between().mt(px(3.)).text_size(px(10.5)).text_color(theme::TX3).child(left).child(right)
}

/// Legend entry for a series (`in` / `out`).
pub fn legend_item(color: Hsla, dashed: bool, label: &'static str) -> Div {
    let line = div().w(px(16.)).h(px(2.)).child(
        canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let y = b.origin.y + px(1.);
                let pts = [point(b.origin.x, y), point(b.origin.x + b.size.width, y)];
                stroke_polyline(&pts, 2., dashed.then_some([4., 3.]), color, window);
            },
        )
        .size_full(),
    );
    h_row().gap(px(5.)).child(line).child(label)
}

/// Panel heading (artboard `.panel h2`): title, extra children, and a
/// right-aligned meta caption.
pub fn heading(title: impl IntoElement) -> Div {
    h_row().gap(px(8.)).mb(px(8.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(title)
}

/// Right-aligned meta caption for a [`heading`].
///
/// It grows into the free space and right-aligns its content instead of
/// using `ml_auto`: Taffy 0.9 (gpui 0.2.2) drops every `gap` of a row that
/// has an auto margin, so a "Muted" chip would touch the title.
pub fn meta(text: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_1()
        .justify_end()
        .text_size(px(theme::TEXT_SMALL))
        .font_weight(FontWeight::NORMAL)
        .text_color(theme::TX3)
        .child(text)
}

/// Inline meta caption (no auto margin).
pub fn meta_inline(text: impl IntoElement) -> Div {
    div().text_size(px(theme::TEXT_SMALL)).font_weight(FontWeight::NORMAL).text_color(theme::TX3).child(text)
}

/// Key/value pair (artboard `.kv dt` / `dd`).
pub fn kv(label: impl Into<SharedString>, value: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        // One line: gpui 0.2.2 caches a wrapped label's height from an early
        // narrow layout probe, which made the vitals cards hundreds of px tall.
        .child(div().text_size(px(11.)).text_color(theme::TX3).whitespace_nowrap().child(label.into()))
        .child(h_row().gap(px(6.)).min_w_0().child(value))
}

/// Monospace text.
pub fn mono(text: impl Into<SharedString>) -> Div {
    div().font_family(MONO).overflow_hidden().child(truncated(text.into()))
}

/// `—` placeholder for a missing value.
pub fn na() -> Div {
    div().text_color(theme::TX3).child("—")
}

/// Threshold caption (artboard `.thr`).
pub fn thr(text: impl Into<SharedString>) -> Div {
    div().flex_none().text_size(px(11.)).text_color(theme::TX3).whitespace_nowrap().child(text.into())
}

/// Artboard `.mute` toggle: `MUTE` / pressed `MUTED`. Muting keeps the
/// numbers and colours; only alerts and roll-ups ignore the item.
pub fn mute_toggle(id: impl Into<ElementId>, muted: bool, cx: &App) -> Button {
    let variant = if muted {
        ButtonCustomVariant::new(cx).color(theme::S3).foreground(theme::TX).hover(theme::S3).active(theme::S2)
    } else {
        ButtonCustomVariant::new(cx)
            .color(transparent_black())
            .foreground(theme::TX3)
            .hover(theme::S2)
            .hover_foreground(theme::TX)
            .active(theme::S3)
    };
    Button::new(id)
        .small()
        .control_sm()
        .custom(variant)
        .selected(muted)
        .text_size(px(10.5))
        .border_1()
        .border_color(if muted { theme::BD2 } else { theme::BD })
        .when(muted, |b| b.border_dashed())
        .w(px(62.))
        .label(if muted { "MUTED" } else { "MUTE" })
        .tooltip(if muted { "Muted: kept visible, excluded from alerts" } else { "Mute this alert" })
}

/// Runtime filter pill (artboard `.pill`), pressed when `active`.
pub fn pill(id: impl Into<ElementId>, label: &str, count: usize, active: bool, cx: &App) -> Button {
    let variant = if active {
        ButtonCustomVariant::new(cx)
            .color(theme::ACC_BG)
            .foreground(theme::PRESSED_TX)
            .hover(theme::ACC_BG)
            .active(theme::ACC_BD)
    } else {
        ButtonCustomVariant::new(cx)
            .color(transparent_black())
            .foreground(theme::TX2)
            .hover(theme::S2)
            .hover_foreground(theme::TX)
            .active(theme::S3)
    };
    Button::new(id)
        .small()
        .control_sm()
        .custom(variant)
        .selected(active)
        .rounded(px(12.))
        .border_1()
        .border_color(if active { theme::ACC_BD } else { theme::BD })
        .label(SharedString::from(format!("{label}  {count}")))
}

/// Status word coloured by level, always next to a glyph (never colour only).
pub fn status_text(level: Level, text: impl Into<SharedString>) -> Div {
    h_row()
        .gap(px(5.))
        .min_w_0()
        .child(theme::glyph(level, 11.))
        .child(div().overflow_hidden().text_color(level_text_color(level)).child(truncated(text.into())))
}

/// Text colour for a value at `level`: pass reads as normal text.
pub fn level_text_color(level: Level) -> Hsla {
    if level == Level::Pass { theme::TX } else { theme::status_color(level) }
}
