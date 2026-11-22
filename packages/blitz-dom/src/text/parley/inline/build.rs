//! Building an inline formatting context's Parley layout from the DOM, and laying out outside
//! list markers.

use blitz_traits::node_id::NodeId;
use parley::{
    FloatedBox, FontContext, FontFamily, InlineBox, LayoutContext, StyleRunBuilder,
    WhiteSpaceCollapse,
};
use parley_web::{CaseTransform, TextTransformer, WhiteSpace, WhiteSpaceCollapser};
use style::properties::ComputedValues;
use stylo_taffy::CopyStyleGetters;

use super::super::{TextBrush, TextContext, stylo_to_parley};
use super::{InlineLayoutBox, InlineLayoutBoxKind, MarkerLayout, TextLayout};
use crate::Node;
use crate::layout::inline::push_inline_content;
use crate::node::Marker;
use crate::text::{InlineBoxKind, InlineBuilder, MarkerEngine, SpanKind};

/// The families a list marker's bullet is set in.
const BULLET_FONT_FAMILY: &str = "Bullet, monospace, sans-serif";

/// Builds the Parley layout of the inline formatting context rooted at
/// `inline_context_root_node_id`.
pub(super) fn build_inline_layout_into(
    nodes: &crate::NodeTree,
    layout_ctx: &mut LayoutContext<TextBrush>,
    font_ctx: &mut FontContext,
    text_transformer: &mut TextTransformer,
    text_layout: &mut TextLayout,
    scale: f32,
    inline_context_root_node_id: NodeId,
) {
    // Get the inline context's root node's text styles
    let root_node = &nodes[inline_context_root_node_id];
    let root_node_style = root_node.primary_styles().or_else(|| {
        root_node
            .parent
            .and_then(|parent_id| nodes[parent_id].primary_styles())
    });

    let parley_style = root_node_style
        .as_ref()
        .map(|s| stylo_to_parley::style(inline_context_root_node_id, s))
        .unwrap_or_else(|| parley::TextStyle {
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            ..Default::default()
        });

    let mut runs = layout_ctx.style_run_builder(font_ctx, scale, true);
    let root_style_index = runs.push_style(parley_style, None);
    if let Some(style) = root_node_style.as_deref() {
        runs.set_base_direction(stylo_to_parley::base_direction(
            style.clone_direction(),
            style.clone_unicode_bidi(),
        ));
    }
    let root_white_space = white_space(root_node_style.as_deref().map(|style| &**style));
    drop(root_node_style);

    text_layout.boxes.clear();
    let root_span = StyleSpan {
        index: root_style_index,
        parent: None,
        white_space: root_white_space,
    };
    let mut builder = ParleyBuilder {
        runs,
        spans: Vec::new(),
        span: root_span,
        root_id: inline_context_root_node_id,
        transformer: text_transformer,
        collapser: WhiteSpaceCollapser::with_text(std::mem::take(&mut text_layout.text)),
        boxes: &mut text_layout.boxes,
    };
    builder
        .transformer
        .word_break(builder.collapser.text().len());
    push_inline_content(nodes, root_node, &mut builder);
    let ParleyBuilder {
        runs, collapser, ..
    } = builder;
    let (text, offset_map) = collapser.finish();
    runs.build_into(&mut text_layout.layout, &text);
    text_layout.text = text;
    text_layout.offset_map = offset_map;
}

/// The white space handling `style` gives its text.
fn white_space(style: Option<&ComputedValues>) -> WhiteSpace {
    let Some(style) = style else {
        return WhiteSpace {
            collapse: WhiteSpaceCollapse::Collapse,
            collapsed_space: " ",
            wrap: true,
        };
    };
    WhiteSpace {
        collapse: stylo_to_parley::white_space_collapse(style.clone_white_space_collapse()),
        collapsed_space: match stylo_to_parley::collapsed_space(style.clone_text_transform()) {
            parley::CollapsedSpace::IdeographicSpace => "\u{3000}",
            parley::CollapsedSpace::Space => " ",
        },
        wrap: style.clone_text_wrap_mode() == stylo_to_parley::stylo::TextWrapMode::Wrap,
    }
}

/// A style pushed to the style run builder, and the style it inherits from.
#[derive(Clone, Copy)]
struct StyleSpan {
    index: u16,
    parent: Option<u16>,
    /// The white space handling of the span's text.
    white_space: WhiteSpace,
}

/// A Parley style run builder, as the walk of the DOM pushes into it.
struct ParleyBuilder<'a, 'b> {
    runs: StyleRunBuilder<'b, TextBrush>,
    /// The spans around the current one.
    spans: Vec<StyleSpan>,
    /// The style the next text is set in.
    span: StyleSpan,
    /// The inline formatting context's root, which generated marker text is mapped to.
    root_id: NodeId,
    /// Applies `text-transform` to text before it is pushed.
    transformer: &'a mut TextTransformer,
    /// Collapses white space before text is pushed, and maps DOM offsets to it.
    collapser: WhiteSpaceCollapser<NodeId>,
    /// The inline, floated and absolutely positioned boxes, in document order.
    boxes: &'a mut Vec<InlineLayoutBox>,
}

