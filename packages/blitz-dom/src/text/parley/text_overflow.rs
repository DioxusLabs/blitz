//! `text-overflow`: which lines of an inline formatting context get a marker.

use blitz_traits::node_id::NodeId;
use parley_web::text_overflow::{TextOverflowLayout, overflowing_lines, shape_marker};
use style::values::computed::Overflow;
use style::values::specified::box_::DisplayInside;
use style::values::specified::text::TextOverflowSide;
use stylo_taffy::CopyStyleGetters as _;

use super::{TextBrush, stylo_to_parley};
use crate::BaseDocument;

impl BaseDocument {
    /// The `text-overflow` record of an inline root whose lines were broken at `width` (in
    /// layout units), or `None` if no line gets a marker.
    pub(crate) fn compute_text_overflow(
        &mut self,
        node_id: NodeId,
        layout: &parley::Layout<TextBrush>,
        width: f32,
        scale: f32,
    ) -> Option<Box<TextOverflowLayout<TextBrush>>> {
        // The property applies to the block container. For the anonymous block that wraps inline
        // content next to block siblings that is the parent. The anonymous wrappers around the
        // text of flex and grid containers do not qualify.
        let node = &self.nodes[node_id];
        let owner_id = if node.is_anonymous() {
            node.parent?
        } else {
            node_id
        };
        let styles = self.nodes[owner_id].primary_styles()?;
        if owner_id != node_id
            && !matches!(
                styles.clone_display().inside(),
                DisplayInside::Flow | DisplayInside::FlowRoot
            )
        {
            return None;
        }

        // Only boxes that clip their inline overflow get a marker.
        if styles.get_box().overflow_x == Overflow::Visible {
            return None;
        }

        // Only the inline-end marker is implemented. Stylo stores a single value as
        // `(clip, value)` with logical sides, and two values as physical `(left, right)`.
        let text_overflow = &styles.get_text().text_overflow;
        let end_side = if layout.is_rtl() && !text_overflow.sides_are_logical {
            &text_overflow.first
        } else {
            &text_overflow.second
        };
        let marker_text = match end_side {
            TextOverflowSide::Clip => return None,
            TextOverflowSide::Ellipsis => "\u{2026}",
            TextOverflowSide::String(string) => string.as_ref(),
        };

        let lines = overflowing_lines(layout, width);
        if lines.is_empty() {
            return None;
        }

        // The marker is styled by the block container, not by the text it replaces.
        let parley_style = stylo_to_parley::style(owner_id, &styles);
        let marker = {
            let mut font_ctx = self.font_ctx.lock().unwrap();
            shape_marker(
                &mut font_ctx,
                &mut self.layout_ctx,
                &parley_style,
                scale,
                true,
                marker_text,
            )
        };

        Some(Box::new(TextOverflowLayout {
            max_width: width,
            is_rtl: layout.is_rtl(),
            marker,
            lines,
        }))
    }
}
