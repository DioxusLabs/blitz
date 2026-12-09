//! A builder for an inline formatting context that does CSS white space collapsing and
//! `text-transform` as it goes.

use std::ops::Range;

use parley::{
    BaseDirection, Brush, DictionaryProvider, FloatedBox, InlineBox, Layout, LineBreakOverrideFn,
    StyleProperty, StyleRunBuilder, TextStyle, TextWrapMode,
};

use crate::collapse::{Collapser, WhiteSpace};
use crate::{CaseTransform, TextOffsetMap, TextTransformer};

/// Builds the text and style runs of an inline formatting context from a tree of styled spans,
/// collapsing white space and applying `text-transform` the way CSS does, and records a
/// [`TextOffsetMap`] between offsets in the source text nodes (identified by `Id`) and offsets
/// in the layout text.
///
/// Open spans with [`push_span`](Self::push_span) and close them with
/// [`pop_span`](Self::pop_span), and push content into the current span with the other `push_*`
/// methods. Then call [`build_into`](Self::build_into).
pub struct InlineBuilder<'a, B: Brush, Id> {
    runs: StyleRunBuilder<'a, B>,
    transformer: &'a mut TextTransformer,
    collapser: Collapser<Id>,
    /// Every span pushed so far, kept after it is popped because pending white space that
    /// started in it can be flushed later.
    spans: Vec<Span>,
    current: usize,
}

struct Span {
    /// The span's entry in the `StyleRunBuilder`'s style table.
    style: u16,
    /// Its parent's entry (`None` for the root).
    parent_style: Option<u16>,
    /// Its parent span (`None` for the root).
    parent: Option<usize>,
    white_space: WhiteSpace,
    transform: CaseTransform,
    /// A copy of `style` with `text-wrap-mode: wrap`, as a sibling of `style`, for a collapsed
    /// space that starts in this span while it is `nowrap` but is followed by a wrapping span's
    /// white space. Created the first time it is needed.
    wrappable_style: Option<u16>,
}

impl<'a, B: Brush, Id: Copy + Ord> InlineBuilder<'a, B, Id> {
    /// Creates a builder that emits into `runs`, which must not have any styles or runs pushed
    /// yet, with the root span styled `root_style` and transformed with `root_transform`.
    ///
    /// The layout text is built in `text`'s allocation, after clearing it.
    pub fn new(
        mut runs: StyleRunBuilder<'a, B>,
        transformer: &'a mut TextTransformer,
        root_style: TextStyle<'_, '_, B>,
        root_transform: CaseTransform,
        text: String,
    ) -> Self {
        transformer.word_break(0);
        let white_space = WhiteSpace::from_style(&root_style);
        let style = runs.push_style(root_style, None);
        Self {
            runs,
            transformer,
            collapser: Collapser::with_text(text),
            spans: vec![Span {
                style,
                parent_style: None,
                parent: None,
                white_space,
                transform: root_transform,
                wrappable_style: None,
            }],
            current: 0,
        }
    }

    /// Opens a span nested in the current span, styled `style` and transformed with
    /// `transform`. Its [`TextStyle::vertical_align`] resolves against the current span.
    pub fn push_span(&mut self, style: TextStyle<'_, '_, B>, transform: CaseTransform) {
        let parent = &self.spans[self.current];
        let white_space = WhiteSpace::from_style(&style);
        let parent_style = Some(parent.style);
        let style = self.runs.push_style(style, parent_style);
        self.open(style, parent_style, white_space, transform);
    }