impl InlineBuilder for ParleyBuilder<'_, '_> {
    fn push_marker(&mut self, marker: &Marker) {
        let root = self.spans.first().copied().unwrap_or(self.span);
        match marker {
            // Bullet glyphs live in the bundled bullet font. The position-outside
            // path already asks for it; without the same span here a marker like
            // disclosure-closed (U+25B8) falls back to the element's own font and
            // renders as a missing glyph.
            Marker::Char(char) => {
                let index = self.runs.push_modified_style(
                    root.index,
                    None,
                    [parley::StyleProperty::FontFamily(BULLET_FONT_FAMILY.into())],
                );
                self.collapser.push_generated(
                    &mut self.runs,
                    index,
                    None,
                    self.root_id,
                    &format!("{char} "),
                    root.white_space,
                );
            }
            Marker::String(str) => self.collapser.push_generated(
                &mut self.runs,
                root.index,
                None,
                self.root_id,
                str,
                root.white_space,
            ),
        }
        // The marker is a box of its own, so the content's words do not continue from it.
        self.transformer.word_break(self.collapser.text().len());
    }

    fn push_span(&mut self, node: &Node, style: &ComputedValues, kind: SpanKind) {
        let white_space = white_space(Some(style));
        let span = match kind {
            // A `display: contents` element keeps only its white space handling.
            SpanKind::Contents => StyleSpan {
                index: self.runs.push_modified_style(
                    self.span.index,
                    self.span.parent,
                    [
                        parley::StyleProperty::WhiteSpaceCollapse(
                            stylo_to_parley::white_space_collapse(
                                style.clone_white_space_collapse(),
                            ),
                        ),
                        parley::StyleProperty::TextWrapMode(stylo_to_parley::text_wrap_mode(
                            style.clone_text_wrap_mode(),
                        )),
                        parley::StyleProperty::CollapsedSpace(stylo_to_parley::collapsed_space(
                            style.clone_text_transform(),
                        )),
                    ],
                ),
                parent: self.span.parent,
                white_space,
            },
            _ => StyleSpan {
                index: self.runs.push_style(
                    stylo_to_parley::style(node.id, style),
                    Some(self.span.index),
                ),
                parent: Some(self.span.index),
                white_space,
            },
        };
        self.spans.push(std::mem::replace(&mut self.span, span));
    }

    #[inline]
    fn pop_span(&mut self, _kind: SpanKind) {
        if let Some(span) = self.spans.pop() {
            self.span = span;
        }
    }

    #[inline]
    fn push_text(&mut self, node: &Node, text: &str, style: Option<&ComputedValues>) {
        let transform = style.map_or(CaseTransform::NONE, stylo_to_parley::case_transform);
        let (pushed, changes) = self.transformer.transform(
            text,
            &transform,
            self.collapser.text(),
            self.collapser.has_pending_whitespace(),
        );
        self.collapser.push_text(
            &mut self.runs,
            self.span.index,
            self.span.parent,
            node.id,
            text,
            pushed,
            changes,
            self.span.white_space,
        );
    }

    fn push_inline_box(&mut self, node: &Node, style: &ComputedValues, kind: InlineBoxKind) {
        let (kind, text_index) = match kind {
            InlineBoxKind::Absolute => (
                InlineLayoutBoxKind::Absolute,
                self.collapser.push_out_of_flow_box(node.id),
            ),
            InlineBoxKind::Float if cfg!(feature = "floats") => {
                let index = self.collapser.push_out_of_flow_box(node.id);
                self.runs.push_floated_box(FloatedBox {
                    id: node.id.as_u64(),
                    index,
                });
                (InlineLayoutBoxKind::Floated, index)
            }
            InlineBoxKind::Atomic | InlineBoxKind::Float => {
                let index = self.collapser.push_inline_box(
                    &mut self.runs,
                    self.span.index,
                    node.id,
                    InlineBox {
                        id: node.id.as_u64(),
                        // Overridden by push_inline_box method
                        index: 0,
                        // Width and height are set during layout
                        width: 0.0,
                        height: 0.0,
                        baseline: None,
                        vertical_align: stylo_to_parley::vertical_align(style),
                    },
                );
                self.transformer.word_break(self.collapser.text().len());
                (InlineLayoutBoxKind::Inline, index)
            }
        };
        self.boxes.push(InlineLayoutBox {
            node_id: node.id,
            text_index,
            kind,
        });
    }

    fn push_line_break(&mut self, node: &Node, _style: &ComputedValues) {
        self.collapser
            .push_line_break(&mut self.runs, self.span.index, node.id);
        self.transformer.word_break(self.collapser.text().len());
    }

    #[inline]
    fn push_break_opportunity(&mut self, _node: &Node) {
        // TODO: `<wbr>` is not implemented.
    }
}

impl MarkerEngine for MarkerLayout {
    fn build(
        cx: &mut TextContext,
        node: NodeId,
        style: &ComputedValues,
        marker: &Marker,
        bullet: bool,
        scale: f32,
    ) -> Self {
        let mut parley_style = stylo_to_parley::style(node, style);
        // The UA stylesheet gives `::marker` `white-space: pre` (CSS Lists 3
        // §3.1). Without it the tree builder collapses the trailing space of
        // "1. " away and an outside marker ends flush against the item text.
        parley_style.white_space_collapse = parley::WhiteSpaceCollapse::Preserve;

        // Override the font to our specific bullet font when rendering bullets
        if bullet {
            parley_style.font_family = FontFamily::from(BULLET_FONT_FAMILY);
        }

        // Create a parley tree builder
        let mut font_ctx = cx.font_ctx.lock().unwrap();
        let mut builder = cx
            .layout_ctx
            .tree_builder(&mut font_ctx, scale, true, &parley_style);

        match marker {
            Marker::Char(char) => {
                let mut buf = [0u8; 4];
                builder.push_text(char.encode_utf8(&mut buf));
            }
            Marker::String(str) => builder.push_text(str),
        };

        let mut layout = builder.build().0;
        let width = layout.calculate_content_widths().max;
        layout.break_all_lines(Some(width));
        layout
    }
}
