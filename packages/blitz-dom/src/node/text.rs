use blitz_traits::{
    events::{BlitzImeEvent, BlitzKeyEvent},
    shell::ShellProvider,
};
use keyboard_types::{Key, Modifiers, NamedKey};
use parley::{FontContext, LayoutContext};

use crate::text::parley::TextBrush;
use crate::util::ACTION_MOD;

pub enum GeneratedTextInputEvent {
    Input,
    Select,
    PreEditChange,
    Submit,
}

pub struct TextInputData {
    /// A parley TextEditor instance
    pub editor: Box<parley::PlainEditor<TextBrush>>,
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
    /// The value of a password input. Its editor holds one [`PASSWORD_MASK`] per character
    /// instead, so that the value is never laid out or painted, while the caret, selection and
    /// hit testing work on the editor's text as for any other input.
    secret: Option<String>,
}

/// The character a password input shows in place of each character of its value, as browsers do.
pub const PASSWORD_MASK: char = '\u{2022}';

fn mask(text: &str) -> String {
    text.chars().map(|_| PASSWORD_MASK).collect()
}

// FIXME: Implement Clone for PlainEditor
impl Clone for TextInputData {
    fn clone(&self) -> Self {
        TextInputData::new(self.is_multiline)
    }
}

impl TextInputData {
    pub fn new(is_multiline: bool) -> Self {
        let editor = Box::new(parley::PlainEditor::new(16.0));
        Self {
            editor,
            wrap_width: None,
            is_multiline,
            scroll_offset: 0.0,
            content_box_subpixel_offset: taffy::Point::ZERO,
            secret: None,
        }
    }

    /// Whether the input masks its value, as `<input type="password">` does.
    pub fn is_masked(&self) -> bool {
        self.secret.is_some()
    }

    /// The value of a masked input, whose editor holds masks instead.
    pub fn masked_value(&self) -> Option<&str> {
        self.secret.as_deref()
    }

    /// Masks the input's value, or shows it again.
    pub(crate) fn set_masked(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        masked: bool,
    ) {
        if masked == self.is_masked() {
            return;
        }
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        driver.clear_compose();
        if masked {
            let value = driver.editor.raw_text().to_owned();
            driver.editor.set_text(&mask(&value));
            self.secret = Some(value);
        } else if let Some(value) = self.secret.take() {
            driver.editor.set_text(&value);
        }
        driver.move_to_text_end();
    }

    /// Runs an edit of the editor's text. In a masked input the edit applies to masks: what it
    /// removed and inserted is carried over to the value, and what it inserted is masked.
    fn edit(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        edit: impl FnOnce(
            &mut Self,
            &mut FontContext,
            &mut LayoutContext<TextBrush>,
        ) -> Option<GeneratedTextInputEvent>,
    ) -> Option<GeneratedTextInputEvent> {
        if !self.is_masked() {
            return edit(self, font_ctx, layout_ctx);
        }
        let selection_start = self.editor.raw_selection().text_range().start;
        let generated = edit(self, font_ctx, layout_ctx);
        if matches!(generated, Some(GeneratedTextInputEvent::Input)) {
            self.carry_edit_to_value(font_ctx, layout_ctx, selection_start);
        }
        generated
    }

