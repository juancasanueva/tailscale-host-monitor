//! Text elements whose layout does not depend on the order Taffy measures
//! them in.
//!
//! gpui 0.2.2's built-in text element caches its first measurement in a
//! frame and returns it for every later query without a wrap width
//! (`elements/text.rs`: `wrap_width.is_none() || ..`). When a flex probe
//! first measures a text at width 0 (an item with `flex_1` and `min_w_0`
//! during Taffy's hypothetical-size pass), later max-content queries get
//! the narrow size back: truncated texts paint as a lone "…", wrapped ones
//! one character per line. These elements measure from scratch on every
//! query and lay the text out for its final bounds when painting.
//!
//! - [`truncated`]: one line, cut with "…" to its final width (replaces
//!   `div().truncate().child(text)`: put it in a parent with
//!   `overflow_hidden`, which lets the line shrink).
//! - [`wrapped`]: wraps at its final width (for text in content-sized
//!   containers).
//!
//! Both inherit font, size, colour and alignment from the parent's text
//! style, like a plain string child.

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, ShapedLine, SharedString, Size, Style, TextStyle, Window, WrappedLine, point, px, size,
};

const ELLIPSIS: &str = "…";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Truncate,
    Wrap,
}

/// A single line cut with "…" to fit its final width.
pub fn truncated(text: impl Into<SharedString>) -> Text {
    Text { text: text.into(), mode: Mode::Truncate }
}

/// Text that wraps at its final width.
pub fn wrapped(text: impl Into<SharedString>) -> Text {
    Text { text: text.into(), mode: Mode::Wrap }
}

/// See the module docs.
pub struct Text {
    text: SharedString,
    mode: Mode,
}

impl Text {
    pub fn content(&self) -> &SharedString {
        &self.text
    }
}

/// Width a query should wrap at: the known or definite width, none for
/// min/max-content probes (gpui text reports its unwrapped line for both).
pub fn wrap_width_for(known: Option<Pixels>, available: AvailableSpace) -> Option<Pixels> {
    known.or(match available {
        AvailableSpace::Definite(width) => Some(width),
        AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
    })
}

/// Where to cut a line `full` px wide so the kept prefix plus an
/// `ellipsis`-wide "…" fits `width`; `None` when the whole line fits.
/// `x_for(ix)` is the shaped x offset of byte index `ix` (gpui's
/// `truncate_line` sums per-character advances instead, which can disagree
/// with the shaped width and cut text that fits).
pub fn cut_index(text: &str, width: f32, full: f32, ellipsis: f32, x_for: impl Fn(usize) -> f32) -> Option<usize> {
    // Layout snaps bounds to whole pixels (a 105.6 px line gets 105 px), so
    // allow up to one pixel of overhang before cutting.
    if full < width + 1.0 {
        return None;
    }
    let limit = width - ellipsis;
    let mut keep = 0;
    for (ix, c) in text.char_indices() {
        let end = ix + c.len_utf8();
        if x_for(end) > limit {
            break;
        }
        keep = end;
    }
    Some(keep)
}

struct Metrics {
    style: TextStyle,
    font_size: Pixels,
    line_height: Pixels,
}

fn metrics(window: &Window) -> Metrics {
    let style = window.text_style();
    let rem = window.rem_size();
    let font_size = style.font_size.to_pixels(rem);
    let line_height = style.line_height_in_pixels(rem);
    Metrics { style, font_size, line_height }
}

fn shape_wrapped(text: &SharedString, m: &Metrics, wrap: Option<Pixels>, window: &Window) -> Vec<WrappedLine> {
    let runs = [m.style.to_run(text.len())];
    window
        .text_system()
        .shape_text(text.clone(), m.font_size, &runs, wrap, None)
        .map(|lines| lines.into_iter().collect())
        .unwrap_or_default()
}

fn wrapped_size(lines: &[WrappedLine], line_height: Pixels) -> Size<Pixels> {
    lines.iter().fold(Size::default(), |acc, line| {
        let s = line.size(line_height);
        size(acc.width.max(s.width), acc.height + s.height)
    })
}

/// What `paint` draws.
pub enum Painted {
    Line(Box<ShapedLine>),
    Lines(Vec<WrappedLine>),
}

