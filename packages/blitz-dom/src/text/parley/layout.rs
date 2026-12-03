//! An inline formatting context and outside list markers laid out by Parley.

mod build;
mod lines;
mod marker;

use std::ops::Range;

use blitz_traits::node_id::NodeId;
use kurbo::Rect;
use parley::{
    Affinity, BreakReason, Cluster, ClusterSide, Cursor, PositionedLayoutItem, Run, Selection,
};

#[cfg(feature = "parallel-construct")]
use std::cell::RefCell;

#[cfg(feature = "parallel-construct")]
use parley::LayoutContext;

use super::ParleyTextContext;
use super::TextBrush;
use crate::node::{InlineContent, InlineTextHit, Node};
use crate::text::{
    BoxMeasure, ContentWidths, DeviceExclusions, FloatClear, FloatSide, LineExclusions,
    LinesExtent, Placement, TTextLayout,
};
use crate::text::{Glyph, GlyphRun, GlyphRunMetrics, TextLine};
#[cfg(feature = "parallel-construct")]
use lines::{LAYOUT_CTX, TEXT_TRANSFORMER};
pub use marker::ParleyMarkerLayout;

pub(crate) use parley_web::INLINE_BOX_CHAR;

/// What an inline box is to the lines of its formatting context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineLayoutBoxKind {
    Inline,
    Floated,
    Absolute,
}

/// An inline, floated or absolutely positioned box of an inline formatting context.
#[derive(Clone, Copy, Debug)]
pub(crate) struct InlineLayoutBox {
    pub node_id: NodeId,
    /// The byte offset in the text the box sits at.
    pub text_index: usize,
    pub kind: InlineLayoutBoxKind,
}

/// An inline formatting context laid out by Parley.
#[derive(Clone, Default)]
pub struct ParleyTextLayout {
    pub(crate) text: String,
    /// Maps DOM offsets in the formatting context to byte offsets in `text`, and back.
    pub offset_map: crate::node::TextOffsetMap,
    /// Parley's layout of the text and inline boxes, which the renderer paints.
    pub layout: parley::Layout<TextBrush>,
    /// The inline, floated and absolutely positioned boxes, in document order.
    pub(crate) boxes: Vec<InlineLayoutBox>,
    /// The floats, as the lines place them: each one's node, side, `clear` and margin box's size in device
    /// pixels.
    floats: Vec<(u64, FloatSide, FloatClear, f32, f32)>,
    /// The bottoms of the last two line boxes (indexed by line index % 2), in device pixels,
    /// including any space skipped to move them down past floats.
    line_bottoms: [f64; 2],
    /// How many lines were broken around floats.
    lines_broken_around_floats: usize,
}

impl ParleyTextLayout {
    /// Whether `byte_index` of `text` is the U+FFFC character that stands in for an in-flow
    /// inline box.
    pub fn is_inline_box_char(&self, byte_index: usize) -> bool {
        self.text
            .get(byte_index..)
            .is_some_and(|rest| rest.starts_with(INLINE_BOX_CHAR))
            && self
                .boxes
                .iter()
                .any(|b| b.text_index == byte_index && b.kind == InlineLayoutBoxKind::Inline)
    }

    /// The byte index in `text` of the U+FFFC character that stands in for `node_id`, if it is
    /// an in-flow inline box of this layout.
    pub fn inline_box_char_index(&self, node_id: NodeId) -> Option<usize> {
        self.boxes
            .iter()
            .find(|b| b.node_id == node_id && b.kind == InlineLayoutBoxKind::Inline)
            .map(|b| b.text_index)
    }

    /// The byte index and node id of each box in document order.
    pub fn boxes_in_document_order(&self) -> impl Iterator<Item = (usize, NodeId)> + '_ {
        self.boxes.iter().map(|b| (b.text_index, b.node_id))
    }
}

impl std::fmt::Debug for ParleyTextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ParleyTextLayout")
    }
}

impl TTextLayout for ParleyTextLayout {
    type Context = ParleyTextContext;

    #[inline]
    fn scale(&self) -> f32 {
        self.layout.scale()
    }

    #[inline]
    fn text(&self) -> &str {
        &self.text
    }

    #[inline]
    fn text_len(&self) -> usize {
        self.text.len()
    }

    fn selected_text(&self, start: usize, end: usize) -> impl Iterator<Item = &str> {
        // The U+FFFC characters that stand in for in-flow inline boxes are not text.
        let text = self.text.get(start..end).map_or("", |_| self.text.as_str());
        let mut boxes = self
            .boxes
            .iter()
            .filter(move |ibox| {
                ibox.kind == InlineLayoutBoxKind::Inline
                    && ibox.text_index >= start
                    && ibox.text_index < end
            })
            .map(|ibox| ibox.text_index);
        let mut from = (!text.is_empty()).then_some(start);
        std::iter::from_fn(move || {
            loop {
                let piece_start = from?;
                let piece_end = boxes.next();
                from = piece_end.map(|index| index + INLINE_BOX_CHAR.len_utf8());
                let piece = &text[piece_start..piece_end.unwrap_or(end)];
                if !piece.is_empty() {
                    return Some(piece);
                }
            }
        })
    }