    /// After an edit of a masked input's editor, which held masks only: every edit replaces
    /// the text from where the selection started, or from where the caret ends if it went back
    /// further (a deletion backwards), up to the caret, and leaves the rest as it was.
    fn carry_edit_to_value(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        selection_start: usize,
    ) {
        let Some(secret) = self.secret.as_mut() else {
            return;
        };
        let text = self.editor.raw_text();
        let caret = self.editor.raw_selection().text_range().end;
        let start = selection_start.min(caret);
        let inserted = &text[start..caret];
        let kept_before = text[..start].chars().count();
        let kept_after = text[caret..].chars().count();

        let old: Vec<char> = secret.chars().collect();
        let kept_before = kept_before.min(old.len());
        let kept_after = kept_after.min(old.len() - kept_before);
        let value: String = old[..kept_before]
            .iter()
            .copied()
            .chain(inserted.chars())
            .chain(old[old.len() - kept_after..].iter().copied())
            .collect();

        let caret = (kept_before + inserted.chars().count()) * PASSWORD_MASK.len_utf8();
        self.editor.set_text(&mask(&value));
        *secret = value;
        self.editor
            .driver(font_ctx, layout_ctx)
            .select_byte_range(caret, caret);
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
            .set_width(width.map(|width| width * self.editor.get_scale()));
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
        let scale = self.editor.get_scale();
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
        let scale = self.editor.get_scale();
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
        if let Some(secret) = self.secret.as_mut() {
            if secret != text {
                *secret = text.to_owned();
                self.editor.set_text(&mask(text));
                self.editor.driver(font_ctx, layout_ctx).refresh_layout();
            }
            return;
        }
        if self.editor.text() != text {
            self.editor.set_text(text);
            self.editor.driver(font_ctx, layout_ctx).refresh_layout();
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
        let scale = self.editor.get_scale();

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

    /// Apply the default action of a `keypress` event: insert the character the key produces
    pub(crate) fn apply_keypress_event(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: BlitzKeyEvent,
    ) -> Option<GeneratedTextInputEvent> {
        self.edit(font_ctx, layout_ctx, |input, font_ctx, layout_ctx| {
            input.apply_keypress_event_to_editor(font_ctx, layout_ctx, event)
        })
    }

    fn apply_keypress_event_to_editor(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: BlitzKeyEvent,
    ) -> Option<GeneratedTextInputEvent> {
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        match event.key {
            Key::Named(NamedKey::Enter) if self.is_multiline => {
                driver.insert_or_replace_selection("\n")
            }
            Key::Character(c) if c == "\n" && self.is_multiline => {
                driver.insert_or_replace_selection("\n")
            }
            Key::Named(NamedKey::Enter) => return Some(GeneratedTextInputEvent::Submit),
            Key::Character(c) if c == "\n" => return Some(GeneratedTextInputEvent::Submit),
            Key::Character(c) => driver.insert_or_replace_selection(&c),
            _ => return None,
        }
        Some(GeneratedTextInputEvent::Input)
    }

    /// Apply the default action of a `keydown` event that does not generate a `keypress`
    /// event: navigation, deletion and clipboard shortcuts
    pub(crate) fn apply_keydown_event(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        shell_provider: &dyn ShellProvider,
        event: BlitzKeyEvent,
    ) -> Option<GeneratedTextInputEvent> {
        self.edit(font_ctx, layout_ctx, |input, font_ctx, layout_ctx| {
            input.apply_keydown_event_to_editor(font_ctx, layout_ctx, shell_provider, event)
        })
    }

    fn apply_keydown_event_to_editor(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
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

        let editor = &mut self.editor;
        let mut driver = editor.driver(font_ctx, layout_ctx);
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
                        driver.delete_selection()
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
                    driver.collapse_selection()
                } else {
                    driver.select_all()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowLeft) => {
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
                if shift {
                    driver.select_up()
                } else {
                    driver.move_up()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::ArrowDown) => {
                if shift {
                    driver.select_down()
                } else {
                    driver.move_down()
                }
                return Some(GeneratedTextInputEvent::Select);
            }
            Key::Named(NamedKey::Home) => {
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
                if action_mod {
                    driver.delete_word()
                } else {
                    driver.delete()
                }
                return Some(GeneratedTextInputEvent::Input);
            }

            // On macOS this is handled by the apple standard keybindings
            #[cfg(not(target_os = "macos"))]
            Key::Named(NamedKey::Backspace) => {
                if action_mod {
                    driver.backdelete_word()
                } else {
                    driver.backdelete()
                }
                return Some(GeneratedTextInputEvent::Input);
            }

            _ => {}
        };

        None
    }

    pub(crate) fn apply_apple_standard_keybinding(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        shell_provider: &dyn ShellProvider,
        command: &str,
    ) -> Option<GeneratedTextInputEvent> {
        self.edit(font_ctx, layout_ctx, |input, font_ctx, layout_ctx| {
            input.apply_apple_standard_keybinding_to_editor(
                font_ctx,
                layout_ctx,
                shell_provider,
                command,
            )
        })
    }

    fn apply_apple_standard_keybinding_to_editor(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        shell_provider: &dyn ShellProvider,
        command: &str,
    ) -> Option<GeneratedTextInputEvent> {
        let editor = &mut self.editor;
        let mut driver = editor.driver(font_ctx, layout_ctx);
        let is_multiline = self.is_multiline;

        match command {
            // Inserting Content

            // Inserts a backtab character.
            "insertBacktab:" => {}
            // Inserts a container break, such as a new page break.
            "insertContainerBreak:" => {}
            // Inserts a double quotation mark without substituting a curly quotation mark.
            "insertDoubleQuoteIgnoringSubstitution:" => {
                driver.insert_or_replace_selection("\"");
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a line break character.
            "insertLineBreak:" => {
                driver.insert_or_replace_selection("\n");
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a newline character.
            "insertNewline:" => {
                if is_multiline {
                    driver.insert_or_replace_selection("\n");
                    return Some(GeneratedTextInputEvent::Input);
                } else {
                    return Some(GeneratedTextInputEvent::Submit);
                }
            }
            // Inserts a newline character without invoking the field editor’s normal handling to end editing.
            "insertNewlineIgnoringFieldEditor:" => {
                driver.insert_or_replace_selection("\n");
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a paragraph separator.
            "insertParagraphSeparator:" => {
                driver.insert_or_replace_selection("\n");
                return Some(GeneratedTextInputEvent::Input);
            }
            "insertSingleQuoteIgnoringSubstitution:" => {
                driver.insert_or_replace_selection("'");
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
                driver.backdelete();
                return Some(GeneratedTextInputEvent::Input);
            }
            "deleteForward:" => {
                driver.delete();
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the beginning of the current line.
            "deleteToBeginningOfLine:" => {
                if driver.editor.raw_selection().is_collapsed() {
                    driver.select_to_line_start();
                }
                driver.delete_selection();
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the beginning of the current paragraph.
            "deleteToEndOfLine:" => {
                if driver.editor.raw_selection().is_collapsed() {
                    driver.select_to_line_end();
                }
                driver.delete_selection();
                return Some(GeneratedTextInputEvent::Input);
            }
            "deleteToBeginningOfParagraph:" => {
                if driver.editor.raw_selection().is_collapsed() {
                    driver.select_to_hard_line_start();
                }
                driver.delete_selection();
                return Some(GeneratedTextInputEvent::Input);
            }

            // Deletes content from the insertion point to the end of the current line.
            "deleteToEndOfParagraph:" => {
                if driver.editor.raw_selection().is_collapsed() {
                    driver.select_to_hard_line_end();
                }
                driver.delete_selection();
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the end of the current paragraph.
            "deleteWordBackward:" => {
                driver.backdelete_word();
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes the word preceding the current insertion point.
            "deleteWordForward:" => {
                driver.delete_word();
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes the current selection, placing it in a temporary buffer, such as the Clipboard.
            "yank:" => {
                if let Some(text) = driver.editor.selected_text() {
                    let _ = shell_provider.set_clipboard_text(text.to_owned());
                    driver.delete_selection();
                    return Some(GeneratedTextInputEvent::Input);
                }
            }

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
    ) -> Option<GeneratedTextInputEvent> {
        self.edit(font_ctx, layout_ctx, |input, font_ctx, layout_ctx| {
            input.apply_ime_event_to_editor(font_ctx, layout_ctx, event)
        })
    }

    fn apply_ime_event_to_editor(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        event: BlitzImeEvent,
    ) -> Option<GeneratedTextInputEvent> {
        let editor = &mut self.editor;
        let mut driver = editor.driver(font_ctx, layout_ctx);

        match event {
            BlitzImeEvent::Enabled => {
                // Do nothing
                None
            }
            BlitzImeEvent::Disabled => {
                driver.clear_compose();
                Some(GeneratedTextInputEvent::PreEditChange)
            }
            BlitzImeEvent::Commit(text) => {
                driver.clear_compose();
                driver.insert_or_replace_selection(&text);
                Some(GeneratedTextInputEvent::Input)
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                if text.is_empty() || self.secret.is_some() {
                    driver.clear_compose();
                } else {
                    driver.set_compose(&text, cursor);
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

    #[test]
    fn ime_commit_replaces_preedit() {
        for committed in ["完成", ""] {
            for cursor in [Some((3, 3)), None] {
                let mut input = TextInputData::new(false);
                let mut font_ctx = FontContext::new();
                let mut layout_ctx = LayoutContext::new();
                input.apply_ime_event(
                    &mut font_ctx,
                    &mut layout_ctx,
                    BlitzImeEvent::Preedit("仮".into(), cursor),
                );
                input.apply_ime_event(
                    &mut font_ctx,
                    &mut layout_ctx,
                    BlitzImeEvent::Commit(committed.into()),
                );
                assert_eq!(input.editor.text(), committed);
                input.apply_ime_event(&mut font_ctx, &mut layout_ctx, BlitzImeEvent::Disabled);
                assert_eq!(input.editor.text(), committed);
            }
        }
    }

    mod masked {
        use super::super::*;
        use blitz_traits::events::KeyState;
        use blitz_traits::shell::DummyShellProvider;
        use keyboard_types::{Code, Location};

        struct Input {
            data: TextInputData,
            font_ctx: FontContext,
            layout_ctx: LayoutContext<TextBrush>,
        }

        fn key(key: Key, modifiers: Modifiers) -> BlitzKeyEvent {
            BlitzKeyEvent {
                key,
                code: Code::Unidentified,
                modifiers,
                location: Location::Standard,
                is_auto_repeating: false,
                is_composing: false,
                state: KeyState::Pressed,
                text: None,
            }
        }

        impl Input {
            fn password(value: &str) -> Self {
                let mut input = Self {
                    data: TextInputData::new(false),
                    font_ctx: FontContext::new(),
                    layout_ctx: LayoutContext::new(),
                };
                input.data.editor.set_scale(1.0);
                input.data.editor.set_text(value);
                input
                    .data
                    .set_masked(&mut input.font_ctx, &mut input.layout_ctx, true);
                input
            }

            fn type_text(&mut self, text: &str) {
                for c in text.chars() {
                    let event = key(Key::Character(c.to_string()), Modifiers::empty());
                    self.data
                        .apply_keypress_event(&mut self.font_ctx, &mut self.layout_ctx, event);
                }
            }

            fn press(&mut self, named: NamedKey, modifiers: Modifiers) {
                self.data.apply_keydown_event(
                    &mut self.font_ctx,
                    &mut self.layout_ctx,
                    &DummyShellProvider,
                    key(Key::Named(named), modifiers),
                );
            }

            fn ime(&mut self, event: BlitzImeEvent) {
                self.data
                    .apply_ime_event(&mut self.font_ctx, &mut self.layout_ctx, event);
            }

            fn select_chars(&mut self, start: usize, end: usize) {
                let width = PASSWORD_MASK.len_utf8();
                self.data
                    .editor
                    .driver(&mut self.font_ctx, &mut self.layout_ctx)
                    .select_byte_range(start * width, end * width);
            }

            fn value(&self) -> &str {
                self.data.masked_value().unwrap()
            }

            /// What the input lays out and paints.
            fn shown(&self) -> &str {
                self.data.editor.raw_text()
            }

            fn assert(&self, value: &str) {
                assert_eq!(self.value(), value);
                assert_eq!(self.shown(), mask(value));
            }
        }

        #[test]
        fn masks_an_initial_value() {
            let input = Input::password("hunter2");
            assert!(input.data.is_masked());
            input.assert("hunter2");
        }

        #[test]
        fn masks_typed_characters() {
            let mut input = Input::password("");
            input.type_text("pa55");
            input.assert("pa55");
        }

        #[test]
        fn inserts_at_the_caret() {
            let mut input = Input::password("acd");
            input.select_chars(1, 1);
            input.type_text("b");
            input.assert("abcd");
            input.type_text("x");
            input.assert("abxcd");
        }

        #[test]
        fn deletes_backwards_and_forwards_at_the_caret() {
            let mut input = Input::password("abcdef");
            input.select_chars(3, 3);
            input.press(NamedKey::Backspace, Modifiers::empty());
            input.assert("abdef");
            input.press(NamedKey::Delete, Modifiers::empty());
            input.assert("abef");
            input.type_text("X");
            input.assert("abXef");
        }

        #[test]
        fn replaces_and_deletes_a_selection() {
            let mut input = Input::password("abcdef");
            input.select_chars(1, 4);
            input.type_text("Z");
            input.assert("aZef");
            input.select_chars(0, 2);
            input.press(NamedKey::Backspace, Modifiers::empty());
            input.assert("ef");
        }

        #[test]
        fn deletes_words_wholly_within_the_value() {
            let mut input = Input::password("correct horse");
            input.select_chars(13, 13);
            input.press(NamedKey::Backspace, ACTION_MOD);
            let value = input.value().to_owned();
            assert!("correct horse".starts_with(&value));
            assert_eq!(input.shown(), mask(&value));
        }

        #[test]
        fn pastes_text_holding_the_mask_character_itself() {
            let mut input = Input::password("ab");
            input.select_chars(1, 1);
            // A paste arrives as an IME commit.
            input.ime(BlitzImeEvent::Commit("\u{2022}x\u{2022}".into()));
            input.assert("a\u{2022}x\u{2022}b");
            input.press(NamedKey::Backspace, Modifiers::empty());
            input.assert("a\u{2022}xb");
        }

        #[test]
        fn masks_characters_of_any_width_one_mask_each() {
            let mut input = Input::password("");
            input.type_text("é漢😀");
            input.assert("é漢😀");
            input.press(NamedKey::Backspace, Modifiers::empty());
            input.assert("é漢");
        }

        #[test]
        fn never_shows_an_ime_composition() {
            let mut input = Input::password("ab");
            input.ime(BlitzImeEvent::Preedit("かな".into(), Some((0, 0))));
            input.assert("ab");
            input.ime(BlitzImeEvent::Commit("かな".into()));
            input.assert("abかな");
        }

        #[test]
        fn takes_a_value_set_by_the_page() {
            let mut input = Input::password("old");
            input
                .data
                .set_text(&mut input.font_ctx, &mut input.layout_ctx, "s3cret");
            input.assert("s3cret");
        }

        #[test]
        fn shows_the_value_again_when_no_longer_masked() {
            let mut input = Input::password("");
            input.type_text("visible");
            input
                .data
                .set_masked(&mut input.font_ctx, &mut input.layout_ctx, false);
            assert!(!input.data.is_masked());
            assert_eq!(input.data.masked_value(), None);
            assert_eq!(input.shown(), "visible");
        }

        #[test]
        fn leaves_other_inputs_unmasked() {
            let mut data = TextInputData::new(false);
            data.apply_ime_event(
                &mut FontContext::new(),
                &mut LayoutContext::new(),
                BlitzImeEvent::Commit("plain".into()),
            );
            assert_eq!(data.masked_value(), None);
            assert_eq!(data.editor.raw_text(), "plain");
        }
    }

    #[test]
    fn ime_commit_without_preedit() {
        let mut input = TextInputData::new(false);
        input.apply_ime_event(
            &mut FontContext::new(),
            &mut LayoutContext::new(),
            BlitzImeEvent::Commit("text".into()),
        );
        assert_eq!(input.editor.text(), "text");
    }
}
