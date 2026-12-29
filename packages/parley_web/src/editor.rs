//! An editable text field: a [`PlainEditor`] behind an interface that works in terms of the
//! field's value.

use std::borrow::Cow;
use std::fmt::Debug;
use std::range::Range;

use icu_segmenter::GraphemeClusterSegmenter;
use parley::{
    Affinity, Alignment, BaseDirection, BoundingBox, Brush, Cursor, FontContext, Layout,
    LayoutContext, PlainEditor, Selection, StyleSet,
};

/// The character displayed in place of each grapheme cluster of a masked value.
const MASK_CHAR: char = '\u{2022}';
const MASK_CHAR_LEN: usize = MASK_CHAR.len_utf8();

/// The value of a masked editor, whose [`PlainEditor`] holds one [`MASK_CHAR`] per grapheme
/// cluster of the value (plus one per grapheme cluster of any IME preedit text).
#[derive(Clone)]
struct Mask {
    value: String,
    /// The grapheme cluster boundaries of `value`, from `0` to `value.len()` inclusive.
    boundaries: Vec<usize>,
}

impl Debug for Mask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The value is a secret: keep it out of debug output.
        f.debug_struct("Mask").finish_non_exhaustive()
    }
}

fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let mut boundaries: Vec<usize> = GraphemeClusterSegmenter::new().segment_str(text).collect();
    if boundaries.is_empty() {
        boundaries.push(0);
    }
    boundaries
}

/// `offset`, clamped to `text`, if it is a character boundary.
fn clamped_char_boundary(text: &str, offset: usize) -> Option<usize> {
    let offset = offset.min(text.len());
    text.is_char_boundary(offset).then_some(offset)
}

fn mask_chars(count: usize) -> String {
    std::iter::repeat_n(MASK_CHAR, count).collect()
}

impl Mask {
    fn new(value: String) -> Self {
        let boundaries = grapheme_boundaries(&value);
        Self { value, boundaries }
    }

    fn displayed(&self) -> String {
        mask_chars(self.boundaries.len() - 1)
    }

    /// The value offset of an offset in the displayed text, where `compose` is the range of
    /// the displayed text that is preedit text. Offsets within the preedit text map to the
    /// place in the value where it will be inserted.
    fn value_offset(&self, displayed: usize, compose: Option<Range<usize>>) -> usize {
        let displayed = match compose {
            Some(compose) if displayed >= compose.end => {
                displayed - compose.end.saturating_sub(compose.start)
            }
            Some(compose) if displayed > compose.start => compose.start,
            _ => displayed,
        };
        let cluster = (displayed / MASK_CHAR_LEN).min(self.boundaries.len() - 1);
        self.boundaries[cluster]
    }

    /// The offset in the displayed text (with no preedit text) of a value offset. An offset
    /// inside a grapheme cluster maps to the end of that cluster.
    fn displayed_offset(&self, value: usize) -> usize {
        let cluster = self
            .boundaries
            .partition_point(|&boundary| boundary < value);
        cluster.min(self.boundaries.len() - 1) * MASK_CHAR_LEN
    }

    /// The grapheme cluster boundary before `value`, or `value` if it is `0`.
    fn previous_boundary(&self, value: usize) -> usize {
        let cluster = self
            .boundaries
            .partition_point(|&boundary| boundary < value);
        self.boundaries[cluster.saturating_sub(1)]
    }

    /// The grapheme cluster boundary after `value`, or `value` if it is the end.
    fn next_boundary(&self, value: usize) -> usize {
        let cluster = self
            .boundaries
            .partition_point(|&boundary| boundary <= value);
        self.boundaries[cluster.min(self.boundaries.len() - 1)]
    }
}