    fn logical_content(&self) -> impl Iterator<Item = InlineContent> {
        let mut lines = self.layout.lines();
        let mut boxes = self.boxes.iter().peekable();
        // The U+FFFC characters that stand in for in-flow inline boxes, which are not text
        let mut inline_box_chars = self
            .boxes
            .iter()
            .filter(|ibox| ibox.kind == InlineLayoutBoxKind::Inline)
            .map(|ibox| ibox.text_index)
            .peekable();
        // The current line's runs, sorted from visual into logical order for bidi text
        let mut runs: Vec<Run<'_, TextBrush>> = Vec::new();
        let mut next_run = 0;
        let mut clusters = None;
        // The node of the last cluster's style, which the clusters after it mostly share
        let mut style = None;
        // A cluster read but not yet taken in, which waits for the items before it
        let mut held: Option<(NodeId, Range<usize>)> = None;
        // The text taken in since the last item, all of one node
        let mut pending: Option<(NodeId, Range<usize>)> = None;
        let text = |(node_id, range)| InlineContent::Text { node_id, range };
        std::iter::from_fn(move || {
            loop {
                let (node_id, range) = match held.take() {
                    Some(cluster) => cluster,
                    None => {
                        let Some(cluster) = clusters.as_mut().and_then(Iterator::next) else {
                            while next_run >= runs.len() {
                                let Some(line) = lines.next() else {
                                    // The text read last, then the boxes after the last line
                                    if let Some(read) = pending.take() {
                                        return Some(text(read));
                                    }
                                    let ibox = boxes.next()?;
                                    return Some(InlineContent::Box(ibox.node_id));
                                };
                                runs.clear();
                                runs.extend(line.runs());
                                runs.sort_by_key(|run| run.text_range().start);
                                next_run = 0;
                            }
                            clusters = runs.get(next_run).map(Run::clusters);
                            next_run += 1;
                            continue;
                        };
                        let index = cluster.style_index();
                        let node_id = match style {
                            Some((styled, node_id)) if styled == index => node_id,
                            _ => {
                                let node_id = cluster.style().brush.id;
                                style = Some((index, node_id));
                                node_id
                            }
                        };
                        (node_id, cluster.text_range())
                    }
                };
                // The boxes before the cluster come first, after the text read before them
                if boxes
                    .peek()
                    .is_some_and(|ibox| ibox.text_index <= range.start)
                {
                    held = Some((node_id, range));
                    if let Some(read) = pending.take() {
                        return Some(text(read));
                    }
                    if let Some(ibox) = boxes.next() {
                        return Some(InlineContent::Box(ibox.node_id));
                    }
                    continue;
                }
                // Clusters come in logical order, so the box characters before this one are passed
                while inline_box_chars
                    .next_if(|&index| index < range.start)
                    .is_some()
                {}
                if inline_box_chars.next_if_eq(&range.start).is_some() {
                    continue;
                }
                match &mut pending {
                    Some((read_id, read)) if *read_id == node_id && read.end == range.start => {
                        read.end = range.end;
                    }
                    _ => {
                        if let Some(read) = pending.replace((node_id, range)) {
                            return Some(text(read));
                        }
                    }
                }
            }
        })
    }

    #[inline]
    fn source_offset(&self, node_id: NodeId, offset: usize) -> Option<usize> {
        self.offset_map.layout_offset(node_id, offset)
    }

    fn first_baseline(&self) -> Option<f32> {
        let line = self.layout.lines().next()?;
        Some(line.metrics().baseline / self.layout.scale())
    }

    fn hit_test(&self, x: f32, y: f32, exact: bool) -> Option<InlineTextHit> {
        let layout = &self.layout;
        let point = (x * layout.scale(), y * layout.scale());
        let (cluster, side) = if exact {
            Cluster::from_point_exact(layout, point.0, point.1)?
        } else {
            Cluster::from_point(layout, point.0, point.1)?
        };
        let leading = side == ClusterSide::Left;
        let byte_offset = if cluster.is_rtl() {
            if leading {
                cluster.text_range().end
            } else {
                cluster.text_range().start
            }
        } else if leading || cluster.is_line_break() == Some(BreakReason::Explicit) {
            cluster.text_range().start
        } else {
            cluster.text_range().end
        };
        Some(InlineTextHit {
            node_id: cluster.style().brush.id,
            byte_offset,
        })
    }