    /// Opens a span styled as the current span with `properties` applied and transformed with
    /// `transform`, for content that doesn't form a box of its own (e.g. `display: contents`).
    /// Its [`TextStyle::vertical_align`] isn't applied again.
    pub fn push_modified_span<'p>(
        &mut self,
        properties: impl IntoIterator<Item = StyleProperty<'p, B>>,
        transform: CaseTransform,
    ) {
        let parent = &self.spans[self.current];
        let mut white_space = parent.white_space;
        let parent_style = parent.parent_style;
        let style = self.runs.push_modified_style(
            parent.style,
            parent_style,
            properties
                .into_iter()
                .inspect(|property| white_space.apply(property)),
        );
        self.open(style, parent_style, white_space, transform);
    }

    fn open(
        &mut self,
        style: u16,
        parent_style: Option<u16>,
        white_space: WhiteSpace,
        transform: CaseTransform,
    ) {
        self.spans.push(Span {
            style,
            parent_style,
            parent: Some(self.current),
            white_space,
            transform,
            wrappable_style: None,
        });
        self.current = self.spans.len() - 1;
    }

    /// Closes the current span.
    ///
    /// # Panics
    ///
    /// Panics if the current span is the root span.
    pub fn pop_span(&mut self) {
        self.current = self.spans[self.current]
            .parent
            .expect("InlineBuilder::pop_span called without an open span");
    }

    /// Pushes the content `source` of the text node `node`, transformed and with its white
    /// space collapsed as the current span's style says.
    #[inline]
    pub fn push_text(&mut self, node: Id, source: &str) {
        let span = &self.spans[self.current];
        let white_space = span.white_space;
        let (text, changes) = self.transformer.transform(
            source,
            &span.transform,
            self.collapser.text(),
            self.collapser.has_pending_whitespace(),
        );
        let mut runs = SpanRuns {
            runs: &mut self.runs,
            spans: &mut self.spans,
        };
        self.collapser.push_text(
            &mut runs,
            self.current,
            node,
            source,
            text,
            changes,
            white_space,
        );
    }

    /// Pushes text generated for `node` (e.g. a list marker), which has no source offsets and
    /// isn't transformed.
    pub fn push_generated_text(&mut self, node: Id, text: &str) {
        let white_space = self.spans[self.current].white_space;
        let mut runs = SpanRuns {
            runs: &mut self.runs,
            spans: &mut self.spans,
        };
        self.collapser
            .push_generated(&mut runs, self.current, node, text, white_space);
    }

    /// Pushes a forced line break (e.g. `<br>`) for `node`.
    pub fn push_line_break(&mut self, node: Id) {
        let mut runs = SpanRuns {
            runs: &mut self.runs,
            spans: &mut self.spans,
        };
        self.collapser
            .push_line_break(&mut runs, self.current, node);
        self.push_word_boundary();
    }

    /// Pushes an in-flow inline box for `node`, with its `index` set to the byte offset of its
    /// U+FFFC in the layout text, and returns that offset.
    pub fn push_inline_box(&mut self, node: Id, inline_box: InlineBox) -> usize {
        let mut runs = SpanRuns {
            runs: &mut self.runs,
            spans: &mut self.spans,
        };
        let index = self
            .collapser
            .push_inline_box(&mut runs, self.current, node, inline_box);
        self.push_word_boundary();
        index
    }

    /// Pushes a floated box for `node`, with its `index` set to its byte offset in the layout
    /// text, and returns that offset. It takes up no text and doesn't end a collapsible run.
    pub fn push_floated_box(&mut self, node: Id, floated_box: FloatedBox) -> usize {
        let index = self.collapser.push_out_of_flow_box(node);
        self.runs.push_floated_box(FloatedBox {
            index,
            ..floated_box
        });
        index
    }

    /// Records the position of an out-of-flow box that Parley doesn't lay out (e.g. absolutely
    /// positioned) for `node`, and returns its byte offset in the layout text.
    pub fn push_out_of_flow_box(&mut self, node: Id) -> usize {
        self.collapser.push_out_of_flow_box(node)
    }

    /// Forces a word boundary for `text-transform: capitalize` at the end of the text so far.
    pub fn push_word_boundary(&mut self) {
        self.transformer.word_break(self.collapser.text().len());
    }

    /// Starts a new shaping segment at the end of the text so far (before any pending
    /// collapsible white space).
    pub fn push_shaping_split(&mut self) {
        self.runs.push_shaping_split(self.collapser.text().len());
    }

    /// The layout text so far, not including pending collapsible white space.
    pub fn text(&self) -> &str {
        self.collapser.text()
    }

    /// Whether the text so far is followed by pending collapsible white space.
    pub fn has_pending_whitespace(&self) -> bool {
        self.collapser.has_pending_whitespace()
    }

    /// Sets the base direction of the paragraph.
    pub fn set_base_direction(&mut self, base_direction: BaseDirection) {
        self.runs.set_base_direction(base_direction);
    }

    /// Sets a callback that overrides the line break opportunities Parley finds.
    pub fn set_line_break_override(&mut self, overrides: Option<&'a LineBreakOverrideFn>) {
        self.runs.set_line_break_override(overrides);
    }

    /// Sets the dictionary provider for line breaking.
    pub fn set_dictionary_provider(&mut self, provider: Option<&'a dyn DictionaryProvider>) {
        self.runs.set_dictionary_provider(provider);
    }

    /// Drops any white space at the end of the text, builds `layout`, and returns the layout
    /// text and its offset map.
    pub fn build_into(self, layout: &mut Layout<B>) -> (String, TextOffsetMap<Id>) {
        let (text, map) = self.collapser.finish();
        self.runs.build_into(layout, &text);
        (text, map)
    }
}

/// Where the collapser sends style runs and inline boxes, with styles identified by their span.
pub(crate) struct SpanRuns<'r, 'a, B: Brush> {
    runs: &'r mut StyleRunBuilder<'a, B>,
    spans: &'r mut [Span],
}

impl<B: Brush> SpanRuns<'_, '_, B> {
    /// Pushes a style run for `range` of the layout text.
    #[inline]
    pub(crate) fn push_run(&mut self, span: usize, range: Range<usize>) {
        self.runs.push_style_run(self.spans[span].style, range);
    }

    /// Pushes a style run for a kept space that started in a `nowrap` span but has white space
    /// from a wrapping span, so it needs a wrapping copy of the span's style.
    #[inline]
    pub(crate) fn push_wrappable_run(&mut self, span: usize, range: Range<usize>) {
        let span = &mut self.spans[span];
        let style = *span.wrappable_style.get_or_insert_with(|| {
            self.runs.push_modified_style(
                span.style,
                span.parent_style,
                [StyleProperty::TextWrapMode(TextWrapMode::Wrap)],
            )
        });
        self.runs.push_style_run(style, range);
    }

    #[inline]
    pub(crate) fn push_inline_box(&mut self, inline_box: InlineBox) {
        self.runs.push_inline_box(inline_box);
    }
}