/// The text editor of a form control.
///
/// This owns a Parley [`PlainEditor`] and is the only thing that touches it. Text and selection
/// offsets are in terms of the field's value, which is what scripts and form submission see.
/// The layout and the caret and selection geometry describe the text as it is displayed.
///
/// A [masked](TextEditorDriver::set_masked) editor displays a bullet in place of each grapheme
/// cluster of its value, as a password field does. Its value is never laid out, and it is edited
/// and navigated as a single word, so that the display gives nothing away about its contents.
#[derive(Clone, Debug)]
pub struct TextEditor<T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    /// Holds the displayed text: the value, or bullets when `mask` is set.
    editor: PlainEditor<T>,
    mask: Option<Mask>,
}

impl<T> TextEditor<T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    /// Create an empty editor with the default font size `font_size`.
    pub fn new(font_size: f32) -> Self {
        Self {
            editor: PlainEditor::new(font_size),
            mask: None,
        }
    }

    /// Borrow the editor with the contexts that editing and selection changes need.
    pub fn driver<'a>(
        &'a mut self,
        font_cx: &'a mut FontContext,
        layout_cx: &'a mut LayoutContext<T>,
    ) -> TextEditorDriver<'a, T> {
        TextEditorDriver {
            editor: self,
            font_cx,
            layout_cx,
        }
    }

    // --- Value ---

    /// The value, without any IME preedit text.
    pub fn text(&self) -> Cow<'_, str> {
        match &self.mask {
            Some(mask) => Cow::Borrowed(&mask.value),
            None if self.editor.is_composing() => Cow::Owned(self.editor.text().to_string()),
            None => Cow::Borrowed(self.editor.raw_text()),
        }
    }

    /// The text that selection offsets index into: the value including any IME preedit text.
    ///
    /// A masked editor keeps preedit text out of this, and reports a selection within the
    /// preedit text as a caret at the place where it will be inserted.
    pub fn raw_text(&self) -> &str {
        match &self.mask {
            Some(mask) => &mask.value,
            None => self.editor.raw_text(),
        }
    }

    /// The text that is laid out: [`raw_text`](Self::raw_text), or bullets if the editor is
    /// masked.
    pub fn displayed_text(&self) -> &str {
        self.editor.raw_text()
    }

    /// Replace the value, keeping the selection where it is (clamped to the new text).
    pub fn set_text(&mut self, text: &str) {
        match &mut self.mask {
            Some(mask) => {
                *mask = Mask::new(text.to_string());
                self.editor.set_text(&mask.displayed());
            }
            None => self.editor.set_text(text),
        }
    }

    /// Whether the IME is composing.
    pub fn is_composing(&self) -> bool {
        self.editor.is_composing()
    }

    /// Whether the value is masked. See [`TextEditorDriver::set_masked`].
    pub fn is_masked(&self) -> bool {
        self.mask.is_some()
    }

    // --- Selection ---

    /// The offset in [`raw_text`](Self::raw_text) of an offset in the displayed text.
    fn value_offset(&self, displayed: usize) -> usize {
        match &self.mask {
            Some(mask) => mask.value_offset(
                displayed,
                self.editor.raw_compose().as_ref().cloned().map(Range::from),
            ),
            None => displayed,
        }
    }

    /// The selected byte range of [`raw_text`](Self::raw_text), start before end.
    pub fn selection_range(&self) -> Range<usize> {
        let range = self.editor.raw_selection().text_range();
        Range::from(self.value_offset(range.start)..self.value_offset(range.end))
    }

    /// The byte offset in [`raw_text`](Self::raw_text) where the selection was started.
    pub fn selection_anchor(&self) -> usize {
        self.value_offset(self.editor.raw_selection().anchor().index())
    }

    /// The byte offset in [`raw_text`](Self::raw_text) of the moving end of the selection,
    /// which is where the caret is.
    pub fn selection_focus(&self) -> usize {
        self.value_offset(self.editor.raw_selection().focus().index())
    }

    /// Whether the selection is a caret.
    pub fn selection_is_collapsed(&self) -> bool {
        self.editor.raw_selection().is_collapsed()
    }

    /// The selected text, for copying or cutting it. This is `None` when nothing is selected
    /// or the IME is composing, and always for a masked editor, whose value must not reach the
    /// clipboard.
    pub fn selected_text(&self) -> Option<&str> {
        if self.is_masked() {
            return None;
        }
        self.editor.selected_text()
    }

    // --- Style and layout ---

    /// Modify the styles applied to the text.
    pub fn edit_styles(&mut self) -> &mut StyleSet<T> {
        self.editor.edit_styles()
    }

    /// Set the width the text wraps at, in layout units.
    pub fn set_width(&mut self, width: Option<f32>) {
        self.editor.set_width(width);
    }

    /// Set the scale of the layout.
    pub fn set_scale(&mut self, scale: f32) {
        self.editor.set_scale(scale);
    }

    /// The scale of the layout.
    pub fn scale(&self) -> f32 {
        self.editor.get_scale()
    }

    /// Set the alignment of the text.
    pub fn set_alignment(&mut self, alignment: Alignment) {
        self.editor.set_alignment(alignment);
    }

    /// Set the base direction of the text.
    pub fn set_base_direction(&mut self, base_direction: BaseDirection) {
        self.editor.set_base_direction(base_direction);
    }

    /// Bring the layout up to date, so that [`try_layout`](Self::try_layout) returns it.
    pub fn refresh_layout(&mut self, font_cx: &mut FontContext, layout_cx: &mut LayoutContext<T>) {
        self.editor.refresh_layout(font_cx, layout_cx);
    }

    /// The layout of the displayed text, or `None` if it is out of date.
    pub fn try_layout(&self) -> Option<&Layout<T>> {
        self.editor.try_layout()
    }

    /// The rectangles of the selection, each with the index of the line it is on.
    pub fn selection_geometry(&self) -> Vec<(BoundingBox, usize)> {
        self.editor.selection_geometry()
    }

    /// The rectangle of a caret of width `size`, or `None` when the caret is hidden.
    pub fn cursor_geometry(&self, size: f32) -> Option<BoundingBox> {
        self.editor.cursor_geometry(size)
    }
}

