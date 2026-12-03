use blitz_traits::{
    events::{BlitzImeEvent, BlitzKeyEvent},
    shell::ShellProvider,
};
use keyboard_types::{Key, Modifiers, NamedKey};

use crate::text::{Edit, EditorMetrics, Motion, TTextEditor as _, TextInputDriver, backend};
use crate::util::ACTION_MOD;

pub use crate::text::TextLayout;

pub use crate::text::{InlineContent, InlineTextHit, TextOffsetMap};

// TODO: support keypress events
pub enum GeneratedTextInputEvent {
    Input,
    Select,
    PreEditChange,
    Submit,
}

#[derive(Clone)]
pub struct TextInputData {
    /// The text backend's editor
    pub editor: Box<backend::TextEditor>,
    /// Whether the input is a singleline or multiline input
    pub is_multiline: bool,
    /// The scroll offset of the text content within the input, in CSS (unscaled) pixels.
    ///
    /// For single-line inputs this is a horizontal offset; for multi-line inputs it is a
    /// vertical offset. It is kept up to date so that the caret remains visible within the
    /// input's content box.
    pub scroll_offset: f32,
    /// Offset (in physical CSS px) of the unrounded content box origin from the rounded one in
    /// `final_layout`. Paint draws text from the unrounded origin so that it keeps its sub-pixel
    /// position while box edges stay snapped. Set by the `writing-mode` layout pass; zero otherwise.
    pub content_box_subpixel_offset: taffy::Point<f32>,
}

impl TextInputData {
    pub fn new(is_multiline: bool) -> Self {
        let editor = Box::new(<backend::TextEditor as crate::text::TTextEditor>::new(
            is_multiline,
        ));
        Self {
            editor,
            is_multiline,
            scroll_offset: 0.0,
            content_box_subpixel_offset: taffy::Point::ZERO,
        }
    }

    pub(crate) fn set_scale(&mut self, scale: f32) {
        self.editor.set_scale(scale);
    }

    /// Sets the editor's wrap width in CSS pixels.
    pub(crate) fn set_wrap_width(&mut self, width: Option<f32>) {
        self.editor.set_width(width);
    }

    /// Returns the CSS-pixel offset that centers a single line in the content box.
    pub(crate) fn vertical_centering_offset(&self, content_box_height: f32) -> f32 {
        if self.is_multiline {
            return 0.0;
        }
        self.editor.metrics().map_or(0.0, |metrics| {
            ((content_box_height - metrics.size.height as f32) / 2.0).max(0.0)
        })
    }

    /// Handles a click at a CSS-pixel point relative to the scrolled text origin.
    pub(crate) fn click_at_point(
        &mut self,
        cx: &mut backend::TextContext,
        point: taffy::Point<f32>,
        click_count: u16,
        shift: bool,
    ) {
        let (x, y) = (point.x, point.y);
        let edit = match click_count {
            1 if shift => Edit::ShiftClickExtension(x, y),
            1 => Edit::MoveToPoint(x, y),
            2 => Edit::SelectWordAtPoint(x, y),
            _ => Edit::SelectHardLineAtPoint(x, y),
        };
        self.editor.edit(cx, edit);
    }

    /// Extends a drag selection to a CSS-pixel point relative to the scrolled text origin.
    pub(crate) fn extend_selection_to_point(
        &mut self,
        cx: &mut backend::TextContext,
        point: taffy::Point<f32>,
    ) {
        self.editor
            .edit(cx, Edit::ExtendSelectionToPoint(point.x, point.y));
    }

    /// Sets the text, and lays it out again where it changed.
    pub(crate) fn set_text(&mut self, cx: &mut backend::TextContext, text: &str) {
        self.editor.set_text(text);
        self.editor.refresh(cx);
    }

    /// The laid-out text size in CSS pixels, if the editor's layout is up to date.
    pub fn metrics(&self) -> Option<taffy::Size<f32>> {
        let EditorMetrics { size, .. } = self.editor.metrics()?;
        Some(taffy::Size {
            width: size.width as f32,
            height: size.height as f32,
        })
    }

