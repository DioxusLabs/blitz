//! White space collapsing for an inline formatting context.
//!
//! White space is collapsed here (CSS Text §4.1.1) while recording a [`TextOffsetMap`], and the
//! final collapsed text and style runs are fed directly to Parley's [`StyleRunBuilder`] without
//! Parley rescanning the text.

use std::ops::Range;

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
pub struct WhiteSpace {
    /// `white-space-collapse`.
    pub collapse: WhiteSpaceCollapse,
    /// The space a collapsible run collapses to: U+3000 under `text-transform: full-width`.
    pub collapsed_space: &'static str,
    /// Whether `text-wrap-mode` is `wrap`.
    pub wrap: bool,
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

/// Where the collapser sends style runs and inline boxes, with styles identified by `Style`.
pub(crate) trait StyleRuns {
    type Style: Copy;

    /// Pushes a style run for `range` of the layout text.
    fn push_run(&mut self, style: Self::Style, range: Range<usize>);

    /// Pushes a style run for a kept space that started in a `nowrap` span but has white space
    /// from a wrapping span, so it needs a wrapping copy of `style`.
    fn push_wrappable_run(&mut self, style: Self::Style, range: Range<usize>);

    fn push_inline_box(&mut self, inline_box: InlineBox);
}

/// [`StyleRuns`] for styles identified by their `StyleRunBuilder` index and its parent.
struct Indexed<'r, 'b, B: Brush>(&'r mut StyleRunBuilder<'b, B>);

impl<B: Brush> StyleRuns for Indexed<'_, '_, B> {
    type Style = (u16, Option<u16>);

    fn push_run(&mut self, (style, _): Self::Style, range: Range<usize>) {
        self.0.push_style_run(style, range);
    }

    fn push_wrappable_run(&mut self, (style, parent): Self::Style, range: Range<usize>) {
        let style = self.0.push_modified_style(
            style,
            parent,
            [StyleProperty::TextWrapMode(TextWrapMode::Wrap)],
        );
        self.0.push_style_run(style, range);
    }

    fn push_inline_box(&mut self, inline_box: InlineBox) {
        self.0.push_inline_box(inline_box);
    }
}

/// A collapsible run that will collapse to one space if content follows it.
struct Pending<S> {
    /// The unit of the run's first character, which becomes the kept space.
    kept_unit: usize,
    /// The style of the span where the collapsible run started.
    style: S,
    space: &'static str,
    /// Whether the span where the run started allows wrapping.
    start_wrap: bool,
    /// Whether any span contributing whitespace to this run allows wrapping.
    wrap: bool,
}

/// A range of a text node's transformed text that `text-transform` made from source text of a
/// different length (`ß` → `SS`, a dropped combining mark, a full-width letter). Only its ends
/// map; text outside every change is its source, byte for byte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChange {
    /// The byte range in the source text.
    pub source: Range<usize>,
    /// The byte range in the transformed text that `source` became.
    pub text: Range<usize>,
}

/// Collapses the white space of an inline formatting context's text and records where each
/// part of each source node (identified by `Id`) ended up in the layout text, pushing style
/// runs and inline boxes to a Parley [`StyleRunBuilder`].
pub struct WhiteSpaceCollapser<Id>(Collapser<Id, (u16, Option<u16>)>);

impl<Id> Default for WhiteSpaceCollapser<Id> {
    fn default() -> Self {
        Self(Collapser::default())
    }
}

impl<Id: Copy + Ord> WhiteSpaceCollapser<Id> {
    /// Creates a collapser that clears and reuses `text`'s allocation for the collapsed output.
    pub fn with_text(text: String) -> Self {
        Self(Collapser::with_text(text))
    }

    /// The collapsed text committed so far (not including pending collapsible white space).
    pub fn text(&self) -> &str {
        self.0.text()
    }

    /// Whether the text so far is followed by pending collapsible white space.
    pub fn has_pending_whitespace(&self) -> bool {
        self.0.has_pending_whitespace()
    }

    /// Collapses and pushes the content of the text node `node` under `style_index` (whose parent
    /// in `builder` is `parent_style_index`, or `None` for the root). `text` is `source` after
    /// `text-transform`, which reports where their lengths differ as `changes`, in order.
    #[allow(clippy::too_many_arguments)]
    pub fn push_text<B: Brush>(
        &mut self,
        builder: &mut StyleRunBuilder<'_, B>,
        style_index: u16,
        parent_style_index: Option<u16>,
        node: Id,
        source: &str,
        text: &str,
        changes: &[TextChange],
        white_space: WhiteSpace,
    ) {
        self.0.push_text(
            &mut Indexed(builder),
            (style_index, parent_style_index),
            node,
            source,
            text,
            changes,
            white_space,
        );
    }

    /// Pushes text generated for `node` (e.g. a list marker), which has no source offsets.
    pub fn push_generated<B: Brush>(
        &mut self,
        builder: &mut StyleRunBuilder<'_, B>,
        style_index: u16,
        parent_style_index: Option<u16>,
        node: Id,
        text: &str,
        white_space: WhiteSpace,
    ) {
        self.0.push_generated(
            &mut Indexed(builder),
            (style_index, parent_style_index),
            node,
            text,
            white_space,
        );
    }

