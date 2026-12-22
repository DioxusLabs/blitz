//! A stop-gap implementation of CSS multi-column layout.
//!
//! The container's children are laid out by Taffy's block algorithm as a single strip one column
//! wide, and the strip is then cut into columns between children. Children are never fragmented,
//! so every child behaves as if it had `break-inside: avoid`, and `column-span`, `column-fill`
//! and `column-rule` are not supported. Containers whose content is purely inline are not handled
//! here at all (they remain single-column inline roots).
//!
//! The algorithm is written against Taffy's tree traits (plus [`LayoutMulticolContainer`]) rather
//! than against Blitz's types, in the same way as the layout algorithms in Taffy.

#[cfg(feature = "floats")]
use taffy::BlockItemStyle as _;
use taffy::{
    BlockContainerStyle, BoxGenerationMode, BoxSizing, CoreStyle as _, Direction,
    LayoutBlockContainer, LayoutInput, LayoutOutput, MaybeMath as _, MaybeResolve as _, Overflow,
    Point, RequestedAxis, ResolveOrZero as _, RunMode, ScrollableOverflow, compute_block_layout,
    prelude::*,
};

/// The style properties of a multi-column container
pub(crate) trait MulticolContainerStyle: BlockContainerStyle {
    /// The `column-count` property (`None` for `auto`)
    fn column_count(&self) -> Option<u16>;
    /// The `column-width` property (`None` for `auto`)
    fn column_width(&self) -> Option<f32>;
    /// The `column-gap` property. `normal` should be returned as a length of `1em`.
    fn column_gap(&self) -> LengthPercentage;
}

/// The tree functionality required to lay out a multi-column container
pub(crate) trait LayoutMulticolContainer: LayoutBlockContainer {
    /// The style type representing the multi-column container's styles
    type MulticolContainerStyle<'a>: MulticolContainerStyle
    where
        Self: 'a;

    /// Get the multi-column container's styles
    fn get_multicol_container_style(&self, node_id: NodeId) -> Self::MulticolContainerStyle<'_>;

    /// Get a node's unrounded layout (as last set by `set_unrounded_layout`)
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout;
}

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

