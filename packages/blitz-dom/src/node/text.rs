use blitz_traits::{
    SmolStr,
    events::{
        BlitzBeforeInputEvent, BlitzImeEvent, BlitzInputType, BlitzKeyEvent, BlitzSelectEvent,
        BlitzSelectionDirection,
    },
};
use keyboard_types::{Key, Modifiers, NamedKey};
use parley::{FontContext, LayoutContext};
use parley_web::TextEditor;
use smallvec::SmallVec;
use std::range::Range;

use crate::text::parley::TextBrush;
use crate::util::ACTION_MOD;

pub enum GeneratedTextInputEvent {
    BeforeInput(BlitzBeforeInputEvent),
    Input,
    Select,
    PreEditChange,
    CompositionStart,
    CompositionUpdate(String),
    CompositionEnd(String),
    Submit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompositionState {
    Idle,
    Composing,
    // An empty preedit may precede a commit or cancel the current composition.
    PendingEnd,
}

#[derive(PartialEq, Eq)]
pub(crate) struct TextSelectionEndpoints {
    anchor: usize,
    focus: usize,
}

pub struct TextInputData {
    /// The editor holding the input's value, selection and text layout
    pub editor: Box<TextEditor<TextBrush>>,
    composition_state: CompositionState,
    wrap_width: Option<f32>,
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

// FIXME: Implement Clone for PlainEditor
impl Clone for TextInputData {
    fn clone(&self) -> Self {
        TextInputData::new(self.is_multiline)
    }
}

impl TextInputData {
    pub fn new(is_multiline: bool) -> Self {
        let editor = Box::new(TextEditor::new(16.0));
        Self {
            editor,
            composition_state: CompositionState::Idle,
            wrap_width: None,
            is_multiline,
            scroll_offset: 0.0,
            content_box_subpixel_offset: taffy::Point::ZERO,
        }
    }

    /// Whether an IME composition is in progress.
    pub fn is_composing(&self) -> bool {
        self.composition_state != CompositionState::Idle
    }

    pub(crate) fn finish_pending_composition(&mut self) -> bool {
        if self.composition_state != CompositionState::PendingEnd {
            return false;
        }
        self.composition_state = CompositionState::Idle;
        true
    }

    pub(crate) fn selection_endpoints(&self) -> TextSelectionEndpoints {
        TextSelectionEndpoints {
            anchor: self.editor.selection_anchor(),
            focus: self.editor.selection_focus(),
        }
    }

    pub(crate) fn selection_change(
        &self,
        previous: TextSelectionEndpoints,
    ) -> Option<BlitzSelectEvent> {
        let current = self.selection_endpoints();
        let TextSelectionEndpoints { anchor, focus } = current;
        if anchor == focus || current == previous {
            return None;
        }
        let (start, end, direction) = if anchor < focus {
            (anchor, focus, BlitzSelectionDirection::Forward)
        } else {
            (focus, anchor, BlitzSelectionDirection::Backward)
        };
        let text = self.editor.raw_text();
        let start_utf16 = text[..start].encode_utf16().count();
        let end_utf16 = start_utf16 + text[start..end].encode_utf16().count();
        Some(BlitzSelectEvent {
            utf8_range: Range::from(start..end),
            utf16_range: Range::from(start_utf16..end_utf16),
            direction,
        })
    }

    pub(crate) fn set_scale(&mut self, scale: f32) {
        self.editor.set_scale(scale);
        if let Some(width) = self.wrap_width {
            self.editor.set_width(Some(width * scale));
        }
    }

    /// Sets the editor's wrap width in CSS pixels.
    pub(crate) fn set_wrap_width(&mut self, width: Option<f32>) {
        self.wrap_width = width;
        self.editor
            .set_width(width.map(|width| width * self.editor.scale()));
    }

    /// Returns the CSS-pixel offset that centers a single line in the content box.
    pub(crate) fn vertical_centering_offset(&self, content_box_height: f32) -> f32 {
        if self.is_multiline {
            return 0.0;
        }
        self.editor.try_layout().map_or(0.0, |layout| {
            ((content_box_height - layout.height() / layout.scale()) / 2.0).max(0.0)
        })
    }

