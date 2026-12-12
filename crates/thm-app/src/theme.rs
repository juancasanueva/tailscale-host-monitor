//! Dark palette and status visuals from the chosen artboard
//! (`design/tailscale-host-monitor/01-source-list.html`, CSS custom
//! properties in `:root`).
//!
//! Status is never colour-only: every status mark pairs a distinct glyph
//! shape (filled circle, triangle, crossed square, dashed ring, barred ring)
//! with a text label.

use gpui_kit::component::Theme;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use thm_core::health::Level;

/// `#rrggbb` → [`Hsla`] at compile time (gpui hue is 0..1).
pub const fn hex(rgb: u32) -> Hsla {
    hexa(rgb, 1.0)
}

/// `#rrggbb` with alpha → [`Hsla`] at compile time.
pub const fn hexa(rgb: u32, a: f32) -> Hsla {
    let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
    let b = (rgb & 0xff) as f32 / 255.0;
    let max = if r > g { if r > b { r } else { b } } else if g > b { g } else { b };
    let min = if r < g { if r < b { r } else { b } } else if g < b { g } else { b };
    let l = (max + min) / 2.0;
    if max == min {
        return Hsla { h: 0.0, s: 0.0, l, a };
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Hsla { h: h / 6.0, s, l, a }
}

// ---- palette (artboard `:root`) ----
/// `--bg` window background.
pub const BG: Hsla = hex(0x111318);
/// `--side` sidebar background.
pub const SIDE: Hsla = hex(0x16191f);
/// `--s1` panel surface.
pub const S1: Hsla = hex(0x1a1e26);
/// `--s2` raised surface (buttons, kbd).
pub const S2: Hsla = hex(0x212631);
/// `--s3` hover / pressed surface, gauge tracks.
pub const S3: Hsla = hex(0x2b313d);
/// `--bd` hairline border.
pub const BD: Hsla = hex(0x2a303b);
/// `--bd2` control border.
pub const BD2: Hsla = hex(0x3b4353);
/// `--tx` primary text.
pub const TX: Hsla = hex(0xe8ebf1);
/// `--tx2` secondary text.
pub const TX2: Hsla = hex(0xb3bbc8);
/// `--tx3` muted text (labels, captions).
pub const TX3: Hsla = hex(0x8f98a8);
/// `--acc` accent (links, selection, rx sparkline).
pub const ACC: Hsla = hex(0x7cb4ff);
/// `--acc-bg` selected row / pressed toggle background.
pub const ACC_BG: Hsla = hex(0x1b2940);
/// `--acc-bd` selected row / pressed toggle border.
pub const ACC_BD: Hsla = hex(0x36578d);
/// `--txc` secondary series colour (tx, memory sparkline, exit chip).
pub const TXC: Hsla = hex(0xc3a6ff);
/// Sidebar row hover.
pub const ROW_HOVER: Hsla = hex(0x1e222a);
/// Text on a selected sidebar row's subtitle.
pub const SEL_SUB: Hsla = hex(0xa7b6cc);
/// Text on a pressed toggle.
pub const PRESSED_TX: Hsla = hex(0xd6e7ff);
/// Mark drawn inside the fail glyph.
pub const GLYPH_CUT: Hsla = hex(0x14171d);

pub const PASS: Hsla = hex(0x5dd39e);
pub const WARN: Hsla = hex(0xf5b94d);
pub const FAIL: Hsla = hex(0xff7373);
pub const UNKNOWN: Hsla = hex(0xa3abb9);
pub const IDLE: Hsla = hex(0x8fb0d6);
/// Not in the artboard: a workload that is starting (`Level::Running`).
pub const RUNNING: Hsla = ACC;

pub const PASS_BG: Hsla = hex(0x15291f);
pub const WARN_BG: Hsla = hex(0x2d2412);
pub const FAIL_BG: Hsla = hex(0x34191b);
pub const UNKNOWN_BG: Hsla = hex(0x23272f);
pub const IDLE_BG: Hsla = hex(0x1b2533);
pub const RUNNING_BG: Hsla = ACC_BG;

pub const PASS_BD: Hsla = hex(0x285c41);
pub const WARN_BD: Hsla = hex(0x65501f);
pub const FAIL_BD: Hsla = hex(0x6e2a2d);
pub const UNKNOWN_BD: Hsla = hex(0x4a515e);
pub const IDLE_BD: Hsla = hex(0x33465f);
pub const RUNNING_BD: Hsla = ACC_BD;

/// Sidebar width (`.win` grid column).
pub const SIDEBAR_W: f32 = 236.;
/// Sidebar header and toolbar height (`.lights`, `.tb`).
pub const BAR_H: f32 = 52.;
/// Base text size (`body` font).
pub const TEXT: f32 = 13.;
/// Caption text size (`.sub`, `.subt`, `.meta`).
pub const TEXT_SMALL: f32 = 11.5;
/// `.btn` and `.ib` height.
pub const CONTROL_H: f32 = 28.;
/// `.btn.sm`, `.pill`, `.mute` and `.seg button` height.
pub const CONTROL_SM_H: f32 = 24.;
/// `.search` field height (Nodes).
pub const SEARCH_H: f32 = 32.;

/// Artboard control boxes in absolute pixels.
///
/// gpui-kit sizes buttons in rem, and the shell's rem is the 13 px body
/// text ([`TEXT`]), so `.small()` is 1.5 rem ≈ 19.5 px and medium 2 rem =
/// 26 px. `Button` applies the caller's style last, so these explicit
/// heights and paddings win over the size variant (which still picks the
/// text and icon size).
pub trait ControlSize: Styled + Sized {
    /// `.btn`: 28 px tall, `0 11px` padding.
    fn control(self) -> Self {
        self.h(px(CONTROL_H)).px(px(11.))
    }

    /// `.btn.sm`, `.pill`, `.mute`: 24 px tall, `0 9px` padding.
    fn control_sm(self) -> Self {
        self.h(px(CONTROL_SM_H)).px(px(9.))
    }

    /// `.seg button`: 24 px tall, `0 10px` padding.
    fn segment_control(self) -> Self {
        self.h(px(CONTROL_SM_H)).px(px(10.))
    }

    /// `.ib` icon button: 28×28.
    fn icon_control(self) -> Self {
        self.size(px(CONTROL_H))
    }
}

impl ControlSize for Button {}

/// Override gpui-kit's dark theme with the artboard palette. Call after
/// `Theme::change(ThemeMode::Dark, ..)` (a mode change reloads colours).
pub fn apply(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.font_size = px(TEXT);
        let c = &mut theme.colors;
        c.background = BG;
        c.foreground = TX;
        c.border = BD;
        c.input = BD2;
        c.ring = ACC;
        c.caret = ACC;
        c.selection = hexa(0x7cb4ff, 0.3);
        c.muted = S2;
        c.muted_foreground = TX3;
        c.accent = S3;
        c.accent_foreground = TX;
        c.primary = ACC;
        c.primary_hover = hex(0x96c3ff);
        c.primary_active = hex(0x5f9ef5);
        c.primary_foreground = BG;
        c.secondary = S2;
        c.secondary_hover = S3;
        c.secondary_active = S3;
        c.secondary_foreground = TX;
        c.button = S2;
        c.button_hover = S3;
        c.button_active = S3;
        c.button_foreground = TX;
        c.popover = S1;
        c.popover_foreground = TX;
        c.success = PASS;
        c.warning = WARN;
        c.danger = FAIL;
        c.info = ACC;
        c.link = ACC;
        c.sidebar = SIDE;
        c.sidebar_border = BD;
        c.sidebar_foreground = TX;
        c.sidebar_accent = ACC_BG;
        c.sidebar_accent_foreground = TX;
        c.title_bar = BG;
        c.title_bar_border = BD;
        c.tab_bar = S1;
        c.tab_bar_segmented = S1;
        c.tab_active = S3;
        c.tab_active_foreground = TX;
        c.tab_foreground = TX2;
        c.list = S1;
        c.list_hover = ROW_HOVER;
        c.list_active = ACC_BG;
        c.list_active_border = ACC_BD;
        c.list_head = hex(0x171b22);
        c.table = S1;
        c.table_head = hex(0x171b22);
        c.table_head_foreground = TX3;
        c.table_hover = hex(0x1e222b);
        c.table_active = ACC_BG;
        c.table_active_border = ACC_BD;
        c.table_row_border = BD;
        c.progress_bar = ACC;
        c.skeleton = S2;
        c.scrollbar_thumb = BD2;
        c.chart_1 = ACC;
        c.chart_2 = TXC;
        c.chart_3 = PASS;
        c.chart_4 = WARN;
        c.chart_5 = FAIL;
    });
}

