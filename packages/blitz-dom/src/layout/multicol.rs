//! A stop-gap implementation of CSS multi-column layout.
//!
//! The container's children are laid out by Taffy's block algorithm as a single strip one column
//! wide, and the strip is then cut into columns between children. Children are never fragmented,
//! so every child behaves as if it had `break-inside: avoid`, and `column-span`, `column-fill`
//! and `column-rule` are not supported. Containers whose content is purely inline are not handled
//! here at all (they remain single-column inline roots).

use super::{LayoutPassState, resolve_calc_value};
use crate::dom_node_id;
use style::values::computed::ColumnSpan;
use style::values::generics::column::ColumnCount;
use style::values::generics::length::{LengthPercentageOrAuto, LengthPercentageOrNormal};
#[cfg(feature = "floats")]
use taffy::BlockItemStyle as _;
use taffy::{
    BoxGenerationMode, BoxSizing, CoreStyle as _, Direction, LayoutBlockContainer as _,
    LayoutInput, LayoutOutput, MaybeMath as _, MaybeResolve as _, Overflow, Point, RequestedAxis,
    ResolveOrZero as _, RunMode, ScrollableOverflow, SizingMode, TraversePartialTree as _,
    compute_block_layout, prelude::*,
};

/// The strip position at which each column starts, given the block-axis extent of each in-flow
/// child within the strip. A column always takes at least one child.
fn column_starts(items: &[Line<f32>], first_start: f32, column_height: f32) -> Vec<f32> {
    let mut starts = vec![first_start];
    let mut column_start = first_start;
    let mut column_is_empty = true;
    for item in items {
        if !column_is_empty && item.end - column_start > column_height + 0.01 {
            column_start = item.start;
            starts.push(column_start);
        }
        column_is_empty = false;
    }
    starts
}

/// The index of the column containing the strip position `y`
fn column_at(starts: &[f32], y: f32) -> usize {
    starts
        .partition_point(|start| *start <= y)
        .saturating_sub(1)
}