    /// Recompute [`Self::scroll_offset`] so that the caret stays visible within the input's
    /// content box.
    ///
    /// `content_box_width` and `content_box_height` are the dimensions of the input's content
    /// box in CSS (unscaled) pixels.
    pub fn clamp_scroll_offset(&mut self, content_box_width: f32, content_box_height: f32) {
        // The caret is in device pixels, which we convert into CSS pixels to match the text's
        // size, `scroll_offset` and the content box.
        let Some(EditorMetrics { size, scale }) = self.editor.metrics() else {
            return;
        };

        // The caret geometry relative to the start of the text content.
        let Some(caret) = self.editor.caret_rect() else {
            return;
        };

        // Caret bounds and content/viewport extents along the scrolling axis (CSS pixels).
        let (caret_start, caret_end, content, viewport) = if self.is_multiline {
            (
                caret.y0 as f32 / scale,
                caret.y1 as f32 / scale,
                size.height as f32,
                content_box_height,
            )
        } else {
            (
                caret.x0 as f32 / scale,
                caret.x1 as f32 / scale,
                size.width as f32,
                content_box_width,
            )
        };

        let mut offset = self.scroll_offset;

        // Scroll so that both edges of the caret are within the visible region.
        if caret_end > offset + viewport {
            offset = caret_end - viewport;
        }
        if caret_start < offset {
            offset = caret_start;
        }

        // Never scroll past the content, and never scroll into negative space. The content
        // extent includes the caret so that a caret at the very end remains fully visible
        // (its rendered width extends slightly past the text).
        let max_offset = (content.max(caret_end) - viewport).max(0.0);
        self.scroll_offset = offset.clamp(0.0, max_offset);
    }

    /// The maximum valid value of [`Self::scroll_offset`] (in CSS pixels) given the input's
    /// content box, i.e. the extent by which the text content overflows the content box along
    /// the input's scroll axis.
    ///
    /// `content_box_width` and `content_box_height` are the dimensions of the input's content
    /// box in CSS (unscaled) pixels.
    pub fn max_scroll_offset(&self, content_box_width: f32, content_box_height: f32) -> f32 {
        let Some(EditorMetrics { size, .. }) = self.editor.metrics() else {
            return 0.0;
        };
        let (content, viewport) = if self.is_multiline {
            (size.height as f32, content_box_height)
        } else {
            (size.width as f32, content_box_width)
        };
        (content - viewport).max(0.0)
    }

    /// Scroll the input's text content by `delta` CSS pixels along its scroll axis (horizontal
    /// for single-line inputs, vertical for multi-line inputs), clamping to the scrollable
    /// range.
    ///
    /// Returns the portion of `delta` that could not be consumed (because the input was already
    /// scrolled to its limit), so the caller can bubble it up to an ancestor scroller.
    pub fn scroll_by(
        &mut self,
        delta: f32,
        content_box_width: f32,
        content_box_height: f32,
    ) -> f32 {
        let max_offset = self.max_scroll_offset(content_box_width, content_box_height);
        if max_offset <= 0.0 {
            return delta;
        }

        // Match the sign convention used for block scrolling: a positive delta decreases the
        // scroll offset.
        let new_offset = (self.scroll_offset - delta).clamp(0.0, max_offset);
        let consumed = self.scroll_offset - new_offset;
        self.scroll_offset = new_offset;
        delta - consumed
    }

