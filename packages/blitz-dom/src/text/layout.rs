//! Inline text construction and layout.

use blitz_traits::node_id::NodeId;
use kurbo::Rect;

use super::{InlineContent, InlineContentSource, InlineTextHit, TTextLayout as _, backend};

/// The backend's layout of an inline formatting context's lines.
type BackendLayout = backend::TextLayout;

/// An inline formatting context: the text backend's layout of its lines, and where Blitz put
/// them in the inline root's content box.
///
/// Its reads are the backend's [`TTextLayout`](super::TTextLayout) reads, moved to be relative to the inline root's
/// content box, where the backend's are relative to the top of its lines.
#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    /// The lines, as the text backend lays them out.
    pub backend: BackendLayout,
    /// How far `align-content` moves the line boxes down the content box, in CSS pixels.
    pub(crate) block_offset: f32,
    /// The offset (in CSS px) between the content box's unrounded and rounded positions.
    pub content_box_subpixel_offset: taffy::Point<f32>,
    /// The out-of-flow positions for which some inline span with an inline box below it is a
    /// containing block (as `SPAN_*_CB` flags). The inline root claims those boxes in its place.
    /// Set by each `RunMode::PerformLayout` run of inline layout.
    pub(crate) span_cb_flags: stylo_taffy::StyleFlags,
}

impl TextLayout {
    /// How far `align-content` moves the line boxes down the content box, in CSS pixels.
    #[inline]
    pub fn block_offset(&self) -> f32 {
        self.block_offset
    }

    /// Builds the content of each inline formatting context in `layouts` from the DOM: see
    /// [`TTextLayout::build_layouts`](super::TTextLayout::build_layouts).
    pub(crate) fn build_layouts(
        cx: &mut backend::TextContext,
        content: &impl InlineContentSource,
        scale: f32,
        layouts: &mut [(NodeId, Box<Self>)],
    ) {
        let mut backends: Vec<_> = layouts
            .iter_mut()
            .map(|(node_id, layout)| (*node_id, &mut layout.backend))
            .collect();
        BackendLayout::build_layouts(cx, content, scale, &mut backends);
    }
}

impl TextLayout {
    #[inline]
    pub fn scale(&self) -> f32 {
        self.backend.scale()
    }

    #[inline]
    pub fn text(&self) -> &str {
        self.backend.text()
    }

    #[inline]
    pub fn text_len(&self) -> usize {
        self.backend.text_len()
    }

    pub fn selected_text(&self, start: usize, end: usize) -> impl Iterator<Item = &str> {
        self.backend.selected_text(start, end)
    }

    pub fn logical_content(&self) -> impl Iterator<Item = InlineContent> {
        self.backend.logical_content()
    }

    #[inline]
    pub fn source_offset(&self, node_id: NodeId, offset: usize) -> Option<usize> {
        self.backend.source_offset(node_id, offset)
    }

    pub fn first_baseline(&self) -> Option<f32> {
        Some(self.backend.first_baseline()? + self.block_offset)
    }

    pub fn hit_test(&self, x: f32, y: f32, exact: bool) -> Option<InlineTextHit> {
        self.backend.hit_test(x, y - self.block_offset, exact)
    }

    pub fn for_each_selection_rect(&self, start: usize, end: usize, f: impl FnMut(Rect)) {
        self.backend.for_each_selection_rect(start, end, f);
    }

    pub fn fragment_rects(
        &self,
        origin: taffy::Point<f32>,
        in_target: impl Fn(NodeId) -> bool,
    ) -> impl Iterator<Item = taffy::Rect<f32>> {
        let origin = taffy::Point {
            x: origin.x,
            y: origin.y + self.block_offset,
        };
        self.backend.fragment_rects(origin, in_target)
    }

    pub fn debug_print(&self) {
        self.backend.debug_print();
    }
}