/// Compute the layout of a multi-column container
pub(crate) fn compute_multicol_layout(
    tree: &mut impl LayoutMulticolContainer,
    node_id: NodeId,
    inputs: LayoutInput,
) -> LayoutOutput {
    let LayoutInput {
        known_dimensions,
        parent_size,
        run_mode,
        ..
    } = inputs;

    // The container's styles. The sizing of its own box mirrors that done by block layout.
    let style = tree.get_multicol_container_style(node_id);
    let column_count = style.column_count().map(|count| count.max(1) as usize);
    let column_width = style.column_width();
    let column_gap = style.column_gap();
    let direction = style.direction();
    let aspect_ratio = style.aspect_ratio();
    let padding = style
        .padding()
        .resolve_or_zero(parent_size.width, |val, basis| {
            tree.resolve_calc_value(val, basis)
        });
    let border = style
        .border()
        .resolve_or_zero(parent_size.width, |val, basis| {
            tree.resolve_calc_value(val, basis)
        });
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
        .maybe_resolve(parent_size, |val, basis| {
            tree.resolve_calc_value(val, basis)
        })
        .maybe_apply_aspect_ratio(aspect_ratio)
        .maybe_add(box_sizing_adjustment);
    let max_size = style
        .max_size()
        .maybe_resolve(parent_size, |val, basis| {
            tree.resolve_calc_value(val, basis)
        })
        .maybe_apply_aspect_ratio(aspect_ratio)
        .maybe_add(box_sizing_adjustment);
    let style_size = style
        .size()
        .maybe_resolve(parent_size, |val, basis| {
            tree.resolve_calc_value(val, basis)
        })
        .maybe_apply_aspect_ratio(aspect_ratio)
        .maybe_add(box_sizing_adjustment)
        .maybe_clamp(min_size, max_size);
    drop(style);
    let min_max_definite_size = min_size.zip_map(max_size, |min, max| match (min, max) {
        (Some(min), Some(max)) if max <= min => Some(min),
        _ => None,
    });
    let definite_size = known_dimensions
        .or(min_max_definite_size)
        .or(style_size)
        .maybe_max(padding_border_size);

    // The container's width. If it is not definite then it is computed from its intrinsic widths.
    let outer_width = definite_size.width.unwrap_or_else(|| {
        let gap =
            column_gap.resolve_or_zero(None, |val, basis| tree.resolve_calc_value(val, basis));
        let content_width = intrinsic_content_width(
            tree,
            node_id,
            inputs,
            (column_count, column_width, gap),
            content_box_inset.width,
        );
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

    let content_width = (outer_width - content_box_inset.width).max(0.0);
    let gap = column_gap.resolve_or_zero(Some(content_width), |val, basis| {
        tree.resolve_calc_value(val, basis)
    });
    let (column_count, column_width) = used_columns(content_width, gap, column_count, column_width);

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
    let mut output = compute_block_layout(tree, node_id, strip_inputs, None);
    let strip_height = output.size.height;

    // Cut the strip into columns. Columns are balanced unless the container's height limits
    // them to less than the balanced height (in which case there may be overflow columns).
    let items = child_extents(tree, node_id);
    let content_top = padding.top + border.top;
    let strip_end = items.last().map(|item| item.end).unwrap_or(content_top);
    let max_column_height = definite_size
        .height
        .or(max_size.height)
        .map(|height| (height - content_box_inset.height).max(0.0));
    let column_height =
        balanced_column_height(&items, content_top, column_count).maybe_min(max_column_height);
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
    shift_into_columns(tree, node_id, &mut output, column_offset);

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

/// The intrinsic width of a multi-column container's content box: that of a single column if
/// only `column-width` is set, and otherwise that of `column-count` columns and the gaps between
/// them. A definite available width gives the fit-content width.
pub(super) fn compute_multicol_intrinsic_widths(
    tree: &mut impl LayoutMulticolContainer,
    node_id: NodeId,
    inputs: taffy::IntrinsicWidthsInput,
) -> taffy::IntrinsicWidthsOutput {
    let style = tree.get_multicol_container_style(node_id);
    let count = style.column_count().unwrap_or(1).max(1) as f32;
    let gap = style
        .column_gap()
        .resolve_or_zero(None, |val, basis| tree.resolve_calc_value(val, basis));
    let width = style.column_width();
    drop(style);
    let expand = |width| width * count + gap * (count - 1.0);
    if let Some(width) = width {
        taffy::IntrinsicWidthsOutput {
            sizes: taffy::IntrinsicSizes {
                min_content: width,
                max_content: expand(width),
            },
            depends_on_block_constraints: false,
        }
    } else {
        let mut output = taffy::compute_block_intrinsic_widths(tree, node_id, inputs);
        output.sizes.min_content = expand(output.sizes.min_content);
        output.sizes.max_content = expand(output.sizes.max_content);
        output
    }
}

fn intrinsic_content_width(
    tree: &mut impl LayoutMulticolContainer,
    node_id: NodeId,
    inputs: LayoutInput,
    (column_count, column_width, gap): (Option<usize>, Option<f32>, f32),
    content_box_inset_width: f32,
) -> f32 {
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
                        height: inputs.available_space.height,
                    },
                    ..inputs
                };
                let strip = compute_block_layout(tree, node_id, strip_inputs, None);
                (strip.size.width - content_box_inset_width).max(0.0)
            }
        };
        column_width * count as f32 + gap * (count - 1) as f32
    };
    match inputs.available_space.width {
        AvailableSpace::Definite(available_width) => {
            let available_width = available_width - content_box_inset_width;
            let max_content = intrinsic_width(AvailableSpace::MaxContent);
            if max_content <= available_width {
                max_content
            } else {
                intrinsic_width(AvailableSpace::MinContent).max(available_width)
            }
        }
        available_width => intrinsic_width(available_width),
    }
}

