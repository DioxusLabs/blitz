//! White space collapsing for an inline formatting context.
//!
//! White space is collapsed here (CSS Text §4.1.1) while recording a [`TextOffsetMap`], and the
//! final collapsed text and style runs are fed directly to Parley's `StyleRunBuilder` without
//! Parley rescanning the text.

use std::range::Range;

use parley::{
    Brush, CollapsedSpace, InlineBox, StyleProperty, StyleRunBuilder, TextStyle, TextWrapMode,
    WhiteSpaceCollapse,
};

use super::INLINE_BOX_CHAR;
use super::offset_map::{TextOffsetMap, TextOffsetMapBuilder, UnitKind};

/// Whether `c` is a segment break (CSS Text §4.1.1).
pub fn is_segment_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Whether Parley collapses `c` with the given `white-space-collapse`.
pub(crate) fn is_collapsible(mode: WhiteSpaceCollapse, c: char) -> bool {
    match mode {
        WhiteSpaceCollapse::Collapse => c.is_ascii_whitespace(),
        WhiteSpaceCollapse::PreserveBreaks => matches!(c, ' ' | '\t'),
        WhiteSpaceCollapse::Preserve | WhiteSpaceCollapse::BreakSpaces => false,
    }
}

/// The white space handling of the span a text node is in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WhiteSpace {
    /// `white-space-collapse`.
    pub(crate) collapse: WhiteSpaceCollapse,
    /// The space a collapsible run collapses to: U+3000 under `text-transform: full-width`.
    pub(crate) collapsed_space: &'static str,
    /// Whether `text-wrap-mode` is `wrap`.
    pub(crate) wrap: bool,
}

impl WhiteSpace {
    /// The white space handling of `style`.
    pub(crate) fn from_style<B: Brush>(style: &TextStyle<'_, '_, B>) -> Self {
        Self {
            collapse: style.white_space_collapse,
            collapsed_space: collapsed_space(style.collapsed_space),
            wrap: style.text_wrap_mode == TextWrapMode::Wrap,
        }
    }

    /// Applies `property` if it is one of the white space properties.
    pub(crate) fn apply<B: Brush>(&mut self, property: &StyleProperty<'_, B>) {
        match property {
            StyleProperty::WhiteSpaceCollapse(collapse) => self.collapse = *collapse,
            StyleProperty::CollapsedSpace(space) => self.collapsed_space = collapsed_space(*space),
            StyleProperty::TextWrapMode(wrap) => self.wrap = *wrap == TextWrapMode::Wrap,
            _ => {}
        }
    }
}

fn collapsed_space(space: CollapsedSpace) -> &'static str {
    match space {
        CollapsedSpace::Space => " ",
        CollapsedSpace::IdeographicSpace => "\u{3000}",
    }
}

/// The style of a span: its entry in the `StyleRunBuilder`'s style table and its parent's.
#[derive(Clone, Copy)]
pub(crate) struct SpanStyle {
    pub(crate) style: u16,
    pub(crate) parent: Option<u16>,
}

/// A collapsible run that will collapse to one space if content follows it.
struct PendingWhiteSpace {
    /// The unit of the run's first character, which becomes the kept space.
    kept_unit: usize,
    /// The style of the span where the collapsible run started.
    style: SpanStyle,
    space: &'static str,
    /// Whether the span where the run started allows wrapping.
    start_wrap: bool,
    /// Whether any span contributing whitespace to this run allows wrapping.
    wrap: bool,
}

/// A range of a text node's transformed text that `text-transform` made from source text of a
/// different length (`ß` → `SS`, a dropped combining mark, a full-width letter). Only its ends
/// map; text outside every change is its source, byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextChange {
    /// The byte range in the source text.
    pub source: Range<usize>,
    /// The byte range in the transformed text that `source` became.
    pub text: Range<usize>,
}

/// Collapses the white space of an inline formatting context's text for
/// [`InlineBuilder`](crate::InlineBuilder) and records where each part of each source node
/// (identified by `Id`) ended up in the layout text. Each piece of text's style is identified by
/// its [`SpanStyle`].
pub(crate) struct Collapser<Id> {
    map: TextOffsetMapBuilder<Id>,
    /// The collapsed text committed so far (pending white space isn't).
    text: String,
    ends_with_break: bool,
    pending: Option<PendingWhiteSpace>,
    /// The first of the current text node's changes not yet committed.
    next_change: usize,
    /// The last style given a wrapping copy by [`Self::wrappable_style`], and that copy.
    wrappable_style: Option<(u16, u16)>,
}

