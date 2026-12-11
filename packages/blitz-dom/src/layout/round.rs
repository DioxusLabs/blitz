//! Device-pixel layout rounding pass.

use crate::{dom_node_id, taffy_node_id};
#[cfg(not(feature = "writing-mode"))]
use taffy::TraversePartialTree;
use taffy::{Layout, NodeId, Point, RoundTree, Size};

use super::LayoutPassState;

impl RoundTree for LayoutPassState<'_> {
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.node_from_id(node_id).unrounded_layout()
    }

    fn set_final_layout(&mut self, node_id: NodeId, layout: &Layout) {
        *self.node_from_id_mut(node_id).final_layout_mut() = *layout;
        self.clamp_node_scroll_offset(dom_node_id(node_id));
    }

    fn is_out_of_flow(&self, node_id: NodeId) -> bool {
        self.node_from_id(node_id)
            .out_of_flow
            .load(core::sync::atomic::Ordering::Relaxed)
    }

    fn hoisted_child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id).hoisted_children.borrow().len()
    }

    fn get_hoisted_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(self.node_from_id(node_id).hoisted_children.borrow()[index])
    }
}

/// Round `unrounded` (in physical CSS pixels) to whole device pixels at `scale`,
/// returning `(final_layout, cumulative_pos, rounded_pos_px, content_box_subpixel_offset)`.
///
/// Outer box edges and padding are rounded in cumulative device-pixel coordinates so
/// adjacent boxes never gain gaps or overlaps. Border widths are rounded directly to
/// whole device pixels because Stylo already snaps them to device pixels (quantized to
/// 1/60 CSS px `Au`), so differencing outer/inner edges would otherwise make opposite
/// sides of the same border differ by a device pixel at fractional scales.
pub(crate) fn round_node_layout(
    unrounded: Layout,
    parent_pos: Point<f32>,
    rounded_parent_pos_px: Point<f32>,
    scale: f32,
) -> (Layout, Point<f32>, Point<f32>, Point<f32>) {
    let pos = Point {
        x: parent_pos.x + unrounded.location.x,
        y: parent_pos.y + unrounded.location.y,
    };
    let size = unrounded.size;
    let rounded_pos_px = Point {
        x: (pos.x * scale).round(),
        y: (pos.y * scale).round(),
    };
    let rounded_end_px = Point {
        x: ((pos.x + size.width) * scale).round(),
        y: ((pos.y + size.height) * scale).round(),
    };
    let from_left = |v: f32| (((pos.x + v) * scale).round() - rounded_pos_px.x) / scale;
    let from_top = |v: f32| (((pos.y + v) * scale).round() - rounded_pos_px.y) / scale;
    let from_right =
        |v: f32| (rounded_end_px.x - ((pos.x + size.width - v) * scale).round()) / scale;
    let from_bottom =
        |v: f32| (rounded_end_px.y - ((pos.y + size.height - v) * scale).round()) / scale;
    let round_size = |v: f32| (v * scale).round() / scale;

    let mut layout = unrounded;
    layout.location = Point {
        x: (rounded_pos_px.x - rounded_parent_pos_px.x) / scale,
        y: (rounded_pos_px.y - rounded_parent_pos_px.y) / scale,
    };
    layout.size = Size {
        width: (rounded_end_px.x - rounded_pos_px.x) / scale,
        height: (rounded_end_px.y - rounded_pos_px.y) / scale,
    };
    layout.scrollbar_size = unrounded.scrollbar_size.map(round_size);
    layout.border = taffy::Rect {
        left: round_size(unrounded.border.left),
        right: round_size(unrounded.border.right),
        top: round_size(unrounded.border.top),
        bottom: round_size(unrounded.border.bottom),
    };
    layout.padding = taffy::Rect {
        left: from_left(unrounded.padding.left),
        right: from_right(unrounded.padding.right),
        top: from_top(unrounded.padding.top),
        bottom: from_bottom(unrounded.padding.bottom),
    };
    let overflow = unrounded.scrollable_overflow_rect.rect();
    layout.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
        taffy::Rect {
            left: from_left(overflow.left),
            right: from_left(overflow.right),
            top: from_top(overflow.top),
            bottom: from_top(overflow.bottom),
        },
        unrounded.scrollable_overflow_rect.is_reversed(),
    );

    let rounded_pos = Point {
        x: rounded_pos_px.x / scale,
        y: rounded_pos_px.y / scale,
    };
    let content_box_subpixel_offset = Point {
        x: (pos.x + unrounded.border.left + unrounded.padding.left)
            - (rounded_pos.x + layout.border.left + layout.padding.left),
        y: (pos.y + unrounded.border.top + unrounded.padding.top)
            - (rounded_pos.y + layout.border.top + layout.padding.top),
    };

    (layout, pos, rounded_pos_px, content_box_subpixel_offset)
}

impl LayoutPassState<'_> {
    pub(crate) fn store_content_box_subpixel_offset(
        &mut self,
        node_id: NodeId,
        offset: Point<f32>,
    ) {
        if let Some(element) = self.node_from_id_mut(node_id).element_data_mut() {
            if let Some(inline_layout) = element.inline_layout_data.as_mut() {
                inline_layout.content_box_subpixel_offset = offset;
            }
            if let Some(list_item) = element.list_item_data.as_mut() {
                list_item.content_box_subpixel_offset = offset;
            }
            if let Some(text_input) = element.text_input_data_mut() {
                text_input.content_box_subpixel_offset = offset;
            }
        }
    }

    #[cfg(not(feature = "writing-mode"))]
    pub(crate) fn round_layout(&mut self, root: NodeId) {
        let scale = self.doc.viewport.scale();
        self.round_layout_inner(root, Point::ZERO, Point::ZERO, scale);
    }

    #[cfg(not(feature = "writing-mode"))]
    fn round_layout_inner(
        &mut self,
        node_id: NodeId,
        parent_pos: Point<f32>,
        rounded_parent_pos_px: Point<f32>,
        scale: f32,
    ) {
        let unrounded = self.get_unrounded_layout(node_id);
        let (layout, pos, rounded_pos_px, subpixel_offset) =
            round_node_layout(unrounded, parent_pos, rounded_parent_pos_px, scale);
        self.set_final_layout(node_id, &layout);
        self.store_content_box_subpixel_offset(node_id, subpixel_offset);

        for index in 0..self.child_count(node_id) {
            let child = self.get_child_id(node_id, index);
            if !self.is_out_of_flow(child) {
                self.round_layout_inner(child, pos, rounded_pos_px, scale);
            }
        }
        for index in 0..self.hoisted_child_count(node_id) {
            let child = self.get_hoisted_child_id(node_id, index);
            self.round_layout_inner(child, pos, rounded_pos_px, scale);
        }
    }
}