    /// Pushes a forced line break element (`<br>`) under `style_index`.
    pub fn push_line_break<B: Brush>(
        &mut self,
        builder: &mut StyleRunBuilder<'_, B>,
        style_index: u16,
        node: Id,
    ) {
        self.0
            .push_line_break(&mut Indexed(builder), (style_index, None), node);
    }

    /// Pushes an in-flow inline box under `style_index`.
    ///
    /// Flushes any pending collapsible white space, appends U+FFFC to the text, pushes the
    /// box to `builder` with its `index` set to that character's byte offset, and returns that
    /// byte offset.
    pub fn push_inline_box<B: Brush>(
        &mut self,
        builder: &mut StyleRunBuilder<'_, B>,
        style_index: u16,
        node: Id,
        inline_box: InlineBox,
    ) -> usize {
        self.0
            .push_inline_box(&mut Indexed(builder), (style_index, None), node, inline_box)
    }

    /// Records the position of an out-of-flow box (e.g. floated or absolutely positioned), which
    /// takes up no character in the text and does not end a collapsible run.
    ///
    /// An out-of-flow box is recorded after any collapsible space before it, in document order,
    /// though Parley anchors it before that space (see [`TextOffsetMap::layout_range`]).
    ///
    /// Returns its byte offset in the text committed so far.
    pub fn push_out_of_flow_box(&mut self, node: Id) -> usize {
        self.0.push_out_of_flow_box(node)
    }

    /// Finishes the formatting context, dropping any white space at its end, and returns the
    /// collapsed layout text and its offset map.
    pub fn finish(self) -> (String, TextOffsetMap<Id>) {
        self.0.finish()
    }
}

/// The collapser behind [`WhiteSpaceCollapser`] and [`InlineBuilder`](crate::InlineBuilder),
/// with the style of each piece of text identified by `S`.
pub(crate) struct Collapser<Id, S> {
    map: TextOffsetMapBuilder<Id>,
    /// The collapsed text committed so far (pending white space isn't).
    text: String,
    ends_with_break: bool,
    pending: Option<Pending<S>>,
    /// The first of the current text node's changes not yet committed.
    next_change: usize,
}

impl<Id, S> Default for Collapser<Id, S> {
    fn default() -> Self {
        Self {
            map: TextOffsetMapBuilder::default(),
            text: String::new(),
            ends_with_break: false,
            pending: None,
            next_change: 0,
        }
    }
}

impl<Id: Copy + Ord, S: Copy> Collapser<Id, S> {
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
        runs: &mut impl StyleRuns<Style = S>,
        style: S,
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
        runs: &mut impl StyleRuns<Style = S>,
        style: S,
        node: Id,
        text: &str,
        white_space: WhiteSpace,
    ) {
        let generated = TextChange {
            source: 0..0,
            text: 0..text.len(),
        };
        self.push_text(runs, style, node, "", text, &[generated], white_space);
    }

    pub(crate) fn push_line_break(
        &mut self,
        runs: &mut impl StyleRuns<Style = S>,
        style: S,
        node: Id,
    ) {
        self.map.begin_node(node);
        self.pending = None;
        let start = self.text.len();
        self.map.push(UnitKind::Identity, 0, start);
        self.text.push('\n');
        runs.push_run(style, start..self.text.len());
        self.ends_with_break = true;
        self.map.end_node(1, self.text.len());
    }

    pub(crate) fn push_inline_box(
        &mut self,
        runs: &mut impl StyleRuns<Style = S>,
        style: S,
        node: Id,
        inline_box: InlineBox,
    ) -> usize {
        self.map.begin_node(node);
        self.flush(runs);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.text.push(INLINE_BOX_CHAR);
        runs.push_run(style, index..self.text.len());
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
        runs: &mut impl StyleRuns<Style = S>,
        style: S,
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
                0..text.len(),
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
                    pos..pos + c.len_utf8(),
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
                    pos..pos + len,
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
        style: S,
        white_space: WhiteSpace,
    ) {
        let source = source_at(changes, pos);
        if let Some(pending) = &mut self.pending {
            pending.wrap |= white_space.wrap;
            self.map.push(UnitKind::Variable, source, self.text.len());
            return;
        }
        let kept_unit = self.map.push(UnitKind::KeptSpace, source, self.text.len());
        self.pending = Some(Pending {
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

    /// Resolves a pending run: it collapses to one space unless it is at the start of the
    /// formatting context or follows a preserved segment break, in which case it is removed.
    fn flush(&mut self, runs: &mut impl StyleRuns<Style = S>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.text.is_empty() || self.ends_with_break {
            return;
        }
        let start = self.text.len();
        self.text.push_str(pending.space);
        let range = start..self.text.len();
        if pending.wrap && !pending.start_wrap {
            runs.push_wrappable_run(pending.style, range);
        } else {
            runs.push_run(pending.style, range);
        }
        self.map.shift(pending.kept_unit + 1, pending.space.len());
        self.ends_with_break = false;
    }

    /// Commits `text[range]` unchanged, mapping the parts outside `changes` as `exact`.
    fn commit(
        &mut self,
        runs: &mut impl StyleRuns<Style = S>,
        style: S,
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

    fn push_out(&mut self, runs: &mut impl StyleRuns<Style = S>, style: S, text: &str) {
        let start = self.text.len();
        self.text.push_str(text);
        runs.push_run(style, start..self.text.len());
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