    fn for_each_selection_rect(&self, start: usize, end: usize, mut f: impl FnMut(Rect)) {
        let layout = &self.layout;
        let anchor = Cursor::from_byte_index(layout, start, Affinity::Downstream);
        let focus = Cursor::from_byte_index(layout, end, Affinity::Downstream);
        let selection = Selection::new(anchor, focus);
        selection.geometry_with(layout, |rect, _| {
            f(Rect::new(rect.x0, rect.y0, rect.x1, rect.y1));
        });
    }

    fn fragment_rects(&self, root: &Node, node: &Node) -> impl Iterator<Item = taffy::Rect<f32>> {
        let layout = &self.layout;
        let scale = layout.scale();

        // Walk up the DOM parent chain from `id` to check whether it is (or is
        // inside) the target node, stopping at the inline root.
        let root_id = root.id;
        let is_in_target = move |mut id: NodeId| -> bool {
            loop {
                if id == node.id {
                    return true;
                }
                if id == root_id {
                    return false;
                }
                match node.with(id).parent {
                    Some(parent) => id = parent,
                    None => return false,
                }
            }
        };

        let root_layout = root.unrounded_layout();
        let content_box_inset = root_layout.padding + root_layout.border;
        let origin_x = content_box_inset.left;
        let origin_y = content_box_inset.top;

        fn union(acc: &mut Option<taffy::Rect<f32>>, left: f32, top: f32, right: f32, bottom: f32) {
            *acc = Some(match *acc {
                Some(rect) => taffy::Rect {
                    left: rect.left.min(left),
                    top: rect.top.min(top),
                    right: rect.right.max(right),
                    bottom: rect.bottom.max(bottom),
                },
                None => taffy::Rect {
                    left,
                    top,
                    right,
                    bottom,
                },
            });
        }

        // One rect per line box: the union of all of the target's fragments on that line
        layout.lines().filter_map(move |line| {
            let line_metrics = line.metrics();
            let mut line_rect: Option<taffy::Rect<f32>> = None;

            for item in line.items() {
                match item {
                    PositionedLayoutItem::GlyphRun(glyph_run) => {
                        if !is_in_target(glyph_run.style().brush.id) {
                            continue;
                        }
                        let x0 = glyph_run.offset();
                        let x1 = x0 + glyph_run.advance();
                        // Use the line box's block extent rather than the
                        // run's font ascent/descent: fonts with small
                        // typographic metrics would otherwise produce rects
                        // that clip the rendered glyphs. This matches the
                        // geometry used for text selection highlights.
                        let y0 = line_metrics.block_min_coord;
                        let y1 = line_metrics.block_max_coord;
                        union(&mut line_rect, x0, y0, x1, y1);
                    }
                    PositionedLayoutItem::InlineBox(inline_box) => {
                        if !is_in_target(NodeId::from_u64(inline_box.id)) {
                            continue;
                        }
                        let x0 = inline_box.x;
                        let y0 = inline_box.y;
                        union(
                            &mut line_rect,
                            x0,
                            y0,
                            x0 + inline_box.width,
                            y0 + inline_box.height,
                        );
                    }
                }
            }

            line_rect.map(|rect| taffy::Rect {
                left: origin_x + rect.left / scale,
                top: origin_y + rect.top / scale,
                right: origin_x + rect.right / scale,
                bottom: origin_y + rect.bottom / scale,
            })
        })
    }

    fn lines(
        &self,
    ) -> impl Iterator<
        Item = TextLine<
            impl Iterator<Item = GlyphRun<'_, impl Iterator<Item = Glyph> + Clone>> + Clone,
        >,
    > {
        lines(&self.layout)
    }

    fn debug_print(&self) {
        println!("Size: {}x{}", self.layout.width(), self.layout.height());
        println!("Text content: {:?}", self.text);
        println!("Inline Boxes:");
        for ibox in &self.boxes {
            print!("({:?} id: {}) ", ibox.kind, ibox.node_id);
        }
        println!();
        println!("Lines:");
        for (i, line) in self.layout.lines().enumerate() {
            let metrics = line.metrics();
            let x = metrics.inline_min_coord;
            let y = metrics.block_min_coord;
            let w = metrics.inline_max_coord - metrics.inline_min_coord;
            let h = metrics.block_max_coord - metrics.block_min_coord;
            println!("Line {i}: x:{x} y:{y} width:{w} height:{h}");
            for item in line.items() {
                print!("  ");
                match item {
                    PositionedLayoutItem::GlyphRun(run) => {
                        print!(
                            "RUN (x: {}, w: {}) ",
                            run.offset().round(),
                            run.run().advance()
                        )
                    }
                    PositionedLayoutItem::InlineBox(ibox) => print!(
                        "BOX (id: {} x: {} y: {} w: {}, h: {})",
                        ibox.id,
                        ibox.x.round(),
                        ibox.y.round(),
                        ibox.width.round(),
                        ibox.height.round()
                    ),
                }
                println!();
            }
        }
    }