impl LayoutPassState<'_> {
    /// Whether a block container is laid out as a multi-column container. Containers with a
    /// `column-span: all` child are not, as spanners are not supported: laying them out as a
    /// single column keeps the spanner at its full width.
    pub(crate) fn is_multicol_container(&self, node_id: NodeId) -> bool {
        let node = self.node_from_id(node_id);
        let is_multicol = node
            .primary_styles()
            .is_some_and(|styles| styles.get_column().is_multicol());
        is_multicol
            && !node.layout_children.borrow().iter().flatten().any(|id| {
                self.nodes[*id]
                    .primary_styles()
                    .is_some_and(|styles| styles.get_column().column_span == ColumnSpan::All)
            })
    }

    pub(crate) fn compute_multicol_layout(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let LayoutInput {
            known_dimensions,
            parent_size,
            available_space,
            run_mode,
            ..
        } = inputs;

        // Column styles
        let (column_count, column_width, column_gap, font_size) = {
            let styles = self.nodes[dom_node_id(node_id)].primary_styles().unwrap();
            let column = styles.get_column();
            let count = match column.column_count {
                ColumnCount::Integer(count) => Some(count.0.max(1) as usize),
                ColumnCount::Auto => None,
            };
            let width = match column.column_width {
                LengthPercentageOrAuto::LengthPercentage(width) => Some(width.0.px()),
                LengthPercentageOrAuto::Auto => None,
            };
            let gap = match &styles.get_position().column_gap {
                LengthPercentageOrNormal::LengthPercentage(gap) => {
                    Some(stylo_taffy::convert::length_percentage(&gap.0))
                }
                LengthPercentageOrNormal::Normal => None,
            };
            let font_size = styles.get_font().font_size.computed_size().px();
            (count, width, gap, font_size)
        };
        // The used value of `column-gap: normal` is `1em` in multi-column layout
        let resolve_gap = |content_width: Option<f32>| match column_gap {
            Some(gap) => gap.resolve_or_zero(content_width, resolve_calc_value),
            None => font_size,
        };

        // The container's own box styles. This mirrors the sizing that block layout does.
        let style = self.get_block_container_style(node_id);
        let direction = style.direction();
        let aspect_ratio = style.aspect_ratio();
        let padding = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let scrollbar_gutter = style.overflow().transpose().map(|overflow| match overflow {
            Overflow::Scroll => style.scrollbar_width(),
            _ => 0.0,
        });
        let padding_border_size = (padding + border).sum_axes();
        let content_box_inset = Size {
            width: padding_border_size.width + scrollbar_gutter.x,
            height: padding_border_size.height + scrollbar_gutter.y,
        };
        let box_sizing_adjustment = if style.box_sizing() == BoxSizing::ContentBox {
            padding_border_size
        } else {
            Size::ZERO
        };
        let min_size = style
            .min_size()
            .maybe_resolve(parent_size, resolve_calc_value)
            .maybe_apply_aspect_ratio(aspect_ratio)
            .maybe_add(box_sizing_adjustment);
        let max_size = style
            .max_size()
            .maybe_resolve(parent_size, resolve_calc_value)
            .maybe_apply_aspect_ratio(aspect_ratio)
            .maybe_add(box_sizing_adjustment);
        let style_size = if inputs.sizing_mode == SizingMode::InherentSize {
            style
                .size()
                .maybe_resolve(parent_size, resolve_calc_value)
                .maybe_apply_aspect_ratio(aspect_ratio)
                .maybe_add(box_sizing_adjustment)
                .maybe_clamp(min_size, max_size)
        } else {
            Size::NONE
        };
        drop(style);
        let min_max_definite_size = min_size.zip_map(max_size, |min, max| match (min, max) {
            (Some(min), Some(max)) if max <= min => Some(min),
            _ => None,
        });
        let definite_size = known_dimensions
            .or(min_max_definite_size)
            .or(style_size)
            .maybe_max(padding_border_size);

        // The container's width. If it is not definite then it is computed from the intrinsic
        // widths of a multi-column container: those of a single column if only `column-width` is
        // set, and otherwise those of `column-count` columns and the gaps between them.
        let outer_width = definite_size.width.unwrap_or_else(|| {
            let gap = resolve_gap(None);
            let mut intrinsic_width = |available_width: AvailableSpace| {
                let count = column_count.unwrap_or(1);
                let column_width = match column_width {
                    Some(width) if available_width != AvailableSpace::MaxContent => return width,
                    Some(width) => width,
                    None => {
                        let strip_inputs = LayoutInput {
                            run_mode: RunMode::ComputeSize,
                            axis: RequestedAxis::Horizontal,
                            known_dimensions: Size::NONE,
                            available_space: Size {
                                width: available_width,
                                height: available_space.height,
                            },
                            ..inputs
                        };
                        let strip = compute_block_layout(self, node_id, strip_inputs, None);
                        (strip.size.width - content_box_inset.width).max(0.0)
                    }
                };
                column_width * count as f32 + gap * (count - 1) as f32
            };
            let content_width = match available_space.width {
                AvailableSpace::Definite(available_width) => {
                    let available_width = available_width - content_box_inset.width;
                    let max_content = intrinsic_width(AvailableSpace::MaxContent);
                    if max_content <= available_width {
                        max_content
                    } else {
                        intrinsic_width(AvailableSpace::MinContent).max(available_width)
                    }
                }
                available_width => intrinsic_width(available_width),
            };
            (content_width + content_box_inset.width)
                .maybe_clamp(min_size.width, max_size.width)
                .max(padding_border_size.width)
        });

        if run_mode == RunMode::ComputeSize
            && (inputs.axis == RequestedAxis::Horizontal || definite_size.height.is_some())
        {
            return LayoutOutput::from_outer_size(Size {
                width: outer_width,
                height: definite_size.height.unwrap_or(0.0),
            });
        }

        // The used column count and width
        // <https://drafts.csswg.org/css-multicol/#pseudo-algorithm>
        let content_width = (outer_width - content_box_inset.width).max(0.0);
        let gap = resolve_gap(Some(content_width));
        let column_count = match column_width {
            Some(width) => {
                let fitting = ((content_width + gap) / (width + gap).max(f32::EPSILON)).floor();
                (fitting.max(1.0) as usize).min(column_count.unwrap_or(usize::MAX))
            }
            None => column_count.unwrap_or(1),
        };
        let column_width = ((content_width + gap) / column_count as f32 - gap).max(0.0);

        // Lay out the children as a single strip. This is always a full layout (even when only
        // the container's size has been requested) because the positions of the children are
        // needed to cut the strip into columns.
        let strip_width = column_width + content_box_inset.width;
        let strip_inputs = LayoutInput {
            run_mode: RunMode::PerformLayout,
            axis: RequestedAxis::Both,
            known_dimensions: Size {
                width: Some(strip_width),
                height: definite_size.height,
            },
            // A multi-column container establishes a block formatting context
            vertical_margins_are_collapsible: Line::FALSE,
            ..inputs
        };
        let mut output = compute_block_layout(self, node_id, strip_inputs, None);
        let strip_height = output.size.height;

        // The block-axis extent of each in-flow child within the strip
        let child_count = self.child_count(node_id);
        let mut items: Vec<Line<f32>> = Vec::with_capacity(child_count);
        for index in 0..child_count {
            let child_id = self.get_child_id(node_id, index);
            if self.is_in_flow_block_child(child_id) {
                let layout = self.node_from_id(child_id).unrounded_layout();
                let start = layout.location.y;
                items.push(Line {
                    start,
                    end: start + layout.size.height,
                });
            }
        }
        // The last child's margin is not adjacent to a column break, so it is not truncated
        if let Some(last_id) = (0..child_count)
            .rev()
            .map(|index| self.get_child_id(node_id, index))
            .find(|child_id| self.is_in_flow_block_child(*child_id))
        {
            let margin_bottom = self.node_from_id(last_id).unrounded_layout().margin.bottom;
            items.last_mut().unwrap().end += margin_bottom.max(0.0);
        }

        // Cut the strip into columns. Columns are balanced: their height is the smallest which
        // fits the content into `column_count` columns, unless the container's height limits it
        // to less than that (in which case there may be additional overflow columns).
        let content_top = padding.top + border.top;
        let strip_end = items.last().map(|item| item.end).unwrap_or(content_top);
        let mut column_height = strip_end - content_top;
        if column_count > 1 {
            let mut too_small = 0.0;
            for _ in 0..24 {
                let height = (too_small + column_height) / 2.0;
                if column_starts(&items, content_top, height).len() <= column_count {
                    column_height = height;
                } else {
                    too_small = height;
                }
            }
        }
        let max_column_height = definite_size
            .height
            .or(max_size.height)
            .map(|height| (height - content_box_inset.height).max(0.0));
        let column_height = column_height.maybe_min(max_column_height);
        let starts = column_starts(&items, content_top, column_height);

        let content_height = items
            .iter()
            .map(|item| item.end - starts[column_at(&starts, item.start)])
            .fold(0.0, f32::max);
        let outer_height = definite_size.height.unwrap_or_else(|| {
            (content_height + content_box_inset.height)
                .maybe_clamp(min_size.height, max_size.height)
                .max(padding_border_size.height)
        });
        let outer_size = Size {
            width: outer_width,
            height: outer_height,
        };
        let size_delta = Size {
            width: outer_width - strip_width,
            height: outer_height - strip_height,
        };

        output.size = outer_size;
        if let Some(area) = output.oof_positioning_area.as_mut() {
            area.size = area.size + size_delta;
        }

        if run_mode == RunMode::ComputeSize {
            output.oof_candidates.clear();
            return output;
        }

        // Move each column from its position in the strip to its position in the container
        let column_stride = column_width + gap;
        let column_offset = |strip_y: f32| {
            let index = column_at(&starts, strip_y);
            Point {
                x: match direction {
                    Direction::Ltr => index as f32 * column_stride,
                    Direction::Rtl => size_delta.width - index as f32 * column_stride,
                },
                y: content_top - starts[index],
            }
        };
        for index in 0..child_count {
            let child_id = self.get_child_id(node_id, index);
            let child_style = self.get_block_child_style(child_id);
            // Out-of-flow children are positioned later from `oof_candidates`
            let is_positioned_here = child_style.box_generation_mode() != BoxGenerationMode::None
                && !child_style.position().is_out_of_flow();
            drop(child_style);
            if is_positioned_here {
                let layout = self.node_from_id_mut(child_id).unrounded_layout_mut();
                let offset = column_offset(layout.location.y);
                layout.location.x += offset.x;
                layout.location.y += offset.y;
            }
        }
        for candidate in output.oof_candidates.as_mut_slice() {
            let offset = column_offset(candidate.static_position.y.area.start);
            candidate.static_position.x.area.start += offset.x;
            candidate.static_position.x.area.end += offset.x;
            candidate.static_position.y.area.start += offset.y;
            candidate.static_position.y.area.end += offset.y;
        }

        // Approximate the scrollable overflow by growing the strip's inline extent to cover all
        // of the columns and shrinking its block extent by the amount that the content got shorter.
        let overflow = output.scrollable_overflow_rect;
        let mut rect = overflow.rect();
        let inline_growth = (starts.len() - 1) as f32 * column_stride;
        match direction {
            Direction::Ltr => rect.right += inline_growth,
            Direction::Rtl => {
                rect.right += size_delta.width;
                rect.left = (rect.left - (inline_growth - size_delta.width)).min(0.0);
            }
        }
        rect.bottom = (rect.bottom - (strip_end - content_top - content_height)).max(0.0);
        output.scrollable_overflow_rect = ScrollableOverflow::new(rect, overflow.is_reversed());

        output
    }

    /// Whether a child of a block container is an in-flow, non-floated box
    fn is_in_flow_block_child(&self, child_id: NodeId) -> bool {
        let style = self.get_block_child_style(child_id);
        #[cfg(feature = "floats")]
        let is_floated = style.float() != taffy::Float::None;
        #[cfg(not(feature = "floats"))]
        let is_floated = false;
        style.box_generation_mode() != BoxGenerationMode::None
            && !style.position().is_out_of_flow()
            && !is_floated
    }
}