    /// Handles a click at a CSS-pixel point relative to the scrolled text origin.
    pub(crate) fn click_at_point(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        point: taffy::Point<f32>,
        click_count: u16,
        shift: bool,
    ) {
        let scale = self.editor.scale();
        let (x, y) = (point.x * scale, point.y * scale);
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        match click_count {
            1 if shift => driver.shift_click_extension(x, y),
            1 => driver.move_to_point(x, y),
            2 => driver.select_word_at_point(x, y),
            _ => driver.select_hard_line_at_point(x, y),
        }
    }

    /// Extends a drag selection to a CSS-pixel point relative to the scrolled text origin.
    pub(crate) fn extend_selection_to_point(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        point: taffy::Point<f32>,
    ) {
        let scale = self.editor.scale();
        self.editor
            .driver(font_ctx, layout_ctx)
            .extend_selection_to_point(point.x * scale, point.y * scale);
    }

    pub fn set_text(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        text: &str,
    ) {
        // As the HTML standard has it for a value set by script: when it changes, the caret moves
        // to the end of the new value, and nothing stays selected.
        if self.editor.text() != text {
            self.editor.set_text(text);
            let mut driver = self.editor.driver(font_ctx, layout_ctx);
            driver.refresh_layout();
            driver.move_to_text_end();
        }
    }

    /// The laid-out text size in CSS pixels, if the editor's layout is up to date.
    pub fn metrics(&self) -> Option<taffy::Size<f32>> {
        let layout = self.editor.try_layout()?;
        // Trailing spaces hang beyond wrapped lines, but on a single line the
        // caret can sit after them and the input needs to scroll that far.
        let width = if self.is_multiline {
            layout.width()
        } else {
            layout.full_width()
        };
        Some(taffy::Size {
            width: width / layout.scale(),
            height: layout.height() / layout.scale(),
        })
    }