impl<Id> Default for Collapser<Id> {
    fn default() -> Self {
        Self {
            map: TextOffsetMapBuilder::default(),
            text: String::new(),
            ends_with_break: false,
            pending: None,
            next_change: 0,
            wrappable_style: None,
        }
    }
}

impl<Id: Copy + Ord> Collapser<Id> {
    pub(crate) fn with_text(mut text: String) -> Self {
        text.clear();
        Self {
            text,
            ..Self::default()
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn has_pending_whitespace(&self) -> bool {
        self.pending.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_text(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: Id,
        source: &str,
        text: &str,
        changes: &[TextChange],
        white_space: WhiteSpace,
    ) {
        self.map.begin_node(node);
        if !text.is_empty() {
            self.next_change = 0;
            self.collapse(runs, style, text, changes, white_space);
        }
        self.map.end_node(source.len(), self.text.len());
    }

    pub(crate) fn push_generated(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: Id,
        text: &str,
        white_space: WhiteSpace,
    ) {
        let generated = TextChange {
            source: Range::from(0..0),
            text: Range::from(0..text.len()),
        };
        self.push_text(runs, style, node, "", text, &[generated], white_space);
    }

    pub(crate) fn push_line_break(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: Id,
    ) {
        self.map.begin_node(node);
        self.pending = None;
        let start = self.text.len();
        self.map.push(UnitKind::Identity, 0, start);
        self.text.push('\n');
        runs.push_style_run(style.style, start..self.text.len());
        self.ends_with_break = true;
        self.map.end_node(1, self.text.len());
    }

    pub(crate) fn push_inline_box(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: Id,
        inline_box: InlineBox,
    ) -> usize {
        self.map.begin_node(node);
        self.flush(runs);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.text.push(INLINE_BOX_CHAR);
        runs.push_style_run(style.style, index..self.text.len());
        runs.push_inline_box(InlineBox {
            index,
            ..inline_box
        });
        self.ends_with_break = false;
        self.map.end_node(1, self.text.len());
        index
    }

    pub(crate) fn push_out_of_flow_box(&mut self, node: Id) -> usize {
        self.map.begin_node(node);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.map.end_node(1, index);
        index
    }

    pub(crate) fn finish(self) -> (String, TextOffsetMap<Id>) {
        (self.text, self.map.finish())
    }

    fn collapse(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        white_space: WhiteSpace,
    ) {
        let mode = white_space.collapse;
        if !is_collapsible(mode, ' ') && !is_collapsible(mode, '\n') {
            // Preserved white space: only a preserved segment break drops a pending run.
            if text.starts_with(is_segment_break) {
                self.pending = None;
            }
            self.flush(runs);
            self.commit(
                runs,
                style,
                text,
                changes,
                Range::from(0..text.len()),
                UnitKind::Identity,
            );
            return;
        }

        let mut pos = 0;
        while let Some(c) = text[pos..].chars().next() {
            let rest = &text[pos..];
            let run_len = rest
                .find(|c| !is_collapsible(mode, c))
                .unwrap_or(rest.len());
            if run_len > 0 {
                self.collapse_run(changes, pos, c.len_utf8(), run_len, style, white_space);
                pos += run_len;
            } else if is_segment_break(c) {
                self.pending = None;
                self.commit(
                    runs,
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + c.len_utf8()),
                    UnitKind::Identity,
                );
                pos += c.len_utf8();
            } else {
                let mut len = content_len(rest, mode);
                // A lone space between content in this node is kept as is, so commit it with
                // the content around it rather than as a run of its own.
                if white_space.collapsed_space == " " {
                    while rest.as_bytes().get(len) == Some(&b' ') {
                        match content_len(&rest[len + 1..], mode) {
                            0 => break,
                            after => len += 1 + after,
                        }
                    }
                }
                self.flush(runs);
                self.commit(
                    runs,
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + len),
                    UnitKind::CollapsibleText,
                );
                pos += len;
            }
        }
    }

    /// Records a collapsible run at `pos` whose first character is `first_len` bytes long.
    fn collapse_run(
        &mut self,
        changes: &[TextChange],
        pos: usize,
        first_len: usize,
        run_len: usize,
        style: SpanStyle,
        white_space: WhiteSpace,
    ) {
        let source = source_at(changes, pos);
        if let Some(pending) = &mut self.pending {
            pending.wrap |= white_space.wrap;
            self.map.push(UnitKind::Variable, source, self.text.len());
            return;
        }
        let kept_unit = self.map.push(UnitKind::KeptSpace, source, self.text.len());
        self.pending = Some(PendingWhiteSpace {
            kept_unit,
            style,
            space: white_space.collapsed_space,
            start_wrap: white_space.wrap,
            wrap: white_space.wrap,
        });
        if first_len < run_len {
            let source = source_at(changes, pos + first_len);
            self.map.push(UnitKind::Variable, source, self.text.len());
        }
    }

    /// A copy of `style` with `text-wrap-mode: wrap`, as a sibling of `style`, for a kept space
    /// that starts in a `nowrap` span but has white space from a wrapping span.
    fn wrappable_style(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
    ) -> u16 {
        if let Some((base, wrappable)) = self.wrappable_style
            && base == style.style
        {
            return wrappable;
        }
        let wrappable = runs.push_modified_style(
            style.style,
            style.parent,
            [StyleProperty::TextWrapMode(TextWrapMode::Wrap)],
        );
        self.wrappable_style = Some((style.style, wrappable));
        wrappable
    }

    /// Resolves a pending run: it collapses to one space unless it is at the start of the
    /// formatting context or follows a preserved segment break, in which case it is removed.
    fn flush(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.text.is_empty() || self.ends_with_break {
            return;
        }
        let start = self.text.len();
        self.text.push_str(pending.space);
        let range = start..self.text.len();
        let style = if pending.wrap && !pending.start_wrap {
            self.wrappable_style(runs, pending.style)
        } else {
            pending.style.style
        };
        runs.push_style_run(style, range);
        self.map.shift(pending.kept_unit + 1, pending.space.len());
        self.ends_with_break = false;
    }

    /// Commits `text[range]` unchanged, mapping the parts outside `changes` as `exact`.
    fn commit(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        range: Range<usize>,
        exact: UnitKind,
    ) {
        let (base, start) = (self.text.len(), range.start);
        let layout = |at: usize| base + at - start;
        // Changes before `range` were in collapsed white space.
        let mut next = self.next_change;
        while changes
            .get(next)
            .is_some_and(|change| change.text.start < start)
        {
            next += 1;
        }
        let starts_change = |next: usize, at: usize| {
            changes
                .get(next)
                .is_some_and(|change| change.text.start == at)
        };
        if !starts_change(next, start) {
            match changes.get(change_around(changes, start)) {
                Some(change) if change.text.start < start && start < change.text.end => {
                    self.map
                        .push(UnitKind::Variable, change.source.end, layout(start));
                    if change.text.end < range.end && !starts_change(next, change.text.end) {
                        self.map
                            .push(exact, change.source.end, layout(change.text.end));
                    }
                }
                _ => {
                    self.map
                        .push(exact, source_at(changes, start), layout(start));
                }
            }
        }
        // A change that takes up no text belongs to the text before it.
        while let Some(change) = changes.get(next).filter(|change| {
            change.text.start < range.end
                || (change.text.is_empty() && change.text.start == range.end)
        }) {
            next += 1;
            self.map.push(
                UnitKind::Variable,
                change.source.start,
                layout(change.text.start),
            );
            if change.text.end < range.end && !starts_change(next, change.text.end) {
                self.map
                    .push(exact, change.source.end, layout(change.text.end));
            }
        }
        self.next_change = next;
        self.push_out(runs, style, &text[range]);
    }

    fn push_out(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
    ) {
        let start = self.text.len();
        self.text.push_str(text);
        runs.push_style_run(style.style, start..self.text.len());
        self.ends_with_break = text.ends_with(is_segment_break);
    }
}

/// The index of the last change starting at or before `pos`, or `changes.len()` if none does.
#[inline]
fn change_around(changes: &[TextChange], pos: usize) -> usize {
    changes
        .partition_point(|change| change.text.start <= pos)
        .checked_sub(1)
        .unwrap_or(changes.len())
}

/// The source offset of the transformed text offset `pos`.
#[inline]
fn source_at(changes: &[TextChange], pos: usize) -> usize {
    match changes.get(change_around(changes, pos)) {
        None => pos,
        Some(change) if pos < change.text.end => {
            if pos == change.text.start {
                change.source.start
            } else {
                change.source.end
            }
        }
        Some(change) => change.source.end + (pos - change.text.end),
    }
}

/// The length of the content (neither collapsible white space nor a segment break) at the
/// start of `text`.
fn content_len(text: &str, mode: WhiteSpaceCollapse) -> usize {
    text.find(|c| is_collapsible(mode, c) || is_segment_break(c))
        .unwrap_or(text.len())
}