// ---- status helpers ----

/// Foreground colour of a status (glyphs, gauge fills, numbers).
pub fn status_color(level: Level) -> Hsla {
    match level {
        Level::Pass => PASS,
        Level::Warn => WARN,
        Level::Fail => FAIL,
        Level::Unknown => UNKNOWN,
        Level::Idle => IDLE,
        Level::Running => RUNNING,
    }
}

/// Tinted background of a status tag or count badge.
pub fn status_bg(level: Level) -> Hsla {
    match level {
        Level::Pass => PASS_BG,
        Level::Warn => WARN_BG,
        Level::Fail => FAIL_BG,
        Level::Unknown => UNKNOWN_BG,
        Level::Idle => IDLE_BG,
        Level::Running => RUNNING_BG,
    }
}

/// Border of a status tag or count badge.
pub fn status_border(level: Level) -> Hsla {
    match level {
        Level::Pass => PASS_BD,
        Level::Warn => WARN_BD,
        Level::Fail => FAIL_BD,
        Level::Unknown => UNKNOWN_BD,
        Level::Idle => IDLE_BD,
        Level::Running => RUNNING_BD,
    }
}

/// Short label shown next to every status glyph (artboard `LABEL`).
pub fn status_label(level: Level) -> &'static str {
    match level {
        Level::Pass => "OK",
        Level::Warn => "Warn",
        Level::Fail => "Fail",
        Level::Unknown => "Unknown",
        Level::Idle => "Idle",
        Level::Running => "Running",
    }
}

