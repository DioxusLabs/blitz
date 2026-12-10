use std::borrow::Cow;
use std::ops::Range;

use blitz_traits::{
    events::{BlitzImeEvent, BlitzKeyEvent},
    shell::ShellProvider,
};
use keyboard_types::{Key, Modifiers, NamedKey};
use parley::{FontContext, LayoutContext, PlainEditor, PlainEditorDriver};

use crate::text::parley::TextBrush;
use crate::util::ACTION_MOD;

/// Mask character displayed in `<input type="password">` controls (U+2022 BULLET).
pub(crate) const PASSWORD_MASK_CHAR: char = '\u{2022}';
const PASSWORD_MASK_CHAR_LEN: usize = PASSWORD_MASK_CHAR.len_utf8();

fn mask_text(text: &str) -> String {
    let count = text.chars().count();
    let mut out = String::with_capacity(count * PASSWORD_MASK_CHAR_LEN);
    for _ in 0..count {
        out.push(PASSWORD_MASK_CHAR);
    }
    out
}

fn masked_byte_to_real_byte(real: &str, masked_byte: usize) -> usize {
    let char_idx = masked_byte / PASSWORD_MASK_CHAR_LEN;
    real.char_indices()
        .nth(char_idx)
        .map_or(real.len(), |(byte_idx, _)| byte_idx)
}

fn real_byte_to_masked_byte(real: &str, real_byte: usize) -> usize {
    real.char_indices()
        .take_while(|&(i, _)| i < real_byte)
        .count()
        * PASSWORD_MASK_CHAR_LEN
}

fn byte_without_compose(byte: usize, compose: Option<&Range<usize>>) -> usize {
    match compose {
        Some(range) if byte >= range.end => byte - range.len(),
        Some(range) if byte > range.start => range.start,
        _ => byte,
    }
}

pub enum GeneratedTextInputEvent {
    Input,
    Select,
    PreEditChange,
    Submit,
}

pub struct TextInputData {
    /// A parley TextEditor instance. For masked (password) inputs, this holds one
    /// `•` (U+2022) bullet per Unicode scalar value of `password_value`.
    pub editor: Box<PlainEditor<TextBrush>>,
    /// Real (unmasked) text for password inputs; `None` for normal text inputs.
    password_value: Option<String>,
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
        let mut cloned = TextInputData::new(self.is_multiline);
        if self.is_masked() {
            cloned.password_value = Some(String::new());
        }
        cloned
    }
}

impl TextInputData {
    pub fn new(is_multiline: bool) -> Self {
        let editor = Box::new(PlainEditor::new(16.0));
        Self {
            editor,
            password_value: None,
            wrap_width: None,
            is_multiline,
            scroll_offset: 0.0,
            content_box_subpixel_offset: taffy::Point::ZERO,
        }
    }

    /// Returns `true` if this input masks its display text (e.g. `<input type="password">`).
    pub fn is_masked(&self) -> bool {
        self.password_value.is_some()
    }

