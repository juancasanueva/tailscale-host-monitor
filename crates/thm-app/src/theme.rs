//! Status colour helpers mapped onto the active gpui-kit theme.
//!
//! The final visual design is not decided yet; these helpers keep every
//! status-to-colour decision in one place so later restyling is local.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::{App, Hsla};

/// Health of a host, check, or device as shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warn,
    Fail,
    Unknown,
    /// Intentionally inactive (offline device, stopped guest): calm, not an alert.
    Idle,
}

impl Status {
    /// Foreground colour for text, dots, and gauges.
    pub fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Status::Pass => theme.success,
            Status::Warn => theme.warning,
            Status::Fail => theme.danger,
            Status::Unknown | Status::Idle => theme.muted_foreground,
        }
    }

    /// A small tag in this status's colour family.
    pub fn tag(self) -> Tag {
        match self {
            Status::Pass => Tag::success(),
            Status::Warn => Tag::warning(),
            Status::Fail => Tag::danger(),
            Status::Unknown | Status::Idle => Tag::secondary(),
        }
    }
}
