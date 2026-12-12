//! Lucide icons (ISC, see `THIRD_PARTY_NOTICES.md`) embedded in the binary
//! and served by [`Assets`] under `icons/<name>.svg`.

use std::borrow::Cow;

use gpui::{
    Animation, AnimationExt as _, App, AssetSource, Hsla, IntoElement, RenderOnce, Result, SharedString, StyleRefinement,
    Styled, Transformation, Window, percentage, prelude::*, px, svg,
};

use crate::theme::ActiveTheme as _;

/// The icons thm-app uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    ArrowRight,
    Bell,
    BellOff,
    ChartPie,
    ChevronDown,
    ChevronUp,
    /// Lucide `x`.
    Close,
    Eye,
    EyeOff,
    FileText,
    Info,
    LayoutDashboard,
    LoaderCircle,
    Network,
    RefreshCw,
    Search,
    SquareTerminal,
}

impl IconName {
    /// Every icon, for asset checks and the gallery.
    pub const ALL: [IconName; 17] = [
        IconName::ArrowRight,
        IconName::Bell,
        IconName::BellOff,
        IconName::ChartPie,
        IconName::ChevronDown,
        IconName::ChevronUp,
        IconName::Close,
        IconName::Eye,
        IconName::EyeOff,
        IconName::FileText,
        IconName::Info,
        IconName::LayoutDashboard,
        IconName::LoaderCircle,
        IconName::Network,
        IconName::RefreshCw,
        IconName::Search,
        IconName::SquareTerminal,
    ];

    /// Asset path served by [`Assets`].
    pub fn path(self) -> &'static str {
        match self {
            IconName::ArrowRight => "icons/arrow-right.svg",
            IconName::Bell => "icons/bell.svg",
            IconName::BellOff => "icons/bell-off.svg",
            IconName::ChartPie => "icons/chart-pie.svg",
            IconName::ChevronDown => "icons/chevron-down.svg",
            IconName::ChevronUp => "icons/chevron-up.svg",
            IconName::Close => "icons/x.svg",
            IconName::Eye => "icons/eye.svg",
            IconName::EyeOff => "icons/eye-off.svg",
            IconName::FileText => "icons/file-text.svg",
            IconName::Info => "icons/info.svg",
            IconName::LayoutDashboard => "icons/layout-dashboard.svg",
            IconName::LoaderCircle => "icons/loader-circle.svg",
            IconName::Network => "icons/network.svg",
            IconName::RefreshCw => "icons/refresh-cw.svg",
            IconName::Search => "icons/search.svg",
            IconName::SquareTerminal => "icons/square-terminal.svg",
        }
    }
}

macro_rules! icon_files {
    ($($file:literal),* $(,)?) => {
        &[$((concat!("icons/", $file), include_bytes!(concat!("../assets/icons/", $file)))),*]
    };
}

/// Embedded SVG files, keyed by asset path.
const FILES: &[(&str, &[u8])] = icon_files!(
    "arrow-right.svg",
    "bell.svg",
    "bell-off.svg",
    "chart-pie.svg",
    "chevron-down.svg",
    "chevron-up.svg",
    "eye.svg",
    "eye-off.svg",
    "file-text.svg",
    "info.svg",
    "layout-dashboard.svg",
    "loader-circle.svg",
    "network.svg",
    "refresh-cw.svg",
    "search.svg",
    "square-terminal.svg",
    "x.svg",
);

/// Bytes of an embedded asset.
pub fn asset_bytes(path: &str) -> Option<&'static [u8]> {
    FILES.iter().find(|(p, _)| *p == path).map(|(_, bytes)| *bytes)
}

/// gpui [`AssetSource`] for the embedded icons: pass to
/// `Application::new().with_assets(thm_ui::Assets)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(asset_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(FILES.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(*p)).collect())
    }
}

/// An SVG icon. Defaults to 16 px in the theme foreground; size and colour
/// come from [`Styled`] (`.size(px(15.))`, `.text_color(..)`).
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    style: StyleRefinement,
    spin: bool,
    hover: Option<(SharedString, Hsla)>,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self { name, style: StyleRefinement::default(), spin: false, hover: None }
    }

    /// Rotate continuously (loading spinners).
    pub fn spinning(mut self, spin: bool) -> Self {
        self.spin = spin;
        self
    }

    pub fn name(&self) -> IconName {
        self.name
    }

    pub(crate) fn is_spinning(&self) -> bool {
        self.spin
    }

    pub(crate) fn style_refinement(&self) -> StyleRefinement {
        self.style.clone()
    }

    /// Colour while the ancestor `group` is hovered.
    pub(crate) fn group_hover_color(mut self, group: impl Into<SharedString>, color: Hsla) -> Self {
        self.hover = Some((group.into(), color));
        self
    }
}

impl From<IconName> for Icon {
    fn from(name: IconName) -> Self {
        Icon::new(name)
    }
}

impl Styled for Icon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut el = svg().flex_none().size(px(16.)).text_color(cx.theme().foreground).path(self.name.path());
        el.style().refine(&self.style);
        let el = match self.hover {
            Some((group, color)) => el.group_hover(group, move |s| s.text_color(color)),
            None => el,
        };
        if self.spin {
            el.with_animation(
                "thm-ui-spin",
                Animation::new(std::time::Duration::from_secs(1)).repeat(),
                |el, delta| el.with_transformation(Transformation::rotate(percentage(delta))),
            )
            .into_any_element()
        } else {
            el.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Assets, IconName};
    use gpui::AssetSource as _;

    #[test]
    fn every_icon_has_embedded_svg_bytes() {
        for icon in IconName::ALL {
            let bytes = Assets.load(icon.path()).unwrap().unwrap_or_else(|| panic!("{icon:?} missing"));
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.contains("<svg"), "{icon:?} is not an SVG");
        }
    }

    #[test]
    fn unknown_assets_are_none_and_listing_finds_icons() {
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
        let listed = Assets.list("icons/").unwrap();
        assert_eq!(listed.len(), IconName::ALL.len());
        assert!(listed.iter().any(|p| p.as_ref() == "icons/x.svg"));
    }
}