impl IntoElement for Text {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Text {
    type RequestLayoutState = ();
    type PrepaintState = Option<(Painted, Pixels, gpui::TextAlign)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let m = metrics(window);
        let text = self.text.clone();
        let mode = self.mode;
        let layout_id = window.request_measured_layout(Style::default(), move |known, available, window, _| {
            match mode {
                Mode::Truncate => {
                    let runs = [m.style.to_run(text.len())];
                    // The whole line for every probe, like gpui's own nowrap
                    // text; the parent's `overflow_hidden` lets it shrink.
                    let full = window.text_system().shape_line(text.clone(), m.font_size, &runs, None).width;
                    size(known.width.unwrap_or(full), known.height.unwrap_or(m.line_height))
                }
                Mode::Wrap => {
                    let wrap = wrap_width_for(known.width, available.width);
                    let measured = wrapped_size(&shape_wrapped(&text, &m, wrap, window), m.line_height);
                    size(known.width.unwrap_or(measured.width), known.height.unwrap_or(measured.height))
                }
            }
        });
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let m = metrics(window);
        let align = m.style.text_align;
        let painted = match self.mode {
            Mode::Truncate => {
                let shape = |text: SharedString| {
                    let runs = [m.style.to_run(text.len())];
                    window.text_system().shape_line(text, m.font_size, &runs, None)
                };
                let full = shape(self.text.clone());
                let ellipsis = f32::from(shape(ELLIPSIS.into()).width);
                let x_for = |ix: usize| f32::from(full.x_for_index(ix));
                match cut_index(&self.text, f32::from(bounds.size.width), f32::from(full.width), ellipsis, x_for) {
                    None => Painted::Line(Box::new(full)),
                    Some(ix) => Painted::Line(Box::new(shape(format!("{}{ELLIPSIS}", &self.text[..ix]).into()))),
                }
            }
            Mode::Wrap => Painted::Lines(shape_wrapped(&self.text, &m, Some(bounds.size.width), window)),
        };
        Some((painted, m.line_height, align))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((painted, line_height, align)) = prepaint.take() else { return };
        match painted {
            Painted::Line(line) => {
                line.paint(bounds.origin, line_height, window, cx).ok();
            }
            Painted::Lines(lines) => {
                let mut origin = bounds.origin;
                for line in lines {
                    line.paint(origin, line_height, align, Some(bounds), window, cx).ok();
                    origin = point(origin.x, origin.y + line.size(line_height).height.max(px(0.)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cut_index, wrap_width_for};
    use gpui::{AvailableSpace, px};

    /// Monospace stand-in: every character is 8 px wide.
    fn mono(ix: usize) -> f32 {
        ix as f32 * 8.
    }

    #[test]
    fn a_line_that_fits_is_not_cut() {
        assert_eq!(cut_index("ipad157", 56., 56., 8., mono), None);
        assert_eq!(cut_index("ipad157", 55., 55.6, 8., mono), None, "layout rounds bounds down to whole pixels");
        assert!(cut_index("ipad157", 55., 56., 8., mono).is_some(), "a whole pixel over is cut");
        assert_eq!(cut_index("", 0., 0., 8., mono), None);
    }

    #[test]
    fn a_long_line_keeps_what_fits_before_the_ellipsis() {
        // 40 px: four 8 px characters plus the 8 px ellipsis.
        assert_eq!(cut_index("omarchy-beelink", 40., 120., 8., mono), Some(4));
        assert_eq!(cut_index("omarchy-beelink", 43., 120., 8., mono), Some(4));
        // No room for even one character.
        assert_eq!(cut_index("omarchy", 5., 56., 8., mono), Some(0));
    }

    #[test]
    fn cuts_land_on_character_boundaries() {
        // "é" is two bytes.
        let x = |ix: usize| match ix {
            0 => 0.,
            1 => 8.,
            3 => 16.,
            _ => 24.,
        };
        assert_eq!(cut_index("aéb", 20., 24., 4., x), Some(3));
        assert_eq!(cut_index("aéb", 12., 24., 4., x), Some(1));
    }

    #[test]
    fn probes_without_a_width_do_not_wrap() {
        assert_eq!(wrap_width_for(None, AvailableSpace::MaxContent), None);
        assert_eq!(wrap_width_for(None, AvailableSpace::MinContent), None);
        assert_eq!(wrap_width_for(None, AvailableSpace::Definite(px(120.))), Some(px(120.)));
        assert_eq!(wrap_width_for(Some(px(80.)), AvailableSpace::Definite(px(120.))), Some(px(80.)));
    }
}