    /// The text content of the input, excluding any in-progress IME preedit text.
    ///
    /// For masked (password) inputs this returns the real unmasked value.
    pub fn text(&self) -> Cow<'_, str> {
        if let Some(real) = &self.password_value {
            Cow::Borrowed(real.as_str())
        } else if self.editor.raw_compose().is_none() {
            Cow::Borrowed(self.editor.raw_text())
        } else {
            Cow::Owned(self.editor.text().to_string())
        }
    }

    /// The raw text content of the input.
    ///
    /// For masked (password) inputs this returns the real unmasked value (excluding
    /// uncommitted IME preedit text); for unmasked inputs this returns [`PlainEditor::raw_text`].
    pub fn raw_text(&self) -> &str {
        if let Some(real) = &self.password_value {
            real.as_str()
        } else {
            self.editor.raw_text()
        }
    }

    /// The current selection as a byte range into [`Self::raw_text`].
    pub fn selection_byte_range(&self) -> Range<usize> {
        let range = self.editor.raw_selection().text_range();
        if let Some(real) = &self.password_value {
            let compose = self.editor.raw_compose().as_ref();
            let start = byte_without_compose(range.start, compose);
            let end = byte_without_compose(range.end, compose);
            masked_byte_to_real_byte(real, start)..masked_byte_to_real_byte(real, end)
        } else {
            range
        }
    }

    /// Set the selection from byte offsets into [`Self::raw_text`].
    pub fn select_byte_range(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        start: usize,
        end: usize,
    ) {
        let (start, end) = if let Some(real) = &self.password_value {
            (
                real_byte_to_masked_byte(real, start),
                real_byte_to_masked_byte(real, end),
            )
        } else {
            (start, end)
        };
        self.editor
            .driver(font_ctx, layout_ctx)
            .select_byte_range(start, end);
    }

    /// Initialize text and masking state before the editor's first layout.
    pub(crate) fn init_text(&mut self, text: &str, masked: bool) {
        if masked {
            self.password_value = Some(text.to_string());
            self.editor.set_text(&mask_text(text));
        } else {
            self.password_value = None;
            self.editor.set_text(text);
        }
    }

    /// Switch between masked (password) and unmasked display, preserving the real text
    /// and selection.
    pub fn set_masked(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        masked: bool,
    ) {
        if self.is_masked() == masked {
            return;
        }
        let compose = self.editor.raw_compose().as_ref();
        let anchor = byte_without_compose(self.editor.raw_selection().anchor().index(), compose);
        let focus = byte_without_compose(self.editor.raw_selection().focus().index(), compose);

        if masked {
            let real = self.editor.text().to_string();
            let new_anchor = real_byte_to_masked_byte(&real, anchor);
            let new_focus = real_byte_to_masked_byte(&real, focus);
            self.editor.set_text(&mask_text(&real));
            self.password_value = Some(real);
            self.editor
                .driver(font_ctx, layout_ctx)
                .select_byte_range(new_anchor, new_focus);
        } else {
            let real = self.password_value.take().unwrap();
            let new_anchor = masked_byte_to_real_byte(&real, anchor);
            let new_focus = masked_byte_to_real_byte(&real, focus);
            self.editor.set_text(&real);
            self.editor
                .driver(font_ctx, layout_ctx)
                .select_byte_range(new_anchor, new_focus);
        }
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
        if let Some(real) = &mut self.password_value {
            if real != text {
                real.clear();
                real.push_str(text);
                self.editor.set_text(&mask_text(text));
                self.editor.driver(font_ctx, layout_ctx).refresh_layout();
            }
        } else if self.editor.text() != text {
            self.editor.set_text(text);
            self.editor.driver(font_ctx, layout_ctx).refresh_layout();
        }
    }

    fn insert_or_replace_selection(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        text: &str,
    ) {
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        if let Some(real) = &mut self.password_value {
            driver.clear_compose();
            let range = driver.editor.raw_selection().text_range();
            let real_start = masked_byte_to_real_byte(real, range.start);
            let real_end = masked_byte_to_real_byte(real, range.end);
            real.replace_range(real_start..real_end, text);
            driver.insert_or_replace_selection(&mask_text(text));
            debug_assert_eq!(
                driver.editor.raw_text().len(),
                real.chars().count() * PASSWORD_MASK_CHAR_LEN
            );
        } else {
            driver.insert_or_replace_selection(text);
        }
    }

    fn apply_delete(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        delete_op: impl FnOnce(&mut PlainEditorDriver<'_, TextBrush>),
    ) {
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        if let Some(real) = &mut self.password_value {
            driver.clear_compose();
            let old_len = driver.editor.raw_text().len();
            delete_op(&mut driver);
            let new_len = driver.editor.raw_text().len();
            let deleted_bytes = old_len.saturating_sub(new_len);
            if deleted_bytes > 0 {
                let deleted_start = driver.editor.raw_selection().text_range().start;
                let real_start = masked_byte_to_real_byte(real, deleted_start);
                let real_end = masked_byte_to_real_byte(real, deleted_start + deleted_bytes);
                real.replace_range(real_start..real_end, "");
            }
            debug_assert_eq!(
                driver.editor.raw_text().len(),
                real.chars().count() * PASSWORD_MASK_CHAR_LEN
            );
        } else {
            delete_op(&mut driver);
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
        match event.key {
            Key::Named(NamedKey::Enter) if self.is_multiline => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "\n")
            }
            Key::Character(c) if c == "\n" && self.is_multiline => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "\n")
            }
            Key::Named(NamedKey::Enter) => return Some(GeneratedTextInputEvent::Submit),
            Key::Character(c) if c == "\n" => return Some(GeneratedTextInputEvent::Submit),
            Key::Character(c) => self.insert_or_replace_selection(font_ctx, layout_ctx, &c),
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
        // Do nothing if it is a keyup event
        if !event.state.is_pressed() {
            return None;
        }

        let mods = event.modifiers;
        let shift = mods.contains(Modifiers::SHIFT);
        let action_mod = mods.contains(ACTION_MOD);

        match event.key {
            Key::Character(c) if action_mod && matches!(c.as_str(), "c" | "x" | "v") => {
                match c.to_lowercase().as_str() {
                    // Copying leaves the value as it was: no `input` event.
                    // Disallowed on masked (password) inputs.
                    "c" => {
                        if !self.is_masked() {
                            if let Some(text) = self.editor.selected_text() {
                                let _ = shell_provider.set_clipboard_text(text.to_owned());
                            }
                        }
                        return None;
                    }
                    // A cut is an edit only when it removed something.
                    // Disallowed on masked (password) inputs.
                    "x" => {
                        if self.is_masked() {
                            return None;
                        }
                        let text = self.editor.selected_text()?.to_owned();
                        let _ = shell_provider.set_clipboard_text(text);
                        self.apply_delete(font_ctx, layout_ctx, |driver| driver.delete_selection());
                    }
                    "v" => {
                        let _ = shell_provider.request_clipboard_text();
                        return None;
                    }
                    _ => unreachable!(),
                }

                return Some(GeneratedTextInputEvent::Input);
            }
            Key::Named(NamedKey::Delete) => {
                self.apply_delete(font_ctx, layout_ctx, |driver| {
                    if action_mod {
                        driver.delete_word()
                    } else {
                        driver.delete()
                    }
                });
                return Some(GeneratedTextInputEvent::Input);
            }

            // On macOS this is handled by the apple standard keybindings
            #[cfg(not(target_os = "macos"))]
            Key::Named(NamedKey::Backspace) => {
                self.apply_delete(font_ctx, layout_ctx, |driver| {
                    if action_mod {
                        driver.backdelete_word()
                    } else {
                        driver.backdelete()
                    }
                });
                return Some(GeneratedTextInputEvent::Input);
            }
            _ => {}
        }

        let editor = &mut self.editor;
        let mut driver = editor.driver(font_ctx, layout_ctx);
        match event.key {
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
        let is_multiline = self.is_multiline;

        match command {
            // Inserting Content

            // Inserts a backtab character.
            "insertBacktab:" => return None,
            // Inserts a container break, such as a new page break.
            "insertContainerBreak:" => return None,
            // Inserts a double quotation mark without substituting a curly quotation mark.
            "insertDoubleQuoteIgnoringSubstitution:" => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "\"");
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a line break character.
            "insertLineBreak:" => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "\n");
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a newline character.
            "insertNewline:" => {
                if is_multiline {
                    self.insert_or_replace_selection(font_ctx, layout_ctx, "\n");
                    return Some(GeneratedTextInputEvent::Input);
                } else {
                    return Some(GeneratedTextInputEvent::Submit);
                }
            }
            // Inserts a newline character without invoking the field editor’s normal handling to end editing.
            "insertNewlineIgnoringFieldEditor:" => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "\n");
                return Some(GeneratedTextInputEvent::Input);
            }
            // Inserts a paragraph separator.
            "insertParagraphSeparator:" => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "\n");
                return Some(GeneratedTextInputEvent::Input);
            }
            "insertSingleQuoteIgnoringSubstitution:" => {
                self.insert_or_replace_selection(font_ctx, layout_ctx, "'");
                return Some(GeneratedTextInputEvent::Input);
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
                self.apply_delete(font_ctx, layout_ctx, |driver| driver.backdelete());
                return Some(GeneratedTextInputEvent::Input);
            }
            "deleteForward:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| driver.delete());
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the beginning of the current line.
            "deleteToBeginningOfLine:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| {
                    if driver.editor.raw_selection().is_collapsed() {
                        driver.select_to_line_start();
                    }
                    driver.delete_selection();
                });
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the beginning of the current paragraph.
            "deleteToEndOfLine:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| {
                    if driver.editor.raw_selection().is_collapsed() {
                        driver.select_to_line_end();
                    }
                    driver.delete_selection();
                });
                return Some(GeneratedTextInputEvent::Input);
            }
            "deleteToBeginningOfParagraph:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| {
                    if driver.editor.raw_selection().is_collapsed() {
                        driver.select_to_hard_line_start();
                    }
                    driver.delete_selection();
                });
                return Some(GeneratedTextInputEvent::Input);
            }

            // Deletes content from the insertion point to the end of the current line.
            "deleteToEndOfParagraph:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| {
                    if driver.editor.raw_selection().is_collapsed() {
                        driver.select_to_hard_line_end();
                    }
                    driver.delete_selection();
                });
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes content from the insertion point to the end of the current paragraph.
            "deleteWordBackward:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| driver.backdelete_word());
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes the word preceding the current insertion point.
            "deleteWordForward:" => {
                self.apply_delete(font_ctx, layout_ctx, |driver| driver.delete_word());
                return Some(GeneratedTextInputEvent::Input);
            }
            // Deletes the current selection, placing it in a temporary buffer, such as the Clipboard.
            "yank:" => {
                if !self.is_masked() {
                    if let Some(text) = self.editor.selected_text().map(str::to_owned) {
                        let _ = shell_provider.set_clipboard_text(text);
                        self.apply_delete(font_ctx, layout_ctx, |driver| driver.delete_selection());
                        return Some(GeneratedTextInputEvent::Input);
                    }
                }
                return None;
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
    ) -> Option<GeneratedTextInputEvent> {
        match event {
            BlitzImeEvent::Enabled => {
                // Do nothing
                None
            }
            BlitzImeEvent::Disabled => {
                self.editor.driver(font_ctx, layout_ctx).clear_compose();
                Some(GeneratedTextInputEvent::PreEditChange)
            }
            BlitzImeEvent::Commit(text) => {
                self.editor.driver(font_ctx, layout_ctx).clear_compose();
                self.insert_or_replace_selection(font_ctx, layout_ctx, &text);
                Some(GeneratedTextInputEvent::Input)
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                if text.is_empty() {
                    self.editor.driver(font_ctx, layout_ctx).clear_compose();
                } else if let Some(real) = &mut self.password_value {
                    if self.editor.raw_compose().is_none()
                        && !self.editor.raw_selection().is_collapsed()
                    {
                        let range = self.editor.raw_selection().text_range();
                        let real_start = masked_byte_to_real_byte(real, range.start);
                        let real_end = masked_byte_to_real_byte(real, range.end);
                        real.replace_range(real_start..real_end, "");
                    }
                    let masked = mask_text(&text);
                    let masked_cursor = cursor.map(|(start, end)| {
                        (
                            real_byte_to_masked_byte(&text, start),
                            real_byte_to_masked_byte(&text, end),
                        )
                    });
                    self.editor
                        .driver(font_ctx, layout_ctx)
                        .set_compose(&masked, masked_cursor);
                } else {
                    self.editor
                        .driver(font_ctx, layout_ctx)
                        .set_compose(&text, cursor);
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