/// Lowercase word for sentences (artboard `WORD`), e.g. "2 hosts failing".
pub fn status_word(level: Level) -> &'static str {
    match level {
        Level::Pass => "OK",
        Level::Warn => "warning",
        Level::Fail => "failing",
        Level::Unknown => "unknown",
        Level::Idle => "idle",
        Level::Running => "starting",
    }
}

/// The artboard status glyph (12-unit viewBox scaled to `size` px): pass
/// filled circle, warn triangle, fail crossed rounded square, idle barred
/// ring, unknown dashed ring, running ring with centre dot.
pub fn glyph(level: Level, size: f32) -> Div {
    div().flex_none().size(px(size)).child(
        canvas(|_, _, _| (), move |bounds, _, window, _| paint_glyph(level, bounds, window)).size_full(),
    )
}

fn circle_points(cx: f32, cy: f32, r: f32, origin: Point<Pixels>, s: f32) -> Vec<Point<Pixels>> {
    (0..32)
        .map(|i| {
            let t = i as f32 / 32.0 * std::f32::consts::TAU;
            point(origin.x + px((cx + r * t.cos()) * s), origin.y + px((cy + r * t.sin()) * s))
        })
        .collect()
}

fn paint_glyph(level: Level, bounds: Bounds<Pixels>, window: &mut Window) {
    let color = status_color(level);
    let o = bounds.origin;
    let s = f32::from(bounds.size.width) / 12.0;
    let at = |x: f32, y: f32| point(o.x + px(x * s), o.y + px(y * s));
    let ring = |window: &mut Window, dashed: bool| {
        let mut p = PathBuilder::stroke(px(1.6 * s));
        if dashed {
            p = p.dash_array(&[px(2.3 * s), px(1.7 * s)]);
        }
        p.add_polygon(&circle_points(6.0, 6.0, 4.4, o, s), true);
        if let Ok(path) = p.build() {
            window.paint_path(path, color);
        }
    };
    match level {
        Level::Pass => {
            let mut p = PathBuilder::fill();
            p.add_polygon(&circle_points(6.0, 6.0, 5.0, o, s), true);
            if let Ok(path) = p.build() {
                window.paint_path(path, color);
            }
        }
        Level::Warn => {
            let mut p = PathBuilder::fill();
            p.add_polygon(&[at(6.0, 0.7), at(11.5, 10.8), at(0.5, 10.8)], true);
            if let Ok(path) = p.build() {
                window.paint_path(path, color);
            }
        }
        Level::Fail => {
            let square = Bounds::new(at(0.8, 0.8), size(px(10.4 * s), px(10.4 * s)));
            window.paint_quad(fill(square, color).corner_radii(px(2.2 * s)));
            let mut p = PathBuilder::stroke(px(1.7 * s));
            p.move_to(at(4.0, 4.0));
            p.line_to(at(8.0, 8.0));
            p.move_to(at(8.0, 4.0));
            p.line_to(at(4.0, 8.0));
            if let Ok(path) = p.build() {
                window.paint_path(path, GLYPH_CUT);
            }
        }
        Level::Idle => {
            ring(window, false);
            let mut p = PathBuilder::stroke(px(1.6 * s));
            p.move_to(at(3.9, 6.0));
            p.line_to(at(8.1, 6.0));
            if let Ok(path) = p.build() {
                window.paint_path(path, color);
            }
        }
        Level::Unknown => ring(window, true),
        Level::Running => {
            ring(window, false);
            let mut p = PathBuilder::fill();
            p.add_polygon(&circle_points(6.0, 6.0, 2.0, o, s), true);
            if let Ok(path) = p.build() {
                window.paint_path(path, color);
            }
        }
    }
}

/// Status tag (artboard `.tag`): glyph plus uppercase label in the status
/// colour family; unknown uses a dashed border. `text` defaults to
/// [`status_label`].
pub fn status_tag(level: Level, text: Option<&str>) -> Div {
    let label = text.unwrap_or(status_label(level)).to_uppercase();
    h_row()
        .flex_none()
        .gap(px(5.))
        .h(px(20.))
        .px(px(7.))
        .rounded(px(5.))
        .border_1()
        .border_color(status_border(level))
        .when(level == Level::Unknown, |el| el.border_dashed())
        .bg(status_bg(level))
        .text_color(status_color(level))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(glyph(level, 10.))
        .child(label)
}