/// A [`TextEditor`] borrowed with the contexts that editing and selection changes need.
pub struct TextEditorDriver<'a, T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    editor: &'a mut TextEditor<T>,
    font_cx: &'a mut FontContext,
    layout_cx: &'a mut LayoutContext<T>,
}

/// Methods that forward to the [`parley::PlainEditorDriver`] method of the same name. These
/// only move the caret or change the selection, which is the same on masked text as on the value:
/// each bullet is one cluster.
macro_rules! forward {
    ($($(#[$doc:meta])+ $name:ident($($arg:ident: $ty:ty),*);)+) => {
        $(
            $(#[$doc])+
            pub fn $name(&mut self, $($arg: $ty),*) {
                self.plain().$name($($arg),*);
            }
        )+
    };
}

/// Methods that forward to the [`parley::PlainEditorDriver`] method of the same name, or to
/// another of its methods if the editor is masked.
macro_rules! forward_unless_masked {
    ($($(#[$doc:meta])+ $name:ident($($arg:ident: $ty:ty),*) else $masked:ident();)+) => {
        $(
            $(#[$doc])+
            pub fn $name(&mut self, $($arg: $ty),*) {
                if self.editor.mask.is_some() {
                    $(let _ = $arg;)*
                    self.plain().$masked();
                } else {
                    self.plain().$name($($arg),*);
                }
            }
        )+
    };
}

impl<T> TextEditorDriver<'_, T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    /// The editor being driven.
    pub fn editor(&self) -> &TextEditor<T> {
        self.editor
    }

    fn plain(&mut self) -> parley::PlainEditorDriver<'_, T> {
        self.editor.editor.driver(self.font_cx, self.layout_cx)
    }

    /// Set the selection of the [`PlainEditor`] from byte offsets in its text.
    fn select_displayed(&mut self, anchor: usize, focus: usize) {
        let mut plain = self.plain();
        let layout = plain.layout();
        let selection = Selection::new(
            Cursor::from_byte_index(layout, anchor, Affinity::Downstream),
            Cursor::from_byte_index(layout, focus, Affinity::Downstream),
        );
        plain.set_selection(selection);
    }

    /// Replace `range` of the value of a masked editor with `text`, and put the caret after it.
    /// Any IME preedit text is discarded.
    fn replace_masked(&mut self, range: Range<usize>, text: &str) {
        let Some(mask) = &mut self.editor.mask else {
            return;
        };
        if range.is_empty() && text.is_empty() && !self.editor.editor.is_composing() {
            return;
        }
        let mut value = std::mem::take(&mut mask.value);
        value.replace_range(range, text);
        *mask = Mask::new(value);
        let caret = mask.displayed_offset(range.start + text.len());
        self.editor.editor.set_text(&mask.displayed());
        self.select_displayed(caret, caret);
    }

    /// Edit a masked editor: replace the selection, or if it is a caret the range of the value
    /// that `collapsed` returns for it. Returns `false` if the editor is not masked.
    fn edit_masked(
        &mut self,
        text: &str,
        collapsed: impl FnOnce(&Mask, usize) -> Range<usize>,
    ) -> bool {
        let range = self.editor.selection_range();
        let Some(mask) = &self.editor.mask else {
            return false;
        };
        let range = if range.is_empty() {
            collapsed(mask, range.start)
        } else {
            range
        };
        self.replace_masked(range, text);
        true
    }

    // --- Masking ---

    /// Set whether the value is masked, as the value of a password field is. The value and the
    /// selection are kept, and any IME preedit text is discarded.
    pub fn set_masked(&mut self, masked: bool) {
        if masked == self.editor.is_masked() {
            return;
        }
        self.plain().clear_compose();
        let anchor = self.editor.selection_anchor();
        let focus = self.editor.selection_focus();
        let (anchor, focus) = if masked {
            let mask = Mask::new(self.editor.editor.raw_text().to_string());
            self.editor.editor.set_text(&mask.displayed());
            let offsets = (mask.displayed_offset(anchor), mask.displayed_offset(focus));
            self.editor.mask = Some(mask);
            offsets
        } else {
            let mask = self.editor.mask.take().unwrap();
            self.editor.editor.set_text(&mask.value);
            (anchor, focus)
        };
        self.select_displayed(anchor, focus);
    }

    // --- Editing ---

    /// Insert `text` at the caret, or replace the selection with it.
    pub fn insert_or_replace_selection(&mut self, text: &str) {
        if !self.edit_masked(text, |_, caret| Range::from(caret..caret)) {
            self.plain().insert_or_replace_selection(text);
        }
    }

    /// Delete the selection.
    pub fn delete_selection(&mut self) {
        self.insert_or_replace_selection("");
    }

    /// Delete the selection, or the cluster after the caret.
    pub fn delete(&mut self) {
        if !self.edit_masked("", |mask, caret| {
            Range::from(caret..mask.next_boundary(caret))
        }) {
            self.plain().delete();
        }
    }

    /// Delete the selection, or up to the next word boundary. A masked value is a single word.
    pub fn delete_word(&mut self) {
        if !self.edit_masked("", |mask, caret| Range::from(caret..mask.value.len())) {
            self.plain().delete_word();
        }
    }

    /// Delete the selection, or the cluster before the caret.
    ///
    /// In a masked editor this always deletes a whole grapheme cluster, so that one bullet
    /// goes. Otherwise it deletes a single character of most clusters, such as only the accent
    /// of an accented letter.
    pub fn backdelete(&mut self) {
        if !self.edit_masked("", |mask, caret| {
            Range::from(mask.previous_boundary(caret)..caret)
        }) {
            self.plain().backdelete();
        }
    }

    /// Delete the selection, or back to the previous word boundary. A masked value is a single
    /// word.
    pub fn backdelete_word(&mut self) {
        if !self.edit_masked("", |_, caret| Range::from(0..caret)) {
            self.plain().backdelete_word();
        }
    }

    // --- IME ---

    /// Set the IME preedit text, replacing the selection or the previous preedit text.
    /// `cursor` is a byte range in `text`, or `None` to hide the caret.
    ///
    /// A masked editor displays the preedit text as bullets too.
    pub fn set_compose(&mut self, text: &str, cursor: Option<(usize, usize)>) {
        if !self.editor.is_masked() {
            self.plain().set_compose(text, cursor);
            return;
        }
        // Starting to compose replaces the selection, which has to go from the value as well.
        if !self.editor.is_composing() {
            self.edit_masked("", |_, caret| Range::from(caret..caret));
        }
        let preedit = Mask::new(text.to_string());
        let cursor = cursor.map(|(start, end)| {
            (
                preedit.displayed_offset(start),
                preedit.displayed_offset(end),
            )
        });
        self.plain().set_compose(&preedit.displayed(), cursor);
    }

    forward! {
        /// Remove the IME preedit text.
        clear_compose();
    }

    /// Delete up to `before_bytes` of the value before the selection and up to `after_bytes`
    /// after it, keeping the selection and any IME preedit text. A side that would end inside a
    /// character is left alone. Returns whether anything was deleted.
    pub fn delete_surrounding(&mut self, before_bytes: usize, after_bytes: usize) -> bool {
        // Preedit text is not part of the value: the place it will be inserted acts as the caret.
        let (anchor, focus) = match self.editor.editor.raw_compose() {
            Some(compose) => {
                let caret = self.editor.value_offset(compose.start);
                (caret, caret)
            }
            None => (
                self.editor.selection_anchor(),
                self.editor.selection_focus(),
            ),
        };
        let selection = Range::from(anchor.min(focus)..anchor.max(focus));

        let value = self.editor.text();
        let start = clamped_char_boundary(&value, selection.start.saturating_sub(before_bytes))
            .unwrap_or(selection.start);
        let end = clamped_char_boundary(&value, selection.end.saturating_add(after_bytes))
            .unwrap_or(selection.end);
        if start == selection.start && end == selection.end {
            return false;
        }

        let mut value = value.into_owned();
        value.replace_range(selection.end..end, "");
        value.replace_range(start..selection.start, "");
        let shift = selection.start - start;
        self.set_value_keeping_preedit(value, anchor - shift, focus - shift);
        true
    }

    /// Replace the value and select `anchor..focus` of it. Any IME preedit text is kept, with
    /// its cursor, and inserted at `anchor`.
    fn set_value_keeping_preedit(&mut self, value: String, anchor: usize, focus: usize) {
        let plain = &self.editor.editor;
        let preedit = plain.raw_compose().clone().map(|compose| {
            let selection = plain.raw_selection();
            let offset = |index: usize| index.clamp(compose.start, compose.end) - compose.start;
            let cursor = (
                offset(selection.anchor().index()),
                offset(selection.focus().index()),
            );
            (plain.raw_text()[compose].to_string(), cursor)
        });

        let (mut displayed, anchor, focus) = if self.editor.is_masked() {
            let mask = Mask::new(value);
            let displayed = mask.displayed();
            let (anchor, focus) = (mask.displayed_offset(anchor), mask.displayed_offset(focus));
            self.editor.mask = Some(mask);
            (displayed, anchor, focus)
        } else {
            (value, anchor, focus)
        };

        let Some((preedit, (cursor_anchor, cursor_focus))) = preedit else {
            self.editor.editor.set_text(&displayed);
            self.select_displayed(anchor, focus);
            return;
        };
        displayed.insert_str(anchor, &preedit);
        // Set the preedit range directly rather than with `set_compose`, so that it stays exact
        // even if the edit joined two grapheme clusters, and the cursor stays hidden or shown.
        let mut plain = self.plain();
        plain.editor.set_text(&displayed);
        plain.set_compose_byte_range(anchor, anchor + preedit.len());
        plain.select_byte_range(anchor + cursor_anchor, anchor + cursor_focus);
    }

    // --- Moving the caret ---
    forward! {
        /// Move the caret to a point in layout coordinates.
        move_to_point(x: f32, y: f32);
        /// Move the caret to the start of the text.
        move_to_text_start();
        /// Move the caret to the start of the line as broken by newlines.
        move_to_hard_line_start();
        /// Move the caret to the start of the line as laid out.
        move_to_line_start();
        /// Move the caret to the end of the text.
        move_to_text_end();
        /// Move the caret to the end of the line as broken by newlines.
        move_to_hard_line_end();
        /// Move the caret to the end of the line as laid out.
        move_to_line_end();
        /// Move the caret up a line.
        move_up();
        /// Move the caret down a line.
        move_down();
        /// Move the caret one cluster to the left.
        move_left();
        /// Move the caret one cluster to the right.
        move_right();
    }
    forward_unless_masked! {
        /// Move the caret to the word boundary on its left. A masked value is a single word.
        move_word_left() else move_to_hard_line_start();
        /// Move the caret to the word boundary on its right. A masked value is a single word.
        move_word_right() else move_to_hard_line_end();
    }

    // --- Changing the selection ---
    forward! {
        /// Select all of the text.
        select_all();
        /// Collapse the selection to a caret at its focus.
        collapse_selection();
        /// Extend the selection to the start of the text.
        select_to_text_start();
        /// Extend the selection to the start of the line as broken by newlines.
        select_to_hard_line_start();
        /// Extend the selection to the start of the line as laid out.
        select_to_line_start();
        /// Extend the selection to the end of the text.
        select_to_text_end();
        /// Extend the selection to the end of the line as broken by newlines.
        select_to_hard_line_end();
        /// Extend the selection to the end of the line as laid out.
        select_to_line_end();
        /// Extend the selection up a line.
        select_up();
        /// Extend the selection down a line.
        select_down();
        /// Extend the selection one cluster to the left.
        select_left();
        /// Extend the selection one cluster to the right.
        select_right();
        /// Select the line, as broken by newlines, at a point in layout coordinates.
        select_hard_line_at_point(x: f32, y: f32);
        /// Extend the selection to a point in layout coordinates, as a drag does.
        extend_selection_to_point(x: f32, y: f32);
        /// Extend the selection to a point in layout coordinates, as a shift-click does.
        shift_click_extension(x: f32, y: f32);
    }
    forward_unless_masked! {
        /// Extend the selection to the word boundary on its left. A masked value is a single
        /// word.
        select_word_left() else select_to_hard_line_start();
        /// Extend the selection to the word boundary on its right. A masked value is a single
        /// word.
        select_word_right() else select_to_hard_line_end();
        /// Select the word at a point in layout coordinates. A masked value is a single word.
        select_word_at_point(x: f32, y: f32) else select_all();
    }

    /// Select a byte range of [`TextEditor::raw_text`]. Offsets that are not on a character
    /// boundary are ignored.
    ///
    /// In a masked editor, an offset inside a grapheme cluster selects to the end of that
    /// cluster, and any IME preedit text is discarded.
    pub fn select_byte_range(&mut self, start: usize, end: usize) {
        let Some(mask) = &self.editor.mask else {
            self.plain().select_byte_range(start, end);
            return;
        };
        if mask.value.is_char_boundary(start) && mask.value.is_char_boundary(end) {
            let (start, end) = (mask.displayed_offset(start), mask.displayed_offset(end));
            let mut plain = self.plain();
            plain.clear_compose();
            plain.select_byte_range(start, end);
        }
    }

    /// Bring the layout up to date.
    pub fn refresh_layout(&mut self) {
        self.editor
            .editor
            .refresh_layout(self.font_cx, self.layout_cx);
    }
}