    /// Recompute [`Self::scroll_offset`] so that the caret stays visible within the input's
    /// content box.
    ///
    /// `content_box_width` and `content_box_height` are the dimensions of the input's content
    /// box in CSS (unscaled) pixels.
    pub fn clamp_scroll_offset(&mut self, content_box_width: f32, content_box_height: f32) {
        let Some(size) = self.metrics() else {
            return;
        };
        // Convert the caret from device pixels to CSS pixels to match the text size.
        let scale = self.editor.scale();

        // The caret geometry relative to the start of the text content.
        let Some(caret) = self.editor.cursor_geometry(1.5) else {
            return;
        };

        // Caret bounds and content/viewport extents along the scrolling axis (CSS pixels).
        let (caret_start, caret_end, content, viewport) = if self.is_multiline {
            (
                caret.y0 as f32 / scale,
                caret.y1 as f32 / scale,
                size.height,
                content_box_height,
            )
        } else {
            (
                caret.x0 as f32 / scale,
                caret.x1 as f32 / scale,
                size.width,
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
        let Some(size) = self.metrics() else {
            return 0.0;
        };
        let (content, viewport) = if self.is_multiline {
            (size.height, content_box_height)
        } else {
            (size.width, content_box_width)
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

    pub(crate) fn before_input_event(
        &self,
        input_type: BlitzInputType,
        data: Option<SmolStr>,
        is_composing: bool,
    ) -> BlitzBeforeInputEvent {
        BlitzBeforeInputEvent {
            input_type,
            data,
            is_composing,
        }
    }

    /// Apply the default action of a `beforeinput` event to the editor.
    pub(crate) fn apply_before_input_event(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: &BlitzBeforeInputEvent,
    ) -> Option<GeneratedTextInputEvent> {
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        match event.input_type {
            BlitzInputType::InsertText
            | BlitzInputType::InsertFromPaste
            | BlitzInputType::InsertCompositionText => {
                let text = event.data.as_deref()?;
                driver.clear_compose();
                driver.insert_or_replace_selection(text);
            }
            BlitzInputType::InsertLineBreak | BlitzInputType::InsertParagraph => {
                driver.insert_or_replace_selection("\n");
            }
            BlitzInputType::DeleteContentBackward => {
                driver.backdelete();
            }
            BlitzInputType::DeleteContentForward => {
                driver.delete();
            }
            BlitzInputType::DeleteWordBackward => {
                driver.backdelete_word();
            }
            BlitzInputType::DeleteWordForward => {
                driver.delete_word();
            }
            BlitzInputType::DeleteSoftLineBackward => {
                if driver.editor().selection_is_collapsed() {
                    driver.select_to_line_start();
                }
                driver.delete_selection();
            }
            BlitzInputType::DeleteSoftLineForward => {
                if driver.editor().selection_is_collapsed() {
                    driver.select_to_line_end();
                }
                driver.delete_selection();
            }
            BlitzInputType::DeleteHardLineBackward => {
                if driver.editor().selection_is_collapsed() {
                    driver.select_to_hard_line_start();
                }
                driver.delete_selection();
            }
            BlitzInputType::DeleteHardLineForward => {
                if driver.editor().selection_is_collapsed() {
                    driver.select_to_hard_line_end();
                }
                driver.delete_selection();
            }
            BlitzInputType::DeleteByCut => {
                driver.editor().selected_text()?;
                driver.delete_selection();
            }
        }
        Some(GeneratedTextInputEvent::Input)
    }

    /// Apply the default action of a `keypress` event: queue `beforeinput` for the character
    /// the key produces, or submit on Enter in a single-line input.
    pub(crate) fn apply_keypress_event(
        &self,
        event: BlitzKeyEvent,
    ) -> Option<GeneratedTextInputEvent> {
        let before_input = match event.key {
            Key::Named(NamedKey::Enter) if self.is_multiline => {
                self.before_input_event(BlitzInputType::InsertLineBreak, None, false)
            }
            Key::Character(c) if c == "\n" && self.is_multiline => {
                self.before_input_event(BlitzInputType::InsertLineBreak, None, false)
            }
            Key::Named(NamedKey::Enter) => return Some(GeneratedTextInputEvent::Submit),
            Key::Character(c) if c == "\n" => return Some(GeneratedTextInputEvent::Submit),
            Key::Character(c) => {
                self.before_input_event(BlitzInputType::InsertText, Some(SmolStr::from(c)), false)
            }
            _ => return None,
        };
        Some(GeneratedTextInputEvent::BeforeInput(before_input))
    }

    /// Apply the default action of a `keydown` event that does not generate a `keypress`
    /// event: navigation and deletion
    pub(crate) fn apply_keydown_event(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: BlitzKeyEvent,
    ) -> Option<GeneratedTextInputEvent> {
        if !event.state.is_pressed() || event.is_composing || self.is_composing() {
            return None;
        }

        let mods = event.modifiers;
        let shift = mods.contains(Modifiers::SHIFT);
        let action_mod = mods.contains(ACTION_MOD);

        match event.key {
            Key::Character(c) if action_mod && matches!(c.to_lowercase().as_str(), "a") => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if shift {
                    driver.collapse_selection()
                } else {
                    driver.select_all()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowLeft) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if action_mod {
                    if shift {
                        driver.select_word_left()
                    } else {
                        driver.move_word_left()
                    }
                } else if shift {
                    driver.select_left()
                } else {
                    driver.move_left()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowRight) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if action_mod {
                    if shift {
                        driver.select_word_right()
                    } else {
                        driver.move_word_right()
                    }
                } else if shift {
                    driver.select_right()
                } else {
                    driver.move_right()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowUp) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if shift {
                    driver.select_up()
                } else {
                    driver.move_up()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowDown) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if shift {
                    driver.select_down()
                } else {
                    driver.move_down()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::Home) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if action_mod {
                    if shift {
                        driver.select_to_text_start()
                    } else {
                        driver.move_to_text_start()
                    }
                } else if shift {
                    driver.select_to_line_start()
                } else {
                    driver.move_to_line_start()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::End) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if action_mod {
                    if shift {
                        driver.select_to_text_end()
                    } else {
                        driver.move_to_text_end()
                    }
                } else if shift {
                    driver.select_to_line_end()
                } else {
                    driver.move_to_line_end()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::Delete) => {
                let input_type = if action_mod {
                    BlitzInputType::DeleteWordForward
                } else {
                    BlitzInputType::DeleteContentForward
                };
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(input_type, None, false),
                ));
            }

            // On macOS this is handled by the apple standard keybindings
            #[cfg(not(target_os = "macos"))]
            Key::Named(NamedKey::Backspace) => {
                let input_type = if action_mod {
                    BlitzInputType::DeleteWordBackward
                } else {
                    BlitzInputType::DeleteContentBackward
                };
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(input_type, None, false),
                ));
            }

            _ => {}
        };

        None
    }

