//! Snap unrounded CSS-pixel layouts to device pixels.

use taffy::{Layout, Point, Size};
#[cfg(not(feature = "writing-mode"))]
use taffy::{NodeId, RoundTree as _, TraversePartialTree as _};

#[cfg(not(feature = "writing-mode"))]
use super::LayoutPassState;
use crate::node::Node;

pub(crate) struct RoundedNodeLayout {
    pub layout: Layout,
    pub pos: Point<f32>,
    pub rounded_device_pos: Point<f32>,
    pub content_box_subpixel_offset: Point<f32>,
}

/// Round a single node's physical `unrounded` CSS-pixel layout to whole device pixels at `scale`.
///
/// Outer box edges are snapped in cumulative device-pixel coordinates so adjacent boxes meet
/// cleanly without gaps or overlaps. Border widths are snapped independently (matching Stylo's
/// device-pixel border snapping) so a non-zero border never rounds to 0 on one side due to the
/// box's fractional position.
pub(crate) fn round_node_layout(
    unrounded: Layout,
    parent_pos: Point<f32>,
    rounded_parent_device_pos: Point<f32>,
    scale: f32,
) -> RoundedNodeLayout {
    let pos = Point {
        x: parent_pos.x + unrounded.location.x,
        y: parent_pos.y + unrounded.location.y,
    };
    let size = unrounded.size;

    let rounded_device_pos = Point {
        x: (pos.x * scale).round(),
        y: (pos.y * scale).round(),
    };
    let rounded_device_end = Point {
        x: ((pos.x + size.width) * scale).round(),
        y: ((pos.y + size.height) * scale).round(),
    };

    let from_left = |v: f32| (((pos.x + v) * scale).round() - rounded_device_pos.x) / scale;
    let from_top = |v: f32| (((pos.y + v) * scale).round() - rounded_device_pos.y) / scale;
    let from_right =
        |v: f32| (rounded_device_end.x - ((pos.x + size.width - v) * scale).round()) / scale;
    let from_bottom =
        |v: f32| (rounded_device_end.y - ((pos.y + size.height - v) * scale).round()) / scale;
    let round_border = |v: f32| {
        if v <= 0.0 {
            0.0
        } else {
            (v * scale).round().max(1.0) / scale
        }
    };
    let round_overflow_edge = |offset: f32, device_offset: f32, edge: f32| {
        let rounded = (((offset + edge) * scale).round() - device_offset) / scale;
        if rounded == 0.0 {
            // Keep left/top -0.0; ScrollableOverflow::new only re-packs right/bottom signs from reversed.
            rounded.copysign(edge)
        } else {
            rounded
        }
    };

    let mut layout = unrounded;
    layout.location = Point {
        x: (rounded_device_pos.x - rounded_parent_device_pos.x) / scale,
        y: (rounded_device_pos.y - rounded_parent_device_pos.y) / scale,
    };
    layout.size = Size {
        width: (rounded_device_end.x - rounded_device_pos.x) / scale,
        height: (rounded_device_end.y - rounded_device_pos.y) / scale,
    };
    layout.scrollbar_size = unrounded
        .scrollbar_size
        .map(|v| (v * scale).round() / scale);
    layout.border = taffy::Rect {
        left: round_border(unrounded.border.left),
        right: round_border(unrounded.border.right),
        top: round_border(unrounded.border.top),
        bottom: round_border(unrounded.border.bottom),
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
            left: round_overflow_edge(pos.x, rounded_device_pos.x, overflow.left),
            right: round_overflow_edge(pos.x, rounded_device_pos.x, overflow.right),
            top: round_overflow_edge(pos.y, rounded_device_pos.y, overflow.top),
            bottom: round_overflow_edge(pos.y, rounded_device_pos.y, overflow.bottom),
        },
        unrounded.scrollable_overflow_rect.is_reversed(),
    );

    let content_box_subpixel_offset = Point {
        x: (pos.x + unrounded.border.left + unrounded.padding.left)
            - (rounded_device_pos.x / scale + layout.border.left + layout.padding.left),
        y: (pos.y + unrounded.border.top + unrounded.padding.top)
            - (rounded_device_pos.y / scale + layout.border.top + layout.padding.top),
    };

    RoundedNodeLayout {
        layout,
        pos,
        rounded_device_pos,
        content_box_subpixel_offset,
    }
}

pub(crate) fn set_content_box_subpixel_offset(node: &mut Node, offset: Point<f32>) {
    if let Some(element) = node.element_data_mut() {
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
impl LayoutPassState<'_> {
    /// Round every node's `unrounded_layout` to whole device pixels into `final_layout`.
    pub(crate) fn round_layout(&mut self, root: NodeId) {
        let scale = self.viewport.scale();
        self.round_layout_inner(root, Point::ZERO, Point::ZERO, scale);
    }

    fn round_layout_inner(
        &mut self,
        node_id: NodeId,
        parent_pos: Point<f32>,
        rounded_parent_device_pos: Point<f32>,
        scale: f32,
    ) {
        let unrounded = self.get_unrounded_layout(node_id);
        let rounded = round_node_layout(unrounded, parent_pos, rounded_parent_device_pos, scale);
        self.set_final_layout(node_id, &rounded.layout);
        set_content_box_subpixel_offset(
            self.node_from_id_mut(node_id),
            rounded.content_box_subpixel_offset,
        );

        for index in 0..self.child_count(node_id) {
            let child = self.get_child_id(node_id, index);
            if !self.is_out_of_flow(child) {
                self.round_layout_inner(child, rounded.pos, rounded.rounded_device_pos, scale);
            }
        }
        for index in 0..self.hoisted_child_count(node_id) {
            let child = self.get_hoisted_child_id(node_id, index);
            self.round_layout_inner(child, rounded.pos, rounded.rounded_device_pos, scale);
        }
    }
}
