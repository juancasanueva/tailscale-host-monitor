//! Widget colours and metrics, stored as a gpui [`Global`].
//!
//! [`Theme::default`] is the dark artboard palette thm-app uses
//! (`crates/thm-app/src/theme.rs`); the app may replace it with
//! [`Theme::set`] before opening windows. Widgets read it through
//! [`ActiveTheme::theme`].

use gpui::{App, Global, Hsla, Pixels, SharedString, px};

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

/// Colours and metrics every widget reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Window background (`--bg`).
    pub background: Hsla,
    /// Panel surface (`--s1`): tab strip, inputs, tooltips, toasts.
    pub surface: Hsla,
    /// Raised surface (`--s2`): default buttons, skeletons.
    pub raised: Hsla,
    /// Hover / pressed surface (`--s3`): selected buttons, tracks.
    pub hover: Hsla,
    /// Hairline border (`--bd`).
    pub border: Hsla,
    /// Control border (`--bd2`): buttons, inputs, scrollbar thumb.
    pub control_border: Hsla,
    /// Primary text (`--tx`).
    pub foreground: Hsla,
    /// Secondary text (`--tx2`).
    pub muted_foreground: Hsla,
    /// Muted text (`--tx3`): placeholders, captions.
    pub subtle_foreground: Hsla,
    /// Accent (`--acc`): primary buttons, focus ring, caret, progress.
    pub accent: Hsla,
    /// Primary button hover.
    pub accent_hover: Hsla,
    /// Primary button press.
    pub accent_active: Hsla,
    /// Text on an accent fill.
    pub accent_foreground: Hsla,
    /// Selected / pressed background (`--acc-bg`).
    pub accent_bg: Hsla,
    /// Selected / pressed border (`--acc-bd`).
    pub accent_border: Hsla,
    /// Danger fill (`--fail`).
    pub danger: Hsla,
    /// Danger button hover.
    pub danger_hover: Hsla,
    /// Danger button press.
    pub danger_active: Hsla,
    /// Text on a danger fill.
    pub danger_foreground: Hsla,
    /// Switch "on" track.
    pub switch_on: Hsla,
    /// Switch thumb.
    pub switch_thumb: Hsla,
    /// Text selection in inputs.
    pub selection: Hsla,
    /// Text caret in inputs.
    pub caret: Hsla,
    /// Scrollbar thumb.
    pub scrollbar_thumb: Hsla,
    /// Base text size.
    pub text_size: Pixels,
    /// Small text size (tooltips, small buttons).
    pub text_size_small: Pixels,
    /// Corner radius of buttons, inputs and tabs.
    pub radius: Pixels,
    /// Monospace font family.
    pub mono_font: SharedString,
}

impl Default for Theme {
    /// The dark artboard palette (`design/tailscale-host-monitor`, `:root`).
    fn default() -> Self {
        Self {
            background: hex(0x111318),
            surface: hex(0x1a1e26),
            raised: hex(0x212631),
            hover: hex(0x2b313d),
            border: hex(0x2a303b),
            control_border: hex(0x3b4353),
            foreground: hex(0xe8ebf1),
            muted_foreground: hex(0xb3bbc8),
            subtle_foreground: hex(0x8f98a8),
            accent: hex(0x7cb4ff),
            accent_hover: hex(0x96c3ff),
            accent_active: hex(0x5f9ef5),
            accent_foreground: hex(0x111318),
            accent_bg: hex(0x1b2940),
            accent_border: hex(0x36578d),
            danger: hex(0xff7373),
            danger_hover: hex(0xff8f8f),
            danger_active: hex(0xe86363),
            danger_foreground: hex(0x111318),
            switch_on: hex(0x7cb4ff),
            switch_thumb: hex(0xe8ebf1),
            selection: hexa(0x7cb4ff, 0.3),
            caret: hex(0x7cb4ff),
            scrollbar_thumb: hex(0x3b4353),
            text_size: px(13.),
            text_size_small: px(12.),
            radius: px(6.),
            mono_font: "Menlo".into(),
        }
    }
}

impl Global for Theme {}

impl Theme {
    /// The installed theme (the default palette when none was set).
    pub fn global(cx: &App) -> &Theme {
        static DEFAULT: std::sync::OnceLock<Theme> = std::sync::OnceLock::new();
        cx.try_global::<Theme>().unwrap_or_else(|| DEFAULT.get_or_init(Theme::default))
    }

    /// Install `theme` for every window (call before opening windows).
    pub fn set(theme: Theme, cx: &mut App) {
        cx.set_global(theme);
    }
}

/// `cx.theme()` on anything that derefs to [`App`].
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        Theme::global(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{Theme, hex, hexa};
    use gpui::{Hsla, rgb};

    fn close(a: Hsla, b: Hsla) -> bool {
        (a.h - b.h).abs() < 1e-4 && (a.s - b.s).abs() < 1e-4 && (a.l - b.l).abs() < 1e-4 && (a.a - b.a).abs() < 1e-4
    }

    #[test]
    fn const_hex_matches_gpui_rgb_conversion() {
        for value in [0x111318, 0x7cb4ff, 0x2b313d, 0xff7373, 0x3b4353, 0xffffff, 0x000000] {
            let expected: Hsla = rgb(value).into();
            assert!(close(hex(value), expected), "{value:06x}");
        }
        assert!((hexa(0x7cb4ff, 0.3).a - 0.3).abs() < 1e-6);
    }

    #[test]
    fn default_theme_is_the_artboard_palette() {
        let t = Theme::default();
        assert_eq!(t.background, hex(0x111318));
        assert_eq!(t.raised, hex(0x212631));
        assert_eq!(t.hover, hex(0x2b313d));
        assert_eq!(t.control_border, hex(0x3b4353));
        assert_eq!(t.foreground, hex(0xe8ebf1));
        assert_eq!(t.accent, hex(0x7cb4ff));
        assert_eq!(f32::from(t.text_size), 13.);
    }
}