    pub(crate) fn apply_keypress_event(
        &mut self,
        cx: &mut backend::TextContext,
        shell_provider: &dyn ShellProvider,
        event: BlitzKeyEvent,
    ) -> Option<GeneratedTextInputEvent> {
        // Do nothing if it is a keyup event
        if !event.state.is_pressed() {
            return None;
        }

        let mods = event.modifiers;
        let shift = mods.contains(Modifiers::SHIFT);
        let action_mod = mods.contains(ACTION_MOD);

        let is_multiline = self.is_multiline;
        let mut driver = TextInputDriver {
            editor: &mut self.editor,
            cx,
        };
        match event.key {
            Key::Character(c) if action_mod && matches!(c.as_str(), "c" | "x" | "v") => {
                match c.to_lowercase().as_str() {
                    // Copying leaves the value as it was: no `input` event.
                    "c" => {
                        if let Some(text) = driver.editor.selected_text() {
                            let _ = shell_provider.set_clipboard_text(text.to_owned());
                        }
                        return None;
                    }
                    // A cut is an edit only when it removed something.
                    "x" => {
                        let text = driver.editor.selected_text()?;
                        let _ = shell_provider.set_clipboard_text(text.to_owned());
                        driver.edit(Edit::DeleteSelection)
                    }
                    "v" => {
                        let _ = shell_provider.request_clipboard_text();
                        return None;
                    }
                    _ => unreachable!(),
                }

                return Some(GeneratedTextInputEvent::Input);
            }
            Key::Character(c) if action_mod && matches!(c.to_lowercase().as_str(), "a") => {
                if shift {
                    driver.edit(Edit::CollapseSelection)
                } else {
                    driver.edit(Edit::SelectAll)
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if action_mod {
                    if shift {
                        driver.edit(Edit::Extend(Motion::WordLeft))
                    } else {
                        driver.edit(Edit::Move(Motion::WordLeft))
                    }
                } else if shift {
                    driver.edit(Edit::Extend(Motion::Left))
                } else {
                    driver.edit(Edit::Move(Motion::Left))
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowRight) => {
                if action_mod {
                    if shift {
                        driver.edit(Edit::Extend(Motion::WordRight))
                    } else {
                        driver.edit(Edit::Move(Motion::WordRight))
                    }
                } else if shift {
                    driver.edit(Edit::Extend(Motion::Right))
                } else {
                    driver.edit(Edit::Move(Motion::Right))
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowUp) => {
                if shift {
                    driver.edit(Edit::Extend(Motion::Up))
                } else {
                    driver.edit(Edit::Move(Motion::Up))
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowDown) => {
                if shift {
                    driver.edit(Edit::Extend(Motion::Down))
                } else {
                    driver.edit(Edit::Move(Motion::Down))
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::Home) => {
                if action_mod {
                    if shift {
                        driver.edit(Edit::Extend(Motion::TextStart))
                    } else {
                        driver.edit(Edit::Move(Motion::TextStart))
                    }
                } else if shift {
                    driver.edit(Edit::Extend(Motion::LineStart))
                } else {
                    driver.edit(Edit::Move(Motion::LineStart))
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::End) => {
                if action_mod {
                    if shift {
                        driver.edit(Edit::Extend(Motion::TextEnd))
                    } else {
                        driver.edit(Edit::Move(Motion::TextEnd))
                    }
                } else if shift {
                    driver.edit(Edit::Extend(Motion::LineEnd))
                } else {
                    driver.edit(Edit::Move(Motion::LineEnd))
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::Delete) => {
                if action_mod {
                    driver.edit(Edit::DeleteWord)
                } else {
                    driver.edit(Edit::Delete)
                }
                return Some(GeneratedTextInputEvent::Input);
            }

            // On macOS this is handled by the apple standard keybindings
            #[cfg(not(target_os = "macos"))]
            Key::Named(NamedKey::Backspace) => {
                if action_mod {
                    driver.edit(Edit::BackdeleteWord)
                } else {
                    driver.edit(Edit::Backdelete)
                }
                return Some(GeneratedTextInputEvent::Input);
            }

            Key::Character(c) if c == "\n" => {
                if is_multiline {
                    driver.edit(Edit::Insert("\n"));
                    return Some(GeneratedTextInputEvent::Input);
                } else {
                    return Some(GeneratedTextInputEvent::Submit);
                }
            }
            Key::Named(NamedKey::Enter) => {
                if is_multiline {
                    driver.edit(Edit::Insert("\n"));
                    return Some(GeneratedTextInputEvent::Input);
                } else {
                    return Some(GeneratedTextInputEvent::Submit);
                }
            }
            Key::Character(s)
                if !mods.contains(Modifiers::CONTROL) && !mods.contains(Modifiers::META) =>
            {
                driver.edit(Edit::Insert(&s));
                return Some(GeneratedTextInputEvent::Input);
            }
            _ => {}
        };

        None
    }

    pub(crate) fn apply_apple_standard_keybinding(
        &mut self,
        cx: &mut backend::TextContext,
        shell_provider: &dyn ShellProvider,
        command: &str,
    ) -> Option<GeneratedTextInputEvent> {
        let is_multiline = self.is_multiline;
        let mut driver = TextInputDriver {
            editor: &mut self.editor,
            cx,
        };

        match command {
            // Inserting Content

            // Inserts a backtab character.
            "insertBacktab:" => {}
            // Inserts a container break, such as a new page break.
            "insertContainerBreak:" => {}
            // Inserts a double quotation mark without substituting a curly quotation mark.
            "insertDoubleQuoteIgnoringSubstitution:" => {
                driver.edit(Edit::Insert("\""));
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a line break character.
            "insertLineBreak:" => {
                driver.edit(Edit::Insert("\n"));
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a newline character.
            "insertNewline:" => {
                if is_multiline {
                    driver.edit(Edit::Insert("\n"));
                    return Some(GeneratedTextInputEvent::Input);
                } else {
                    return Some(GeneratedTextInputEvent::Submit);
                }
            }
            // Inserts a newline character without invoking the field editor’s normal handling to end editing.
            "insertNewlineIgnoringFieldEditor:" => {
                driver.edit(Edit::Insert("\n"));
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a paragraph separator.
            "insertParagraphSeparator:" => {
                driver.edit(Edit::Insert("\n"));
                return Some(GeneratedTextInputEvent::Input);
            }
            "insertSingleQuoteIgnoringSubstitution:" => {
                driver.edit(Edit::Insert("'"));
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a tab character.
            "insertTab:" | "insertTabIgnoringFieldEditor:" => {
                // Ignore for now seeing as parley has poor support for laying out tabs
            }
            // Inserts the text you specify.
            "insertText:" => {}

            // Deleting Content

            // Deletes content moving backward from the current insertion point.
            // TODO: handle deleteBackwardByDecomposingPreviousCharacter separately
            "deleteBackward:" | "deleteBackwardByDecomposingPreviousCharacter:" => {
                driver.edit(Edit::Backdelete);
                return Some(GeneratedTextInputEvent::Input);
            }
            "deleteForward:" => {
                driver.edit(Edit::Delete);
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the beginning of the current line.
            "deleteToBeginningOfLine:" => {
                if driver.editor.is_selection_collapsed() {
                    driver.edit(Edit::Extend(Motion::LineStart));
                }
                driver.edit(Edit::DeleteSelection);
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the beginning of the current paragraph.
            "deleteToEndOfLine:" => {
                if driver.editor.is_selection_collapsed() {
                    driver.edit(Edit::Extend(Motion::LineEnd));
                }
                driver.edit(Edit::DeleteSelection);
                return Some(GeneratedTextInputEvent::Input);
            }
            "deleteToBeginningOfParagraph:" => {
                if driver.editor.is_selection_collapsed() {
                    driver.edit(Edit::Extend(Motion::HardLineStart));
                }
                driver.edit(Edit::DeleteSelection);
                return Some(GeneratedTextInputEvent::Input);
            }

            // Deletes content from the insertion point to the end of the current line.
            "deleteToEndOfParagraph:" => {
                if driver.editor.is_selection_collapsed() {
                    driver.edit(Edit::Extend(Motion::HardLineEnd));
                }
                driver.edit(Edit::DeleteSelection);
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the end of the current paragraph.
            "deleteWordBackward:" => {
                driver.edit(Edit::BackdeleteWord);
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes the word preceding the current insertion point.
            "deleteWordForward:" => {
                driver.edit(Edit::DeleteWord);
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes the current selection, placing it in a temporary buffer, such as the Clipboard.
            "yank:" => {
                if let Some(text) = driver.editor.selected_text() {
                    let _ = shell_provider.set_clipboard_text(text.to_owned());
                    driver.edit(Edit::DeleteSelection);
                    return Some(GeneratedTextInputEvent::Input);
                }
            }

            // Moving the Insertion Pointer

            // Moves the insertion pointer backward in the current content.
            "moveBackward:" => {
                driver.edit(Edit::Move(Motion::Left)); // TODO: Bidi-aware
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moves the insertion pointer down in the current content.
            "moveDown:" => {
                driver.edit(Edit::Move(Motion::Down));
                return Some(GeneratedTextInputEvent::Select);
            }
            // Moves the insertion pointer forward in the current content.
            "moveForward:" => {
                driver.edit(Edit::Move(Motion::Right));
                return Some(GeneratedTextInputEvent::Select);
            } // TODO: Bidi-aware

            // Moves the insertion pointer left in the current content.
            "moveLeft:" => {
                driver.edit(Edit::Move(Motion::Left));
                return Some(GeneratedTextInputEvent::Select);
            }
            // Moves the insertion pointer right in the current content.
            "moveRight:" => {
                driver.edit(Edit::Move(Motion::Right));
                return Some(GeneratedTextInputEvent::Select);
            }
            // Moves the insertion pointer up in the current content.
            "moveUp:" => {
                driver.edit(Edit::Move(Motion::Up));
                return Some(GeneratedTextInputEvent::Select);
            }

            // Modifying the Selection

            // Extends the selection to include the content before the current selection.
            "moveBackwardAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::Left)); // TODO: Bidi-aware
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content below the current selection.
            "moveDownAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::Down));
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content after the current selection.
            "moveForwardAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::Right)); // TODO: Bidi-aware
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content to the left of the current selection.
            "moveLeftAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::Left));
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content to the right of the current selection.
            "moveRightAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::Right));
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content above the current selection.
            "moveUpAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::Up));
                return Some(GeneratedTextInputEvent::Select);
            }

            // Changing the Selection
            "selectAll:" => {
                driver.edit(Edit::SelectAll);
                return Some(GeneratedTextInputEvent::Select);
            }
            "selectLine:" => {
                driver.edit(Edit::Select(Motion::LineStart, Motion::LineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "selectParagraph:" => {
                driver.edit(Edit::Select(Motion::HardLineStart, Motion::HardLineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "selectWord:" => {
                // TODO
            }

            // Moving the Selection in Documents
            "moveToBeginningOfDocument:" => {
                driver.edit(Edit::Move(Motion::TextStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToBeginningOfDocumentAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::TextStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfDocument:" => {
                driver.edit(Edit::Move(Motion::TextEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfDocumentAndModifySelection:" => {
                driver.edit(Edit::Move(Motion::TextEnd));
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moving the Selection in Paragraphs
            "moveParagraphBackwardAndModifySelection:" => {}
            "moveParagraphForwardAndModifySelection:" => {}
            "moveToBeginningOfParagraph:" => {
                driver.edit(Edit::Move(Motion::HardLineStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToBeginningOfParagraphAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::HardLineStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfParagraph:" => {
                driver.edit(Edit::Move(Motion::HardLineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfParagraphAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::HardLineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moving the Selection in Lines of Text
            "moveToBeginningOfLine:" => {
                driver.edit(Edit::Move(Motion::LineStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToBeginningOfLineAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::LineStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfLine:" => {
                driver.edit(Edit::Move(Motion::LineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfLineAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::LineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToLeftEndOfLine:" => {
                driver.edit(Edit::Move(Motion::TextStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToLeftEndOfLineAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::LineStart));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToRightEndOfLine:" => {
                driver.edit(Edit::Move(Motion::LineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToRightEndOfLineAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::LineEnd));
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moving the Selection by Word Boundaries
            "moveWordBackward:" => {
                driver.edit(Edit::Move(Motion::WordLeft));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordBackwardAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::WordLeft));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordForward:" => {
                driver.edit(Edit::Move(Motion::WordRight));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordForwardAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::WordRight));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordLeft:" => {
                driver.edit(Edit::Move(Motion::WordLeft));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordLeftAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::WordLeft));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordRight:" => {
                driver.edit(Edit::Move(Motion::WordRight));
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordRightAndModifySelection:" => {
                driver.edit(Edit::Extend(Motion::WordRight));
                return Some(GeneratedTextInputEvent::Select);
            }

            // Scrolling Content

            // Scrolls the content down by a page.
            "scrollPageDown:" => {}
            // Scrolls the content up by a page.
            "scrollPageUp:" => {}
            // Scrolls the content down by a line.
            "scrollLineDown:" => {}
            // Scrolls the content up by a line.
            "scrollLineUp:" => {}
            // Scrolls the content to the beginning of the document.
            "scrollToBeginningOfDocument:" => {}
            // Scrolls the content to the end of the document.
            "scrollToEndOfDocument:" => {}
            // Moves the visible content region down by a page.
            "pageDown:" => {}
            // Moves the visible content region up by a page.
            "pageUp:" => {}
            // Moves the visible content region down by a page, and extends the current selection.
            "pageDownAndModifySelection:" => {}
            // Moves the visible content region up by a page, and extends the current selection.
            "pageUpAndModifySelection:" => {}
            // Moves the visible content region so the current selection is visually centered.
            "centerSelectionInVisibleArea:" => {}

            // Transposing Elements

            // Transposes the content around the current selection.
            "transpose:" => {}
            // Transposes the words around the current selection.
            "transposeWords:" => {}

            // Indenting Content
            // Indents the content at the current selection.
            "indent:" => {}

            // Canceling Operations
            // Cancels the current operation.
            "cancelOperation:" => {}

            // Supporting QuickLook
            // Invokes QuickLook to preview the current selection.
            "quickLookPreviewItems:" => {}

            // Supporting Writing Directions
            "makeBaseWritingDirectionLeftToRight:" => {}
            "makeBaseWritingDirectionNatural:" => {}
            "makeBaseWritingDirectionRightToLeft:" => {}
            "makeTextWritingDirectionLeftToRight:" => {}
            "makeTextWritingDirectionNatural:" => {}
            "makeTextWritingDirectionRightToLeft:" => {}

            // Changing Capitalization
            "capitalizeWord:" => {}
            "changeCaseOfLetter:" => {}
            "lowercaseWord:" => {}
            "uppercaseWord:" => {}

            // Supporting Marked Selections
            "setMark:" => {}
            "selectToMark:" => {}
            "deleteToMark:" => {}
            "swapWithMark:" => {}

            // Supporting Autocomplete
            "complete:" => {}

            // Instance Methods
            "showContextMenuForSelection:" => {}

            // Unknown command
            _ => {}
        };

        None
    }

    pub(crate) fn apply_ime_event(
        &mut self,
        cx: &mut backend::TextContext,
        event: BlitzImeEvent,
    ) -> Option<GeneratedTextInputEvent> {
        let mut driver = TextInputDriver {
            editor: &mut self.editor,
            cx,
        };

        match event {
            BlitzImeEvent::Enabled => {
                // Do nothing
                None
            }
            BlitzImeEvent::Disabled => {
                driver.edit(Edit::ClearCompose);
                Some(GeneratedTextInputEvent::PreEditChange)
            }
            BlitzImeEvent::Commit(text) => {
                driver.edit(Edit::ClearCompose);
                driver.edit(Edit::Insert(&text));
                Some(GeneratedTextInputEvent::Input)
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                if text.is_empty() {
                    driver.edit(Edit::ClearCompose);
                } else {
                    driver.edit(Edit::SetCompose(&text, cursor));
                }
                Some(GeneratedTextInputEvent::PreEditChange)
            }
            BlitzImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => {
                let _ = before_bytes;
                let _ = after_bytes;
                // TODO
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{TTextContext as _, backend};

    #[test]
    fn ime_commit_replaces_preedit() {
        for committed in ["完成", ""] {
            for cursor in [Some((3, 3)), None] {
                let mut input = TextInputData::new(false);
                let mut text_ctx = backend::TextContext::new(Some(backend::FontContext::default()));
                input.apply_ime_event(&mut text_ctx, BlitzImeEvent::Preedit("仮".into(), cursor));
                input.apply_ime_event(&mut text_ctx, BlitzImeEvent::Commit(committed.into()));
                assert_eq!(input.editor.raw_text(), committed);
                input.apply_ime_event(&mut text_ctx, BlitzImeEvent::Disabled);
                assert_eq!(input.editor.raw_text(), committed);
            }
        }
    }

    #[test]
    fn ime_commit_without_preedit() {
        let mut input = TextInputData::new(false);
        input.apply_ime_event(
            &mut backend::TextContext::new(Some(backend::FontContext::default())),
            BlitzImeEvent::Commit("text".into()),
        );
        assert_eq!(input.editor.raw_text(), "text");
    }
}

#[cfg(test)]
mod scroll_tests {
    use blitz_traits::node_id::NodeId;

    use super::TextInputData;
    use crate::text::{Edit, Motion, TTextContext as _, TTextEditor as _, backend};

    /// Build a [`TextInputData`] with the given text laid out at scale 1.0.
    fn make_input(cx: &mut backend::TextContext, is_multiline: bool, text: &str) -> TextInputData {
        let mut data = TextInputData::new(is_multiline);
        data.editor.set_style(NodeId::from_u64(1), None, 1.0);
        data.editor.set_text(text);
        data.editor.refresh(cx);
        data
    }

    fn context() -> backend::TextContext {
        backend::TextContext::new(Some(backend::FontContext::default()))
    }

    #[test]
    fn short_text_does_not_scroll() {
        let mut cx = context();
        let mut data = make_input(&mut cx, false, "hi");
        // A wide content box that comfortably fits the text.
        data.clamp_scroll_offset(1000.0, 100.0);
        assert_eq!(data.scroll_offset, 0.0);
    }

    #[test]
    fn single_line_scrolls_to_follow_caret() {
        let mut cx = context();
        let text = "the quick brown fox jumps over the lazy dog repeatedly and at length";
        let mut data = make_input(&mut cx, false, text);
        let content_box_width = 40.0;
        let content_box_height = 20.0;

        // Caret at the end of a string that overflows a narrow input should scroll right.
        data.editor.edit(&mut cx, Edit::Move(Motion::TextEnd));
        data.clamp_scroll_offset(content_box_width, content_box_height);

        let layout_width = data.editor.metrics().unwrap().size.width as f32;
        if layout_width > content_box_width {
            assert!(
                data.scroll_offset > 0.0,
                "expected horizontal scroll for overflowing single-line input"
            );
            // The caret must be within the visible region after scrolling.
            let caret = data.editor.caret_rect().unwrap();
            assert!(caret.x1 as f32 <= data.scroll_offset + content_box_width + 0.5);
            assert!(caret.x0 as f32 >= data.scroll_offset - 0.5);
        }

        // Moving the caret back to the start should reset the scroll offset.
        data.editor.edit(&mut cx, Edit::Move(Motion::TextStart));
        data.clamp_scroll_offset(content_box_width, content_box_height);
        assert_eq!(data.scroll_offset, 0.0);
    }

    #[test]
    fn multiline_scrolls_vertically_not_horizontally() {
        let mut cx = context();
        let text = (0..40)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut data = make_input(&mut cx, true, &text);
        // Constrain the width so wrapping is well-defined.
        data.editor.set_width(Some(200.0));
        data.editor.refresh(&mut cx);

        let content_box_width = 200.0;
        let content_box_height = 30.0;

        data.editor.edit(&mut cx, Edit::Move(Motion::TextEnd));
        data.clamp_scroll_offset(content_box_width, content_box_height);

        let layout_height = data.editor.metrics().unwrap().size.height as f32;
        if layout_height > content_box_height {
            assert!(
                data.scroll_offset > 0.0,
                "expected vertical scroll for overflowing multi-line input"
            );
        }
    }

    #[test]
    fn scroll_by_clamps_and_bubbles() {
        let mut cx = context();
        let text = (0..40)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut data = make_input(&mut cx, true, &text);
        data.editor.set_width(Some(200.0));
        data.editor.refresh(&mut cx);

        let content_box_width = 200.0;
        let content_box_height = 30.0;
        let max = data.max_scroll_offset(content_box_width, content_box_height);
        assert!(max > 0.0, "test text should overflow the content box");

        // Scrolling up (positive delta decreases offset) while already at the top is a no-op and
        // the whole delta bubbles.
        assert_eq!(data.scroll_offset, 0.0);
        let bubbled = data.scroll_by(15.0, content_box_width, content_box_height);
        assert_eq!(data.scroll_offset, 0.0);
        assert_eq!(bubbled, 15.0);

        // Scrolling down moves the offset and consumes the delta.
        let bubbled = data.scroll_by(-10.0, content_box_width, content_box_height);
        assert_eq!(data.scroll_offset, 10.0);
        assert_eq!(bubbled, 0.0);

        // Scrolling past the end clamps to the maximum and bubbles the remainder. Starting at
        // offset 10 with max headroom of `max - 10`, a delta of `-(max + 100)` consumes
        // `max - 10` and bubbles the rest (`-110`).
        let bubbled = data.scroll_by(-(max + 100.0), content_box_width, content_box_height);
        assert_eq!(data.scroll_offset, max);
        assert!((bubbled - (-110.0)).abs() < 1e-3);
    }

    #[test]
    fn single_line_does_not_scroll_when_text_fits() {
        let mut cx = context();
        let mut data = make_input(&mut cx, false, "hi");
        // Wide content box; nothing to scroll, so all delta bubbles.
        let bubbled = data.scroll_by(-50.0, 1000.0, 100.0);
        assert_eq!(data.scroll_offset, 0.0);
        assert_eq!(bubbled, -50.0);
    }
}