    pub(crate) fn apply_apple_standard_keybinding(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        command: &str,
    ) -> Option<GeneratedTextInputEvent> {
        match command {
            // Inserting Content

            // Inserts a backtab character.
            "insertBacktab:" => return None,
            // Inserts a container break, such as a new page break.
            "insertContainerBreak:" => return None,
            // Inserts a double quotation mark without substituting a curly quotation mark.
            "insertDoubleQuoteIgnoringSubstitution:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(
                        BlitzInputType::InsertText,
                        Some(SmolStr::new_static("\"")),
                        false,
                    ),
                ));
            }
            // Inserts a line break character.
            "insertLineBreak:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::InsertLineBreak, None, false),
                ));
            }
            // Inserts a newline character.
            "insertNewline:" => {
                if self.is_multiline {
                    return Some(GeneratedTextInputEvent::BeforeInput(
                        self.before_input_event(BlitzInputType::InsertLineBreak, None, false),
                    ));
                } else {
                    return Some(GeneratedTextInputEvent::Submit);
                }
            }
            // Inserts a newline character without invoking the field editor’s normal handling to end editing.
            "insertNewlineIgnoringFieldEditor:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::InsertLineBreak, None, false),
                ));
            }
            // Inserts a paragraph separator.
            "insertParagraphSeparator:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::InsertParagraph, None, false),
                ));
            }
            "insertSingleQuoteIgnoringSubstitution:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(
                        BlitzInputType::InsertText,
                        Some(SmolStr::new_static("'")),
                        false,
                    ),
                ));
            }
            // Inserts a tab character.
            "insertTab:" | "insertTabIgnoringFieldEditor:" => {
                // Ignore for now seeing as parley has poor support for laying out tabs
                return None;
            }
            // Inserts the text you specify.
            "insertText:" => return None,

            // Deleting Content

            // Deletes content moving backward from the current insertion point.
            // TODO: handle deleteBackwardByDecomposingPreviousCharacter separately
            "deleteBackward:" | "deleteBackwardByDecomposingPreviousCharacter:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteContentBackward, None, false),
                ));
            }
            "deleteForward:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteContentForward, None, false),
                ));
            }
            // Deletes content from the insertion point to the beginning of the current line.
            "deleteToBeginningOfLine:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteSoftLineBackward, None, false),
                ));
            }
            // Deletes content from the insertion point to the end of the current line.
            "deleteToEndOfLine:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteSoftLineForward, None, false),
                ));
            }
            "deleteToBeginningOfParagraph:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteHardLineBackward, None, false),
                ));
            }
            "deleteToEndOfParagraph:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteHardLineForward, None, false),
                ));
            }
            // Deletes the word preceding the current insertion point.
            "deleteWordBackward:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteWordBackward, None, false),
                ));
            }
            // Deletes the word following the current insertion point.
            "deleteWordForward:" => {
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteWordForward, None, false),
                ));
            }
            // Deletes the current selection, placing it in a temporary buffer, such as the Clipboard.
            "yank:" => {
                self.editor.selected_text()?;
                return Some(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(BlitzInputType::DeleteByCut, None, false),
                ));
            }
            _ => {}
        }

        let editor = &mut self.editor;
        let mut driver = editor.driver(font_ctx, layout_ctx);

        match command {
            // Moving the Insertion Pointer

            // Moves the insertion pointer backward in the current content.
            "moveBackward:" => {
                driver.move_left(); // TODO: Bidi-aware
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moves the insertion pointer down in the current content.
            "moveDown:" => {
                driver.move_down();
                return Some(GeneratedTextInputEvent::Select);
            }
            // Moves the insertion pointer forward in the current content.
            "moveForward:" => {
                driver.move_right();
                return Some(GeneratedTextInputEvent::Select);
            } // TODO: Bidi-aware

            // Moves the insertion pointer left in the current content.
            "moveLeft:" => {
                driver.move_left();
                return Some(GeneratedTextInputEvent::Select);
            }
            // Moves the insertion pointer right in the current content.
            "moveRight:" => {
                driver.move_right();
                return Some(GeneratedTextInputEvent::Select);
            }
            // Moves the insertion pointer up in the current content.
            "moveUp:" => {
                driver.move_up();
                return Some(GeneratedTextInputEvent::Select);
            }

            // Modifying the Selection

            // Extends the selection to include the content before the current selection.
            "moveBackwardAndModifySelection:" => {
                driver.select_left(); // TODO: Bidi-aware
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content below the current selection.
            "moveDownAndModifySelection:" => {
                driver.select_down();
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content after the current selection.
            "moveForwardAndModifySelection:" => {
                driver.select_right(); // TODO: Bidi-aware
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content to the left of the current selection.
            "moveLeftAndModifySelection:" => {
                driver.select_left();
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content to the right of the current selection.
            "moveRightAndModifySelection:" => {
                driver.select_right();
                return Some(GeneratedTextInputEvent::Select);
            }
            // Extends the selection to include the content above the current selection.
            "moveUpAndModifySelection:" => {
                driver.select_up();
                return Some(GeneratedTextInputEvent::Select);
            }

            // Changing the Selection
            "selectAll:" => {
                driver.select_all();
                return Some(GeneratedTextInputEvent::Select);
            }
            "selectLine:" => {
                driver.move_to_line_start();
                driver.select_to_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "selectParagraph:" => {
                driver.move_to_hard_line_start();
                driver.select_to_hard_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "selectWord:" => {
                // TODO
            }

            // Moving the Selection in Documents
            "moveToBeginningOfDocument:" => {
                driver.move_to_text_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToBeginningOfDocumentAndModifySelection:" => {
                driver.select_to_text_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfDocument:" => {
                driver.move_to_text_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfDocumentAndModifySelection:" => {
                driver.move_to_text_end();
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moving the Selection in Paragraphs
            "moveParagraphBackwardAndModifySelection:" => {}
            "moveParagraphForwardAndModifySelection:" => {}
            "moveToBeginningOfParagraph:" => {
                driver.move_to_hard_line_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToBeginningOfParagraphAndModifySelection:" => {
                driver.select_to_hard_line_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfParagraph:" => {
                driver.move_to_hard_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfParagraphAndModifySelection:" => {
                driver.select_to_hard_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moving the Selection in Lines of Text
            "moveToBeginningOfLine:" => {
                driver.move_to_line_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToBeginningOfLineAndModifySelection:" => {
                driver.select_to_line_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfLine:" => {
                driver.move_to_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToEndOfLineAndModifySelection:" => {
                driver.select_to_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToLeftEndOfLine:" => {
                driver.move_to_text_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToLeftEndOfLineAndModifySelection:" => {
                driver.select_to_line_start();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToRightEndOfLine:" => {
                driver.move_to_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveToRightEndOfLineAndModifySelection:" => {
                driver.select_to_line_end();
                return Some(GeneratedTextInputEvent::Select);
            }

            // Moving the Selection by Word Boundaries
            "moveWordBackward:" => {
                driver.move_word_left();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordBackwardAndModifySelection:" => {
                driver.select_word_left();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordForward:" => {
                driver.move_word_right();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordForwardAndModifySelection:" => {
                driver.select_word_right();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordLeft:" => {
                driver.move_word_left();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordLeftAndModifySelection:" => {
                driver.select_word_left();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordRight:" => {
                driver.move_word_right();
                return Some(GeneratedTextInputEvent::Select);
            }
            "moveWordRightAndModifySelection:" => {
                driver.select_word_right();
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
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: BlitzImeEvent,
    ) -> SmallVec<[GeneratedTextInputEvent; 4]> {
        let mut events = SmallVec::new();
        match event {
            BlitzImeEvent::Enabled => {}
            BlitzImeEvent::Disabled => {
                self.editor.driver(font_ctx, layout_ctx).clear_compose();
                if self.is_composing() {
                    self.composition_state = CompositionState::Idle;
                    events.push(GeneratedTextInputEvent::CompositionEnd(String::new()));
                }
                events.push(GeneratedTextInputEvent::PreEditChange);
            }
            BlitzImeEvent::Commit(text) => {
                let is_composing = self.is_composing();
                let data = SmolStr::from(text.as_str());
                let input_type = if is_composing {
                    events.push(GeneratedTextInputEvent::CompositionUpdate(text));
                    BlitzInputType::InsertCompositionText
                } else {
                    BlitzInputType::InsertText
                };
                events.push(GeneratedTextInputEvent::BeforeInput(
                    self.before_input_event(input_type, Some(data), is_composing),
                ));
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                let mut driver = self.editor.driver(font_ctx, layout_ctx);
                if text.is_empty() {
                    driver.clear_compose();
                    if self.composition_state != CompositionState::Idle {
                        self.composition_state = CompositionState::PendingEnd;
                    }
                } else {
                    driver.set_compose(&text, cursor);
                    if self.composition_state == CompositionState::PendingEnd {
                        events.push(GeneratedTextInputEvent::CompositionEnd(String::new()));
                    }
                    if self.composition_state != CompositionState::Composing {
                        events.push(GeneratedTextInputEvent::CompositionStart);
                    }
                    self.composition_state = CompositionState::Composing;
                    events.push(GeneratedTextInputEvent::CompositionUpdate(text));
                }
                events.push(GeneratedTextInputEvent::PreEditChange);
            }
            BlitzImeEvent::DeleteSurrounding { .. } => {}
        }
        events
    }

    pub(crate) fn finish_ime_commit(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: &BlitzBeforeInputEvent,
    ) -> Option<GeneratedTextInputEvent> {
        if event.input_type != BlitzInputType::InsertCompositionText || !self.is_composing() {
            return None;
        }
        self.editor.driver(font_ctx, layout_ctx).clear_compose();
        self.composition_state = CompositionState::Idle;
        Some(GeneratedTextInputEvent::CompositionEnd(
            event.data.as_deref().unwrap_or_default().to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_ime_and_before_input(
        input: &mut TextInputData,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: BlitzImeEvent,
    ) {
        for event in input.apply_ime_event(font_ctx, layout_ctx, event) {
            if let GeneratedTextInputEvent::BeforeInput(before_input) = event {
                input.apply_before_input_event(font_ctx, layout_ctx, &before_input);
                input.finish_ime_commit(font_ctx, layout_ctx, &before_input);
            }
        }
    }

    #[test]
    fn a_new_value_puts_the_caret_at_its_end() {
        let mut input = TextInputData::new(true);
        let mut font_ctx = FontContext::new();
        let mut layout_ctx = LayoutContext::new();
        input.set_text(&mut font_ctx, &mut layout_ctx, "Hello @wo");
        // The person put the caret back before the @.
        input
            .editor
            .driver(&mut font_ctx, &mut layout_ctx)
            .select_byte_range(6, 6);
        input.set_text(&mut font_ctx, &mut layout_ctx, "Hello @world ");
        assert!(input.editor.selection_is_collapsed());
        assert_eq!(input.editor.selection_focus(), "Hello @world ".len());
        // The same value leaves the caret where it is.
        input
            .editor
            .driver(&mut font_ctx, &mut layout_ctx)
            .select_byte_range(6, 6);
        input.set_text(&mut font_ctx, &mut layout_ctx, "Hello @world ");
        assert_eq!(input.editor.selection_focus(), 6);
    }

    #[test]
    fn ime_commit_replaces_preedit() {
        for committed in ["完成", ""] {
            for cursor in [Some((3, 3)), None] {
                let mut input = TextInputData::new(false);
                let mut font_ctx = FontContext::new();
                let mut layout_ctx = LayoutContext::new();
                apply_ime_and_before_input(
                    &mut input,
                    &mut font_ctx,
                    &mut layout_ctx,
                    BlitzImeEvent::Preedit("仮".into(), cursor),
                );
                apply_ime_and_before_input(
                    &mut input,
                    &mut font_ctx,
                    &mut layout_ctx,
                    BlitzImeEvent::Commit(committed.into()),
                );
                assert_eq!(input.editor.text(), committed);
                apply_ime_and_before_input(
                    &mut input,
                    &mut font_ctx,
                    &mut layout_ctx,
                    BlitzImeEvent::Disabled,
                );
                assert_eq!(input.editor.text(), committed);
            }
        }
    }

    #[test]
    fn ime_commit_without_preedit() {
        let mut input = TextInputData::new(false);
        apply_ime_and_before_input(
            &mut input,
            &mut FontContext::new(),
            &mut LayoutContext::new(),
            BlitzImeEvent::Commit("text".into()),
        );
        assert_eq!(input.editor.text(), "text");
    }
}