    fn build_layouts(
        cx: &mut ParleyTextContext,
        nodes: &crate::NodeTree,
        scale: f32,
        layouts: &mut [(NodeId, &mut Self)],
    ) {
        #[cfg(feature = "parallel-construct")]
        {
            use rayon::prelude::*;
            let cx = &*cx;
            layouts.par_iter_mut().for_each(|(node_id, layout)| {
                let mut layout_ctx = LAYOUT_CTX
                    .take()
                    .unwrap_or_else(|| Box::new(LayoutContext::new()));
                let mut text_transformer = TEXT_TRANSFORMER.take().unwrap_or_default();
                let mut font_ctx = cx
                    .thread_font_contexts
                    .get_or(|| RefCell::new(Box::new(cx.font_ctx.lock().unwrap().clone())))
                    .borrow_mut();
                build::build_inline_layout_into(
                    nodes,
                    &mut layout_ctx,
                    &mut font_ctx,
                    &mut text_transformer,
                    layout,
                    scale,
                    *node_id,
                );
                LAYOUT_CTX.set(Some(layout_ctx));
                TEXT_TRANSFORMER.set(Some(text_transformer));
            });
        }
        #[cfg(not(feature = "parallel-construct"))]
        for (node_id, layout) in layouts {
            build::build_inline_layout_into(
                nodes,
                &mut cx.layout_ctx,
                &mut cx.font_ctx.lock().unwrap(),
                &mut cx.text_transformer,
                layout,
                scale,
                *node_id,
            );
        }
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.holds_nothing()
    }

    fn prepare(
        &mut self,
        sizes: &[BoxMeasure],
        style: Option<&::style::properties::ComputedValues>,
    ) {
        self.prepare_lines(sizes, style);
    }

    fn content_widths(&mut self) -> ContentWidths {
        let scale = self.layout.scale();
        let widths = self.widths();
        ContentWidths {
            min: widths.min / scale,
            max: widths.max / scale,
            float_min: widths.float_min / scale,
        }
    }

    fn break_lines(
        &mut self,
        width: f32,
        padding_border: f32,
        style: Option<&::style::properties::ComputedValues>,
        exclusions: &mut impl LineExclusions,
    ) {
        let scale = self.layout.scale();
        self.break_into_lines(
            width * scale,
            padding_border * scale,
            style,
            &mut DeviceExclusions { exclusions, scale },
        );
    }

    fn extent(&self) -> LinesExtent {
        let scale = self.layout.scale();
        let extent = self.lines_extent();
        LinesExtent {
            height: extent.height / scale,
            width: extent.width / scale,
            first_baseline: extent.first_baseline.map(|baseline| baseline / scale),
            last_baseline: extent.last_baseline.map(|baseline| baseline / scale),
        }
    }

    fn placements(&self) -> impl Iterator<Item = Placement> {
        let scale = self.layout.scale();
        self.box_placements().map(move |placement| Placement {
            x: placement.x / scale,
            top: placement.top / scale,
            line_top: placement.line_top / scale,
            line_bottom: placement.line_bottom / scale,
            block_start: placement.block_start / scale,
            ..placement
        })
    }
}

/// The lines of a Parley layout as they are painted, for [`TTextLayout::lines`].
pub fn lines(
    layout: &parley::Layout<TextBrush>,
) -> impl Iterator<
    Item = TextLine<
        impl Iterator<Item = GlyphRun<'_, impl Iterator<Item = Glyph> + Clone>> + Clone,
    >,
> {
    layout.lines().map(|line| {
        let metrics = line.metrics();
        TextLine {
            baseline: metrics.baseline,
            block_min: metrics.block_min_coord,
            block_max: metrics.block_max_coord,
            runs: line.items().filter_map(|item| {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    return None;
                };
                let run = glyph_run.run();
                let font_metrics = run.font_metrics();
                let style = glyph_run.style();
                Some(GlyphRun {
                    node_id: style.brush.id,
                    font: run.font(),
                    font_size: run.font_size(),
                    normalized_coords: run.normalized_coords(),
                    skew: run.synthesis().skew(),
                    offset: glyph_run.offset(),
                    advance: glyph_run.advance(),
                    baseline: glyph_run.baseline(),
                    metrics: GlyphRunMetrics {
                        ascent: font_metrics.ascent,
                        descent: font_metrics.descent,
                        underline_offset: font_metrics.underline_offset,
                        underline_size: font_metrics.underline_size,
                        strikethrough_size: font_metrics.strikethrough_size,
                    },
                    composing: style.underline.is_some(),
                    glyphs: glyph_run.positioned_glyphs().map(|glyph| Glyph {
                        id: glyph.id,
                        x: glyph.x,
                        y: glyph.y,
                    }),
                })
            }),
        }
    })
}
