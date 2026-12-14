use std::borrow::Cow;
use std::ops::Range;

use parley::{FontContext, LayoutContext, PlainEditor, PlainEditorDriver};

use crate::text::parley::TextBrush;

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

/// Shadow buffer for `<input type="password">` controls.
///
/// When masking is active, `real` holds the unmasked password string while the paired
/// [`PlainEditor`] holds one `•` (U+2022) bullet per Unicode scalar value.
#[derive(Default)]
pub(crate) struct PasswordMask {
    real: Option<String>,
}

impl PasswordMask {
    pub(crate) fn is_masked(&self) -> bool {
        self.real.is_some()
    }

    /// Returns a fresh `PasswordMask` with the same masking state and an empty buffer
    /// (matching [`super::TextInputData`]'s `Clone` behavior).
    pub(crate) fn clone_empty(&self) -> Self {
        Self {
            real: self.real.as_ref().map(|_| String::new()),
        }
    }

    pub(crate) fn text<'a>(&'a self, editor: &'a PlainEditor<TextBrush>) -> Cow<'a, str> {
        if let Some(real) = &self.real {
            Cow::Borrowed(real.as_str())
        } else if editor.raw_compose().is_none() {
            Cow::Borrowed(editor.raw_text())
        } else {
            Cow::Owned(editor.text().to_string())
        }
    }

    pub(crate) fn raw_text<'a>(&'a self, editor: &'a PlainEditor<TextBrush>) -> &'a str {
        if let Some(real) = &self.real {
            real.as_str()
        } else {
            editor.raw_text()
        }
    }

    pub(crate) fn selection_byte_range(&self, editor: &PlainEditor<TextBrush>) -> Range<usize> {
        let range = editor.raw_selection().text_range();
        if let Some(real) = &self.real {
            let compose = editor.raw_compose().as_ref();
            let start = byte_without_compose(range.start, compose);
            let end = byte_without_compose(range.end, compose);
            masked_byte_to_real_byte(real, start)..masked_byte_to_real_byte(real, end)
        } else {
            range
        }
    }

    pub(crate) fn select_byte_range(
        &self,
        editor: &mut PlainEditor<TextBrush>,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        start: usize,
        end: usize,
    ) {
        let (start, end) = if let Some(real) = &self.real {
            (
                real_byte_to_masked_byte(real, start),
                real_byte_to_masked_byte(real, end),
            )
        } else {
            (start, end)
        };
        editor
            .driver(font_ctx, layout_ctx)
            .select_byte_range(start, end);
    }

    pub(crate) fn init_text(
        &mut self,
        editor: &mut PlainEditor<TextBrush>,
        text: &str,
        masked: bool,
    ) {
        if masked {
            self.real = Some(text.to_string());
            editor.set_text(&mask_text(text));
        } else {
            self.real = None;
            editor.set_text(text);
        }
    }

    pub(crate) fn set_masked(
        &mut self,
        editor: &mut PlainEditor<TextBrush>,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        masked: bool,
    ) {
        if self.is_masked() == masked {
            return;
        }
        let compose = editor.raw_compose().as_ref();
        let anchor = byte_without_compose(editor.raw_selection().anchor().index(), compose);
        let focus = byte_without_compose(editor.raw_selection().focus().index(), compose);

        if masked {
            let real = editor.text().to_string();
            let new_anchor = real_byte_to_masked_byte(&real, anchor);
            let new_focus = real_byte_to_masked_byte(&real, focus);
            editor.set_text(&mask_text(&real));
            self.real = Some(real);
            editor
                .driver(font_ctx, layout_ctx)
                .select_byte_range(new_anchor, new_focus);
        } else {
            let real = self.real.take().unwrap();
            let new_anchor = masked_byte_to_real_byte(&real, anchor);
            let new_focus = masked_byte_to_real_byte(&real, focus);
            editor.set_text(&real);
            editor
                .driver(font_ctx, layout_ctx)
                .select_byte_range(new_anchor, new_focus);
        }
    }

    pub(crate) fn set_text(
        &mut self,
        editor: &mut PlainEditor<TextBrush>,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        text: &str,
    ) {
        // As the HTML standard has it for a value set by script: when it changes, the caret moves
        // to the end of the new value, and nothing stays selected.
        let changed = if let Some(real) = &mut self.real {
            if real != text {
                real.clear();
                real.push_str(text);
                editor.set_text(&mask_text(text));
                true
            } else {
                false
            }
        } else if editor.text() != text {
            editor.set_text(text);
            true
        } else {
            false
        };
        if changed {
            let mut driver = editor.driver(font_ctx, layout_ctx);
            driver.refresh_layout();
            driver.move_to_text_end();
        }
    }

    pub(crate) fn insert_or_replace_selection(
        &mut self,
        editor: &mut PlainEditor<TextBrush>,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        text: &str,
    ) {
        let mut driver = editor.driver(font_ctx, layout_ctx);
        if let Some(real) = &mut self.real {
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

    pub(crate) fn apply_delete(
        &mut self,
        editor: &mut PlainEditor<TextBrush>,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        delete_op: impl FnOnce(&mut PlainEditorDriver<'_, TextBrush>),
    ) {
        let mut driver = editor.driver(font_ctx, layout_ctx);
        if let Some(real) = &mut self.real {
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

    pub(crate) fn set_compose(
        &mut self,
        editor: &mut PlainEditor<TextBrush>,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        text: &str,
        cursor: Option<(usize, usize)>,
    ) {
        if let Some(real) = &mut self.real {
            if editor.raw_compose().is_none() && !editor.raw_selection().is_collapsed() {
                let range = editor.raw_selection().text_range();
                let real_start = masked_byte_to_real_byte(real, range.start);
                let real_end = masked_byte_to_real_byte(real, range.end);
                real.replace_range(real_start..real_end, "");
            }
            let masked = mask_text(text);
            let masked_cursor = cursor.map(|(start, end)| {
                (
                    real_byte_to_masked_byte(text, start),
                    real_byte_to_masked_byte(text, end),
                )
            });
            editor
                .driver(font_ctx, layout_ctx)
                .set_compose(&masked, masked_cursor);
        } else {
            editor
                .driver(font_ctx, layout_ctx)
                .set_compose(text, cursor);
        }
    }
}
