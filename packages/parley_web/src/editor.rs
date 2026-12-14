//! An editable text field: a [`PlainEditor`] behind an interface that works in terms of the
//! field's value.

use std::borrow::Cow;
use std::fmt::Debug;
use std::ops::Range;

use parley::{
    Alignment, BaseDirection, BoundingBox, Brush, FontContext, Layout, LayoutContext, PlainEditor,
    StyleSet,
};

/// The text editor of a form control.
///
/// This owns a Parley [`PlainEditor`] and is the only thing that touches it. Text and selection
/// offsets are in terms of the field's value, which is what scripts and form submission see.
/// The layout and the caret and selection geometry describe the text as it is displayed.
#[derive(Clone, Debug)]
pub struct TextEditor<T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    editor: PlainEditor<T>,
}

impl<T> TextEditor<T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    /// Create an empty editor with the default font size `font_size`.
    pub fn new(font_size: f32) -> Self {
        Self {
            editor: PlainEditor::new(font_size),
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
        if self.editor.is_composing() {
            Cow::Owned(self.editor.text().to_string())
        } else {
            Cow::Borrowed(self.editor.raw_text())
        }
    }

    /// The value including any IME preedit text. Selection offsets index into this.
    pub fn raw_text(&self) -> &str {
        self.editor.raw_text()
    }

    /// Replace the value, keeping the selection where it is (clamped to the new text).
    pub fn set_text(&mut self, text: &str) {
        self.editor.set_text(text);
    }

    /// Whether the IME is composing: [`raw_text`](Self::raw_text) contains preedit text.
    pub fn is_composing(&self) -> bool {
        self.editor.is_composing()
    }

    // --- Selection ---

    /// The selected byte range of [`raw_text`](Self::raw_text), start before end.
    pub fn selection_range(&self) -> Range<usize> {
        self.editor.raw_selection().text_range()
    }

    /// The byte offset in [`raw_text`](Self::raw_text) where the selection was started.
    pub fn selection_anchor(&self) -> usize {
        self.editor.raw_selection().anchor().index()
    }

    /// The byte offset in [`raw_text`](Self::raw_text) of the moving end of the selection,
    /// which is where the caret is.
    pub fn selection_focus(&self) -> usize {
        self.editor.raw_selection().focus().index()
    }

    /// Whether the selection is a caret.
    pub fn selection_is_collapsed(&self) -> bool {
        self.editor.raw_selection().is_collapsed()
    }

    /// The selected text, or `None` when nothing is selected or the IME is composing.
    pub fn selected_text(&self) -> Option<&str> {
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

/// Methods that forward to the [`parley::PlainEditorDriver`] method of the same name.
macro_rules! forward {
    ($($(#[$doc:meta])+ $name:ident($($arg:ident: $ty:ty),*);)+) => {
        $(
            $(#[$doc])+
            pub fn $name(&mut self, $($arg: $ty),*) {
                self.editor
                    .editor
                    .driver(self.font_cx, self.layout_cx)
                    .$name($($arg),*);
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

    // --- Editing ---
    forward! {
        /// Insert `text` at the caret, or replace the selection with it.
        insert_or_replace_selection(text: &str);
        /// Delete the selection.
        delete_selection();
        /// Delete the selection, or the cluster after the caret.
        delete();
        /// Delete the selection, or up to the next word boundary.
        delete_word();
        /// Delete the selection, or the cluster before the caret.
        backdelete();
        /// Delete the selection, or back to the previous word boundary.
        backdelete_word();
    }

    // --- IME ---
    forward! {
        /// Set the IME preedit text, replacing the selection or the previous preedit text.
        /// `cursor` is a byte range in `text`, or `None` to hide the caret.
        set_compose(text: &str, cursor: Option<(usize, usize)>);
        /// Remove the IME preedit text.
        clear_compose();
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
        /// Move the caret to the word boundary on its left.
        move_word_left();
        /// Move the caret to the word boundary on its right.
        move_word_right();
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
        /// Extend the selection to the word boundary on its left.
        select_word_left();
        /// Extend the selection to the word boundary on its right.
        select_word_right();
        /// Select the word at a point in layout coordinates.
        select_word_at_point(x: f32, y: f32);
        /// Select the line, as broken by newlines, at a point in layout coordinates.
        select_hard_line_at_point(x: f32, y: f32);
        /// Extend the selection to a point in layout coordinates, as a drag does.
        extend_selection_to_point(x: f32, y: f32);
        /// Extend the selection to a point in layout coordinates, as a shift-click does.
        shift_click_extension(x: f32, y: f32);
        /// Select a byte range of [`TextEditor::raw_text`]. Offsets that are not on a
        /// character boundary are ignored.
        select_byte_range(start: usize, end: usize);
    }

    /// Bring the layout up to date.
    pub fn refresh_layout(&mut self) {
        self.editor
            .editor
            .refresh_layout(self.font_cx, self.layout_cx);
    }
}
