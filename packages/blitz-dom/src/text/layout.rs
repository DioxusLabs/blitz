//! Inline formatting contexts as they are read back.

use blitz_traits::node_id::NodeId;
use kurbo::Rect;

use super::{Backend, TextBackend};
use crate::node::{InlineContent, InlineTextHit, Node};

/// An inline formatting context, as the text backend lays it out.
pub type TextLayout = <Backend as TextBackend>::TextLayout;

/// An inline formatting context's lines, as a text backend lays them out and reads them back.
///
/// Positions in the layout's text are byte offsets into the backend's laid-out text, which
/// [`text_len`](Self::text_len) bounds; [`source_offset`](Self::source_offset) maps a node's own
/// offsets into it where the backend can.
pub trait InlineLayout: Default + Clone + std::fmt::Debug {
    /// Device pixels per CSS pixel that the layout was built at.
    fn scale(&self) -> f32;

    /// The laid-out text, which the layout's byte offsets index.
    fn text(&self) -> &str;

    /// The byte length of the laid-out text.
    fn text_len(&self) -> usize;

    /// The text between byte offsets `start` and `end`, as it is copied, in the pieces of the
    /// laid-out text it is made of. Nothing where the range is not within the text.
    fn selected_text(&self, start: usize, end: usize) -> impl Iterator<Item = &str>;

    /// The laid-out text and inline boxes in logical order, as the lines place them, read as it
    /// is walked. Each stretch of text one node holds comes as one item, whose range indexes
    /// [`text`](Self::text), and each inline box comes once.
    fn logical_content(&self) -> impl Iterator<Item = InlineContent>;

    /// Where byte `offset` of node `node_id`'s source falls in the laid-out text: of a text node's
    /// content, or 0 and 1 for before and after an inline box or `<br>`. `None` where the layout
    /// holds none of that node.
    fn source_offset(&self, node_id: NodeId, offset: usize) -> Option<usize>;

    /// The baseline of the first line, in CSS pixels below the top of the inline root's content
    /// box, or `None` where the layout has no lines.
    fn first_baseline(&self) -> Option<f32>;

    /// The text position at physical CSS-pixel coordinates relative to the inline root's content
    /// box. `exact` requires the point to be
    /// within a line and its text.
    fn hit_test(&self, x: f32, y: f32, exact: bool) -> Option<InlineTextHit>;

    /// Calls `f` with each rectangle that highlights the text between `start` and `end`, in
    /// device pixels relative to the top of the lines: the inline root's content box moved down
    /// by the layout's block offset (`align-content`).
    fn for_each_selection_rect(&self, start: usize, end: usize, f: impl FnMut(Rect));

    /// The boxes `node`, a non-atomic inline element inside the inline root `root`, has on each
    /// line, first line first, in CSS pixels relative to `root`'s border box, computed as they are walked.
    fn fragment_rects(&self, root: &Node, node: &Node) -> impl Iterator<Item = taffy::Rect<f32>>;

    /// Prints the layout's lines and what they hold, for debugging.
    fn debug_print(&self);
}