/// Chip flavours (artboard `.chip`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    Plain,
    /// This machine (`SELF`).
    SelfNode,
    /// Muted host (dashed border).
    Muted,
    /// Exit node.
    Exit,
}

/// Small uppercase chip (artboard `.chip`).
pub fn chip(text: &str, kind: ChipKind) -> Div {
    let (fg, border, bg) = match kind {
        ChipKind::Plain | ChipKind::Muted => (TX2, BD2, None),
        ChipKind::SelfNode => (hex(0xbcd8ff), ACC_BD, Some(ACC_BG)),
        ChipKind::Exit => (TXC, hex(0x4d3f73), None),
    };
    h_row()
        .flex_none()
        .h(px(17.))
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .when(kind == ChipKind::Muted, |el| el.border_dashed())
        .when_some(bg, |el, bg| el.bg(bg))
        .text_color(fg)
        .text_size(px(9.5))
        .font_weight(FontWeight::BOLD)
        .child(text.to_uppercase())
}

/// Count badge (artboard `.cnt`) in the warn or fail family.
pub fn count_badge(count: usize, level: Level) -> Div {
    let level = if level == Level::Fail { Level::Fail } else { Level::Warn };
    div()
        .flex_none()
        .min_w(px(20.))
        .h(px(18.))
        .px(px(6.))
        .rounded(px(9.))
        .border_1()
        .border_color(status_border(level))
        .bg(status_bg(level))
        .text_color(status_color(level))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(count.to_string())
}

/// Keyboard hint (artboard `kbd`).
pub fn kbd(text: &str) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(5.))
        .border_1()
        .border_b_2()
        .border_color(BD2)
        .bg(S2)
        .text_color(TX)
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .font_family("Menlo")
        .child(text.to_owned())
}

/// Horizontal row with centred items (`h_flex` without the kit import).
pub fn h_row() -> Div {
    div().flex().flex_row().items_center()
}

#[cfg(test)]
mod tests {
    use super::{ControlSize as _, FAIL, hex, status_color, status_label};
    use gpui_kit::component::button::Button;
    use gpui_kit::{Hsla, Length, Styled as _, px, rgb};
    use thm_core::health::Level;

    /// (height, width, left padding, right padding) the caller's style sets.
    fn box_of(mut button: Button) -> (Option<Length>, Option<Length>, Option<f32>, Option<f32>) {
        let style = button.style();
        let pad = |p: Option<gpui_kit::DefiniteLength>| p.map(|p| f32::from(p.to_pixels(px(16.).into(), px(16.))));
        (style.size.height, style.size.width, pad(style.padding.left), pad(style.padding.right))
    }

    #[test]
    fn control_helpers_match_artboard_control_boxes() {
        let h = |v: f32| Some(Length::from(px(v)));
        // `.btn`: 28 px tall, 0 11px padding.
        assert_eq!(box_of(Button::new("a").control()), (h(28.), None, Some(11.), Some(11.)));
        // `.btn.sm` / `.pill` / `.mute`: 24 px tall, 0 9px padding.
        assert_eq!(box_of(Button::new("b").control_sm()), (h(24.), None, Some(9.), Some(9.)));
        // `.seg button`: 24 px tall, 0 10px padding.
        assert_eq!(box_of(Button::new("c").segment_control()), (h(24.), None, Some(10.), Some(10.)));
        // `.ib`: 28×28 square, no padding override.
        assert_eq!(box_of(Button::new("d").icon_control()), (h(28.), h(28.), None, None));
    }

    fn close(a: Hsla, b: Hsla) -> bool {
        (a.h - b.h).abs() < 1e-4 && (a.s - b.s).abs() < 1e-4 && (a.l - b.l).abs() < 1e-4 && (a.a - b.a).abs() < 1e-4
    }

    #[test]
    fn const_hex_matches_gpui_rgb_conversion() {
        for value in [0x111318, 0x7cb4ff, 0x5dd39e, 0xf5b94d, 0xff7373, 0xa3abb9, 0x8fb0d6, 0xffffff, 0x000000] {
            let expected: Hsla = rgb(value).into();
            assert!(close(hex(value), expected), "{value:06x}: {:?} vs {expected:?}", hex(value));
        }
    }

    #[test]
    fn every_status_has_a_distinct_label() {
        let all = [Level::Pass, Level::Warn, Level::Fail, Level::Unknown, Level::Idle, Level::Running];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(status_label(*a), status_label(*b));
            }
        }
        assert_eq!(status_label(Level::Pass), "OK");
        assert_eq!(status_color(Level::Fail), FAIL);
    }
}