/// The used column count and column width of a multi-column container
/// <https://drafts.csswg.org/css-multicol/#pseudo-algorithm>
fn used_columns(
    content_width: f32,
    gap: f32,
    column_count: Option<usize>,
    column_width: Option<f32>,
) -> (usize, f32) {
    let column_count = match column_width {
        Some(width) => {
            let fitting = ((content_width + gap) / (width + gap).max(f32::EPSILON)).floor();
            (fitting.max(1.0) as usize).min(column_count.unwrap_or(usize::MAX))
        }
        None => column_count.unwrap_or(1),
    };
    let column_width = ((content_width + gap) / column_count as f32 - gap).max(0.0);
    (column_count, column_width)
}

/// The block-axis extent of each in-flow child within the strip
fn child_extents(tree: &impl LayoutMulticolContainer, node_id: NodeId) -> Vec<Line<f32>> {
    let child_count = tree.child_count(node_id);
    let mut items: Vec<Line<f32>> = Vec::with_capacity(child_count);
    let mut last_margin_bottom = 0.0;
    for index in 0..child_count {
        let child_id = tree.get_child_id(node_id, index);
        if is_in_flow_block_child(tree, child_id) {
            let layout = tree.get_unrounded_layout(child_id);
            let start = layout.location.y;
            items.push(Line {
                start,
                end: start + layout.size.height,
            });
            last_margin_bottom = layout.margin.bottom;
        }
    }
    // The last child's margin is not adjacent to a column break, so it is not truncated
    if let Some(last) = items.last_mut() {
        last.end += last_margin_bottom.max(0.0);
    }
    items
}

/// The smallest column height which fits the children into `column_count` columns
fn balanced_column_height(items: &[Line<f32>], content_top: f32, column_count: usize) -> f32 {
    let strip_end = items.last().map(|item| item.end).unwrap_or(content_top);
    let mut column_height = strip_end - content_top;
    if column_count > 1 {
        let mut too_small = 0.0;
        for _ in 0..24 {
            let height = (too_small + column_height) / 2.0;
            if column_starts(items, content_top, height).len() <= column_count {
                column_height = height;
            } else {
                too_small = height;
            }
        }
    }
    column_height
}

/// Move the children and the static positions of the out-of-flow descendants of a container
/// from their position in the strip to their position in the container. `column_offset` gives
/// the offset to apply to content at a given block-axis position in the strip.
fn shift_into_columns(
    tree: &mut impl LayoutMulticolContainer,
    node_id: NodeId,
    output: &mut LayoutOutput,
    column_offset: impl Fn(f32) -> Point<f32>,
) {
    for index in 0..tree.child_count(node_id) {
        let child_id = tree.get_child_id(node_id, index);
        let child_style = tree.get_block_child_style(child_id);
        // Out-of-flow children are positioned later from `oof_candidates`
        let is_positioned_here = child_style.box_generation_mode() != BoxGenerationMode::None
            && !child_style.position().is_out_of_flow();
        drop(child_style);
        if is_positioned_here {
            let mut layout = tree.get_unrounded_layout(child_id);
            let offset = column_offset(layout.location.y);
            layout.location.x += offset.x;
            layout.location.y += offset.y;
            tree.set_unrounded_layout(child_id, &layout);
        }
    }
    for candidate in output.oof_candidates.as_mut_slice() {
        let offset = column_offset(candidate.static_position.y.area.start);
        candidate.static_position.x.area.start += offset.x;
        candidate.static_position.x.area.end += offset.x;
        candidate.static_position.y.area.start += offset.y;
        candidate.static_position.y.area.end += offset.y;
    }
}

/// Whether a child of a block container is an in-flow, non-floated box
fn is_in_flow_block_child(tree: &impl LayoutBlockContainer, child_id: NodeId) -> bool {
    let style = tree.get_block_child_style(child_id);
    #[cfg(feature = "floats")]
    let is_floated = style.float() != taffy::Float::None;
    #[cfg(not(feature = "floats"))]
    let is_floated = false;
    style.box_generation_mode() != BoxGenerationMode::None
        && !style.position().is_out_of_flow()
        && !is_floated
}
