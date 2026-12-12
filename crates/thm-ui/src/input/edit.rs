//! Single-line editing state without gpui: text, selection, IME marked
//! range, grapheme/word movement and UTF-16 conversion (the platform input
//! handler speaks UTF-16). Adapted and modified from gpui 0.2.2
//! `examples/input.rs` (Copyright Zed Industries, Apache-2.0, see
//! `THIRD_PARTY_NOTICES.md`).

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

/// Text plus a selection (byte offsets on grapheme boundaries).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextEdit {
    text: String,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
}

impl TextEdit {
    pub fn new(text: &str) -> Self {
        let mut edit = Self::default();
        edit.set_text(text);
        edit
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace everything; the caret moves to the end. Newlines become spaces.
    pub fn set_text(&mut self, text: &str) {
        self.text = single_line(text);
        self.selected = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
    }

    pub fn selected_range(&self) -> Range<usize> {
        self.selected.clone()
    }

    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selected.clone()]
    }

    /// The caret: the moving end of the selection.
    pub fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    /// Collapse the selection to `offset`.
    pub fn move_to(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        self.selected = offset..offset;
        self.reversed = false;
    }

    /// Extend the selection's moving end to `offset`.
    pub fn select_to(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
    }

    pub fn select_all(&mut self) {
        self.move_to(0);
        self.select_to(self.text.len());
    }

    /// Left arrow: collapse a selection to its start, else one grapheme left.
    pub fn left(&mut self) {
        if self.selected.is_empty() {
            self.move_to(self.previous_boundary(self.cursor()));
        } else {
            self.move_to(self.selected.start);
        }
    }

    /// Right arrow: collapse a selection to its end, else one grapheme right.
    pub fn right(&mut self) {
        if self.selected.is_empty() {
            self.move_to(self.next_boundary(self.cursor()));
        } else {
            self.move_to(self.selected.end);
        }
    }

    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.text.grapheme_indices(true).rev().find_map(|(ix, _)| (ix < offset).then_some(ix)).unwrap_or(0)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        self.text.grapheme_indices(true).find_map(|(ix, _)| (ix > offset).then_some(ix)).unwrap_or(self.text.len())
    }

    /// Start of the word at or before `offset` (alt-left).
    pub fn previous_word(&self, offset: usize) -> usize {
        self.text
            .split_word_bound_indices()
            .rev()
            .find(|(ix, word)| *ix < offset && word.chars().any(char::is_alphanumeric))
            .map_or(0, |(ix, _)| ix)
    }

    /// End of the word at or after `offset` (alt-right).
    pub fn next_word(&self, offset: usize) -> usize {
        self.text
            .split_word_bound_indices()
            .find(|(ix, word)| ix + word.len() > offset && word.chars().any(char::is_alphanumeric))
            .map_or(self.text.len(), |(ix, word)| ix + word.len())
    }

    /// The word (or run of punctuation/space) containing `offset`, for
    /// double-click selection.
    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        let offset = offset.min(self.text.len());
        self.text
            .split_word_bound_indices()
            .find(|(ix, word)| offset < ix + word.len())
            .or_else(|| self.text.split_word_bound_indices().next_back())
            .map_or(offset..offset, |(ix, word)| ix..ix + word.len())
    }

    /// Select exactly `range` (anchor at its start).
    pub fn select_range(&mut self, range: Range<usize>) {
        let range = self.clamp(range);
        self.selected = range;
        self.reversed = false;
    }

    /// Delete the selection, or select `to` from the caret and delete that.
    /// Returns whether the text changed.
    pub fn delete_towards(&mut self, to: usize) -> bool {
        if self.selected.is_empty() {
            self.select_to(to);
        }
        self.replace(None, "")
    }

    /// Replace `range` (default: the marked range, else the selection) with
    /// `new`; the caret lands after the insertion. Returns whether the text
    /// changed.
    pub fn replace(&mut self, range: Option<Range<usize>>, new: &str) -> bool {
        let range = self.clamp(range.or(self.marked.clone()).unwrap_or(self.selected.clone()));
        let new = single_line(new);
        let before = self.text.len();
        let changed = !(range.is_empty() && new.is_empty());
        self.text.replace_range(range.clone(), &new);
        let caret = range.start + new.len();
        self.selected = caret..caret;
        self.reversed = false;
        self.marked = None;
        debug_assert!(self.text.len() + range.len() == before + new.len());
        changed
    }

    /// IME composition: replace `range` (default: marked, else selection)
    /// with `new`, mark it, and select `new_selected` inside it (relative to
    /// the insertion start; default: caret after it).
    pub fn replace_and_mark(&mut self, range: Option<Range<usize>>, new: &str, new_selected: Option<Range<usize>>) {
        let range = self.clamp(range.or(self.marked.clone()).unwrap_or(self.selected.clone()));
        self.text.replace_range(range.clone(), new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        let end = range.start + new.len();
        self.selected = new_selected
            .map(|r| (range.start + r.start).min(end)..(range.start + r.end).min(end))
            .unwrap_or(end..end);
        self.reversed = false;
    }

    fn clamp(&self, range: Range<usize>) -> Range<usize> {
        let len = self.text.len();
        let start = floor_char_boundary(&self.text, range.start.min(len));
        let end = floor_char_boundary(&self.text, range.end.min(len)).max(start);
        start..end
    }

    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.text.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.text.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

fn single_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn floor_char_boundary(text: &str, mut ix: usize) -> usize {
    while !text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

#[cfg(test)]
mod tests {
    use super::TextEdit;

    #[test]
    fn typing_replaces_the_selection_and_moves_the_caret() {
        let mut e = TextEdit::new("hello");
        assert_eq!(e.cursor(), 5);
        assert!(e.replace(None, " world"));
        assert_eq!((e.text(), e.cursor()), ("hello world", 11));
        e.move_to(0);
        e.select_to(5);
        assert_eq!(e.selected_text(), "hello");
        e.replace(None, "bye");
        assert_eq!((e.text(), e.selected_range()), ("bye world", 3..3));
        assert!(!e.replace(None, ""), "deleting an empty selection changes nothing");
    }

    #[test]
    fn selection_flips_when_extended_past_its_anchor() {
        let mut e = TextEdit::new("abcdef");
        e.move_to(3);
        e.select_to(5);
        assert_eq!((e.selected_range(), e.is_reversed()), (3..5, false));
        e.select_to(1);
        assert_eq!((e.selected_range(), e.is_reversed(), e.cursor()), (1..3, true, 1));
        e.select_all();
        assert_eq!(e.selected_range(), 0..6);
    }

    #[test]
    fn arrows_collapse_a_selection_then_step_graphemes() {
        let mut e = TextEdit::new("añ👍🏽b");
        e.select_all();
        e.left();
        assert_eq!(e.cursor(), 0);
        e.right();
        assert_eq!(e.cursor(), 1);
        e.right();
        assert_eq!(e.cursor(), 3, "ñ is two bytes");
        e.right();
        assert_eq!(e.cursor(), 11, "thumbs-up with skin tone is one grapheme");
        e.left();
        assert_eq!(e.cursor(), 3);
    }

    #[test]
    fn backspace_and_delete_remove_one_grapheme() {
        let mut e = TextEdit::new("ab👍🏽");
        assert!(e.delete_towards(e.previous_boundary(e.cursor())));
        assert_eq!(e.text(), "ab");
        e.move_to(0);
        assert!(e.delete_towards(e.next_boundary(e.cursor())));
        assert_eq!((e.text(), e.cursor()), ("b", 0));
        assert!(!e.delete_towards(e.previous_boundary(0)), "backspace at the start");
    }

    #[test]
    fn word_movement_skips_punctuation_and_spaces() {
        // UAX #29 keeps "foo.bar" together (like a DNS name); "-" splits.
        assert_eq!(TextEdit::new("foo.bar").previous_word(7), 0);
        let e = TextEdit::new("foo-bar  baz");
        assert_eq!(e.previous_word(12), 9);
        assert_eq!(e.previous_word(9), 4);
        assert_eq!(e.previous_word(4), 0);
        assert_eq!(e.next_word(0), 3);
        assert_eq!(e.next_word(3), 7);
        assert_eq!(e.next_word(7), 12);
        assert_eq!(e.next_word(12), 12);
    }

    #[test]
    fn double_click_selects_the_word_under_the_pointer() {
        let e = TextEdit::new("foo bar");
        assert_eq!(e.word_range_at(1), 0..3);
        assert_eq!(e.word_range_at(3), 3..4, "the space itself");
        assert_eq!(e.word_range_at(5), 4..7);
        assert_eq!(e.word_range_at(7), 4..7, "past the end selects the last word");
        assert_eq!(TextEdit::new("").word_range_at(0), 0..0);
    }

    #[test]
    fn pasted_newlines_become_spaces() {
        let mut e = TextEdit::new("a\nb");
        assert_eq!(e.text(), "a b");
        e.replace(None, "\r\nc");
        assert_eq!(e.text(), "a b  c");
    }

    #[test]
    fn ime_marking_then_commit() {
        let mut e = TextEdit::new("x");
        e.replace_and_mark(None, "ni", None);
        assert_eq!((e.text(), e.marked_range(), e.cursor()), ("xni", Some(1..3), 3));
        // The next composition step replaces the marked text.
        e.replace_and_mark(None, "你", Some(0..0));
        assert_eq!((e.text(), e.marked_range(), e.selected_range()), ("x你", Some(1..4), 1..1));
        // Commit replaces the marked range and unmarks.
        e.replace(None, "你好");
        assert_eq!((e.text(), e.marked_range(), e.cursor()), ("x你好", None, 7));
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let e = TextEdit::new("a😀b");
        assert_eq!(e.offset_to_utf16(5), 3, "😀 is 4 UTF-8 bytes, 2 UTF-16 units");
        assert_eq!(e.offset_from_utf16(3), 5);
        assert_eq!(e.range_from_utf16(&(1..3)), 1..5);
        assert_eq!(e.range_to_utf16(&(0..6)), 0..4);
    }

    #[test]
    fn out_of_range_offsets_are_clamped() {
        let mut e = TextEdit::new("abc");
        e.move_to(99);
        assert_eq!(e.cursor(), 3);
        e.replace(Some(2..99), "Z");
        assert_eq!(e.text(), "abZ");
        let mut e = TextEdit::new("ñ");
        e.replace(Some(1..1), "x");
        assert_eq!(e.text(), "xñ", "an offset inside a char snaps to its start");
    }
}
