//! An inline formatting context and outside list markers laid out by Parley.

mod build;
mod layout;

use std::ops::Range;

use blitz_traits::node_id::NodeId;
use kurbo::Rect;
use parley::{
    Affinity, BreakReason, Cluster, ClusterSide, Cursor, PositionedLayoutItem, Run, Selection,
};

use super::TextBrush;
use crate::node::{InlineContent, InlineTextHit, Node};
use crate::text::{FloatClear, FloatSide, InlineText};

pub(crate) use parley_css_text::INLINE_BOX_CHAR;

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

/// An outside list marker, laid out by Parley.
pub type MarkerLayout = parley::Layout<TextBrush>;

/// An inline formatting context laid out by Parley.
#[derive(Clone, Default)]
pub struct TextLayout {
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

impl TextLayout {
    /// The white space at the end of line `line_index`, not counting a forced line break.
    pub fn line_end_whitespace(&self, line_index: usize) -> Option<crate::node::LineEndWhitespace> {
        let line = self.layout.get(line_index)?;
        Some(parley_css_text::line_end_whitespace(
            &self.text,
            &self.layout,
            &line,
            &self.offset_map,
        ))
    }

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

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextLayout")
    }
}

impl InlineText for TextLayout {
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
        let inline_box_chars: Vec<usize> = self
            .boxes
            .iter()
            .filter(|ibox| ibox.kind == InlineLayoutBoxKind::Inline)
            .map(|ibox| ibox.text_index)
            .collect();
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
                if inline_box_chars.contains(&range.start) {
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
}
