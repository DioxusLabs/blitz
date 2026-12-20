/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
// Column allocation extracted from Servo eeea6a92549526fd70a8550caf68e0695ec1256f.
// https://github.com/servo/servo/blob/eeea6a92549526fd70a8550caf68e0695ec1256f/components/layout/table/layout.rs
// The adapter passes spacing and prepared column measures in app units.
// ContentSizes and Percentage stand in for Servo and Stylo's corresponding data.
use app_units::{AU_PER_PX, Au};
use std::{cmp::Ordering, ops::Range};

#[derive(Default, Clone, Copy, Debug)]
struct ContentSizes {
    min_content: Au,
    max_content: Au,
}
#[derive(Default, Clone, Copy, Debug)]
struct Percentage(f32);
struct TableLayout {
    columns: Vec<ColumnLayout>,
    spacing: Au,
}
/// Information stored during the layout of columns.
#[derive(Clone, Debug, Default)]
struct ColumnLayout {
    constrained: bool,
    has_originating_cells: bool,
    content_sizes: ContentSizes,
    percentage: Option<Percentage>,
}
/// The inline size constraints provided by a cell that span multiple columns (`colspan` > 1).
/// These constraints are distributed to the individual columns that make up this cell's span.
#[derive(Debug)]
struct ColspanToDistribute {
    starting_column: usize,
    span: usize,
    content_sizes: ContentSizes,
    percentage: Option<Percentage>,
}

impl ColspanToDistribute {
    /// A comparison function to sort the colspan cell constraints primarily by their span
    /// width and secondarily by their starting column. This is not an implementation of
    /// `PartialOrd` because we want to return [`Ordering::Equal`] even if `self != other`.
    fn comparison_for_sort(a: &Self, b: &Self) -> Ordering {
        a.span
            .cmp(&b.span)
            .then_with(|| a.starting_column.cmp(&b.starting_column))
    }

    fn range(&self) -> Range<usize> {
        self.starting_column..self.starting_column + self.span
    }
}
impl TableLayout {
    fn distribute_colspanned_cells_to_columns(
        &mut self,
        colspan_cell_constraints: Vec<ColspanToDistribute>,
    ) {
        for colspan_cell_constraints in colspan_cell_constraints {
            self.distribute_colspanned_cell_to_columns(colspan_cell_constraints);
        }
    }

    /// Distribute the inline size from a cell with colspan != 1 to the columns that it spans.
    /// This is heavily inspired by the approach that Chromium takes in redistributing colspan
    /// cells' inline size to columns (`DistributeColspanCellToColumnsAuto` in
    /// `blink/renderer/core/layout/table/table_layout_utils.cc`).
    fn distribute_colspanned_cell_to_columns(
        &mut self,
        colspan_cell_constraints: ColspanToDistribute,
    ) {
        let border_spacing = self.spacing;
        let column_range = colspan_cell_constraints.range();
        let column_count = column_range.len();
        let total_border_spacing =
            border_spacing.scale_by((colspan_cell_constraints.span - 1) as f32);

        let mut percent_columns_count = 0;
        let mut columns_percent_sum = 0.;
        let mut columns_non_percent_max_inline_size_sum = Au(0);
        for column in self.columns[column_range.clone()].iter() {
            if let Some(percentage) = column.percentage {
                percent_columns_count += 1;
                columns_percent_sum += percentage.0;
            } else {
                columns_non_percent_max_inline_size_sum += column.content_sizes.max_content;
            }
        }

        let colspan_percentage = colspan_cell_constraints.percentage.unwrap_or_default();
        let surplus_percent = colspan_percentage.0 - columns_percent_sum;
        if surplus_percent > 0. && column_count > percent_columns_count {
            for column in self.columns[column_range.clone()].iter_mut() {
                if column.percentage.is_some() {
                    continue;
                }

                let ratio = if columns_non_percent_max_inline_size_sum == Au(0) {
                    1. / ((column_count - percent_columns_count) as f32)
                } else {
                    column.content_sizes.max_content.to_f32_px()
                        / columns_non_percent_max_inline_size_sum.to_f32_px()
                };
                column.percentage = Some(Percentage(surplus_percent * ratio));
            }
        }

        let colspan_cell_min_size =
            (colspan_cell_constraints.content_sizes.min_content - total_border_spacing).max(Au(0));
        let distributed_minimum =
            Self::distribute_width_to_columns(colspan_cell_min_size, &self.columns[column_range]);
        {
            let column_span = &mut self.columns[colspan_cell_constraints.range()];
            for (column, minimum_size) in column_span.iter_mut().zip(distributed_minimum) {
                column.content_sizes.min_content.max_assign(minimum_size);
            }
        }

        let colspan_cell_max_size =
            (colspan_cell_constraints.content_sizes.max_content - total_border_spacing).max(Au(0));
        let distributed_maximum = Self::distribute_width_to_columns(
            colspan_cell_max_size,
            &self.columns[colspan_cell_constraints.range()],
        );
        {
            let column_span = &mut self.columns[colspan_cell_constraints.range()];
            for (column, maximum_size) in column_span.iter_mut().zip(distributed_maximum) {
                column
                    .content_sizes
                    .max_content
                    .max_assign(maximum_size.max(column.content_sizes.min_content));
            }
        }
    }

    /// Distribute width to columns, performing step 2.4 of table layout from
    /// <https://drafts.csswg.org/css-tables/#table-layout-algorithm>.
    fn distribute_width_to_columns(target_inline_size: Au, columns: &[ColumnLayout]) -> Vec<Au> {
        // No need to do anything if there is no column.
        // Note that tables without rows may still have columns.
        if columns.is_empty() {
            return Vec::new();
        }

        // > First, each column of the table is assigned a sizing type:
        // >  * percent-column: a column whose any constraint is defined to use a percentage only
        // >                    (with a value different from 0%)
        // >  * pixel-column: column whose any constraint is defined to use a defined length only
        // >                  (and is not a percent-column)
        // >  * auto-column: any other column
        // >
        // > Then, valid sizing methods are to be assigned to the columns by sizing type, yielding
        // > the following sizing-guesses:
        // >
        // > * The min-content sizing-guess is the set of column width assignments where
        // >   each column is assigned its min-content width.
        // > * The min-content-percentage sizing-guess is the set of column width assignments where:
        // >       * each percent-column is assigned the larger of:
        // >           * its intrinsic percentage width times the assignable width and
        // >           * its min-content width.
        // >       * all other columns are assigned their min-content width.
        // > * The min-content-specified sizing-guess is the set of column width assignments where:
        // >       * each percent-column is assigned the larger of:
        // >           * its intrinsic percentage width times the assignable width and
        // >           * its min-content width
        // >       * any other column that is constrained is assigned its max-content width
        // >       * all other columns are assigned their min-content width.
        // > * The max-content sizing-guess is the set of column width assignments where:
        // >       * each percent-column is assigned the larger of:
        // >           * its intrinsic percentage width times the assignable width and
        // >           * its min-content width
        // >       * all other columns are assigned their max-content width.
        let mut min_content_sizing_guesses = Vec::new();
        let mut min_content_percentage_sizing_guesses = Vec::new();
        let mut min_content_specified_sizing_guesses = Vec::new();
        let mut max_content_sizing_guesses = Vec::new();

        for column in columns {
            let min_content_width = column.content_sizes.min_content;
            let max_content_width = column.content_sizes.max_content;
            let constrained = column.constrained;

            let (
                min_content_percentage_sizing_guess,
                min_content_specified_sizing_guess,
                max_content_sizing_guess,
            ) = if let Some(percentage) = column.percentage {
                let resolved = target_inline_size.scale_by(percentage.0);
                let percent_guess = min_content_width.max(resolved);
                (percent_guess, percent_guess, percent_guess)
            } else if constrained {
                (min_content_width, max_content_width, max_content_width)
            } else {
                (min_content_width, min_content_width, max_content_width)
            };

            min_content_sizing_guesses.push(min_content_width);
            min_content_percentage_sizing_guesses.push(min_content_percentage_sizing_guess);
            min_content_specified_sizing_guesses.push(min_content_specified_sizing_guess);
            max_content_sizing_guesses.push(max_content_sizing_guess);
        }

        // > If the assignable table width is less than or equal to the max-content sizing-guess, the
        // > used widths of the columns must be the linear combination (with weights adding to 1) of
        // > the two consecutive sizing-guesses whose width sums bound the available width.
        //
        // > Otherwise, the used widths of the columns are the result of starting from the max-content
        // > sizing-guess and distributing the excess width to the columns of the table according to
        // > the rules for distributing excess width to columns (for used width).
        let max_content_sizing_sum = max_content_sizing_guesses.iter().sum();
        if target_inline_size >= max_content_sizing_sum {
            Self::distribute_extra_width_to_columns(
                columns,
                &mut max_content_sizing_guesses,
                max_content_sizing_sum,
                target_inline_size,
            );
            return max_content_sizing_guesses;
        }
        let min_content_specified_sizing_sum = min_content_specified_sizing_guesses.iter().sum();
        if target_inline_size == min_content_specified_sizing_sum {
            return min_content_specified_sizing_guesses;
        }
        let min_content_percentage_sizing_sum = min_content_percentage_sizing_guesses.iter().sum();
        if target_inline_size == min_content_percentage_sizing_sum {
            return min_content_percentage_sizing_guesses;
        }
        let min_content_sizes_sum = min_content_sizing_guesses.iter().sum();
        if target_inline_size <= min_content_sizes_sum {
            return min_content_sizing_guesses;
        }

        let bounds = |sum_a, sum_b| target_inline_size > sum_a && target_inline_size < sum_b;

        let blend = |a: &[Au], sum_a: Au, b: &[Au], sum_b: Au| {
            // First convert the Au units to f64 in order to do floating point division.
            let weight_a = (target_inline_size - sum_b).to_f64_px() / (sum_a - sum_b).to_f64_px();
            let weight_b = 1.0 - weight_a;

            let mut remaining_assignable_width = target_inline_size;
            let mut widths: Vec<Au> = a
                .iter()
                .zip(b.iter())
                .map(|(guess_a, guess_b)| {
                    let column_width = Au::from_f64_px(
                        guess_a.to_f64_px() * weight_a + guess_b.to_f64_px() * weight_b,
                    );
                    // Clamp to avoid exceeding the assignable width. This could otherwise
                    // happen when dealing with huge values whose sum is clamped to MAX_AU.
                    let column_width = column_width.min(remaining_assignable_width);
                    remaining_assignable_width -= column_width;
                    column_width
                })
                .collect();

            if remaining_assignable_width != Au(0) {
                // The computations above can introduce floating-point imprecisions.
                // Since these errors are very small (1Au), it's fine to simply adjust
                // the first column such that the total width matches the assignable width
                debug_assert!(
                    remaining_assignable_width >= Au(0),
                    "Sum of columns shouldn't exceed the assignable table width"
                );
                debug_assert!(
                    remaining_assignable_width <= Au::new(widths.len() as i32),
                    "A deviation of more than one Au per column is unlikely to be caused by float imprecision"
                );

                // We checked if the table had columns at the top of the function, so there
                // always is a first column
                widths[0] += remaining_assignable_width;
            }

            debug_assert!(widths.iter().sum::<Au>() == target_inline_size);

            widths
        };

        if bounds(min_content_sizes_sum, min_content_percentage_sizing_sum) {
            return blend(
                &min_content_sizing_guesses,
                min_content_sizes_sum,
                &min_content_percentage_sizing_guesses,
                min_content_percentage_sizing_sum,
            );
        }

        if bounds(
            min_content_percentage_sizing_sum,
            min_content_specified_sizing_sum,
        ) {
            return blend(
                &min_content_percentage_sizing_guesses,
                min_content_percentage_sizing_sum,
                &min_content_specified_sizing_guesses,
                min_content_specified_sizing_sum,
            );
        }

        assert!(bounds(
            min_content_specified_sizing_sum,
            max_content_sizing_sum
        ));
        blend(
            &min_content_specified_sizing_guesses,
            min_content_specified_sizing_sum,
            &max_content_sizing_guesses,
            max_content_sizing_sum,
        )
    }

    /// This is an implementation of *Distributing excess width to columns* from
    /// <https://drafts.csswg.org/css-tables/#distributing-width-to-columns>.
    fn distribute_extra_width_to_columns(
        columns: &[ColumnLayout],
        column_sizes: &mut [Au],
        column_sizes_sum: Au,
        assignable_width: Au,
    ) {
        let all_columns = 0..columns.len();
        let extra_inline_size = assignable_width - column_sizes_sum;

        let has_originating_cells =
            |column_index: &usize| columns[*column_index].has_originating_cells;
        let is_constrained = |column_index: &usize| columns[*column_index].constrained;
        let is_unconstrained = |column_index: &usize| !is_constrained(column_index);
        let has_percent_greater_than_zero = |column_index: &usize| {
            columns[*column_index]
                .percentage
                .is_some_and(|percentage| percentage.0 > 0.)
        };
        let has_percent_zero = |column_index: &usize| !has_percent_greater_than_zero(column_index);
        let has_max_content =
            |column_index: &usize| columns[*column_index].content_sizes.max_content != Au(0);

        let max_content_sum = |column_index: usize| columns[column_index].content_sizes.max_content;

        // > If there are non-constrained columns that have originating cells with intrinsic
        // > percentage width of 0% and with nonzero max-content width (aka the columns allowed to
        // > grow by this rule), the distributed widths of the columns allowed to grow by this rule
        // > are increased in proportion to max-content width so the total increase adds to the
        // > excess width.
        let unconstrained_max_content_columns = all_columns
            .clone()
            .filter(is_unconstrained)
            .filter(has_originating_cells)
            .filter(has_percent_zero)
            .filter(has_max_content);
        let total_max_content_width: Au = unconstrained_max_content_columns
            .clone()
            .map(max_content_sum)
            .sum();
        if total_max_content_width != Au(0) {
            for column_index in unconstrained_max_content_columns {
                column_sizes[column_index] += extra_inline_size.scale_by(
                    columns[column_index].content_sizes.max_content.to_f32_px()
                        / total_max_content_width.to_f32_px(),
                );
            }
            return;
        }

        // > Otherwise, if there are non-constrained columns that have originating cells with intrinsic
        // > percentage width of 0% (aka the columns allowed to grow by this rule, which thanks to the
        // > previous rule must have zero max-content width), the distributed widths of the columns
        // > allowed to grow by this rule are increased by equal amounts so the total increase adds to
        // > the excess width.
        let unconstrained_no_percent_columns = all_columns
            .clone()
            .filter(is_unconstrained)
            .filter(has_originating_cells)
            .filter(has_percent_zero);
        let total_unconstrained_no_percent = unconstrained_no_percent_columns.clone().count();
        if total_unconstrained_no_percent > 0 {
            let extra_space_per_column =
                extra_inline_size.scale_by(1.0 / total_unconstrained_no_percent as f32);
            for column_index in unconstrained_no_percent_columns {
                column_sizes[column_index] += extra_space_per_column;
            }
            return;
        }

        // > Otherwise, if there are constrained columns with intrinsic percentage width of 0% and
        // > with nonzero max-content width (aka the columns allowed to grow by this rule, which, due
        // > to other rules, must have originating cells), the distributed widths of the columns
        // > allowed to grow by this rule are increased in proportion to max-content width so the
        // > total increase adds to the excess width.
        let constrained_max_content_columns = all_columns
            .clone()
            .filter(is_constrained)
            .filter(has_originating_cells)
            .filter(has_percent_zero)
            .filter(has_max_content);
        let total_max_content_width: Au = constrained_max_content_columns
            .clone()
            .map(max_content_sum)
            .sum();
        if total_max_content_width != Au(0) {
            for column_index in constrained_max_content_columns {
                column_sizes[column_index] += extra_inline_size.scale_by(
                    columns[column_index].content_sizes.max_content.to_f32_px()
                        / total_max_content_width.to_f32_px(),
                );
            }
            return;
        }

        // > Otherwise, if there are columns with intrinsic percentage width greater than 0% (aka the
        // > columns allowed to grow by this rule, which, due to other rules, must have originating
        // > cells), the distributed widths of the columns allowed to grow by this rule are increased
        // > in proportion to intrinsic percentage width so the total increase adds to the excess
        // > width.
        let columns_with_percentage = all_columns.clone().filter(has_percent_greater_than_zero);
        let total_percent = columns_with_percentage
            .clone()
            .map(|column_index| columns[column_index].percentage.unwrap_or_default().0)
            .sum::<f32>();
        if total_percent > 0. {
            for column_index in columns_with_percentage {
                let column_percentage = columns[column_index].percentage.unwrap_or_default();
                column_sizes[column_index] +=
                    extra_inline_size.scale_by(column_percentage.0 / total_percent);
            }
            return;
        }

        // > Otherwise, if there is any such column, the distributed widths of all columns that have
        // > originating cells are increased by equal amounts so the total increase adds to the excess
        // > width.
        let has_originating_cells_columns = all_columns.filter(has_originating_cells);
        let total_has_originating_cells = has_originating_cells_columns.clone().count();
        if total_has_originating_cells > 0 {
            let extra_space_per_column =
                extra_inline_size.scale_by(1.0 / total_has_originating_cells as f32);
            for column_index in has_originating_cells_columns {
                column_sizes[column_index] += extra_space_per_column;
            }
            return;
        }

        // > Otherwise, the distributed widths of all columns are increased by equal amounts so the
        // total increase adds to the excess width.
        let extra_space_for_all_columns = extra_inline_size.scale_by(1.0 / columns.len() as f32);
        for guess in column_sizes.iter_mut() {
            *guess += extra_space_for_all_columns;
        }
    }
}

// Blitz adapter. Keep Taffy in charge of row sizing, placement and final cell layout.
use super::{
    BorderCollapse, LayoutPassState, TableCell, TableContext, TableTreeWrapper, resolve_calc_value,
};
use taffy::{
    AvailableSpace, BoxSizing, CompactLength, LayoutInput, LayoutPartialTree, MaybeResolve,
    RequestedAxis, ResolveOrZero, RunMode, Size, SizingMode, TrackSizingFunction, style_helpers,
};

fn ceil_au(px: f32) -> Au {
    Au::from_f64_au((f64::from(px) * f64::from(AU_PER_PX)).ceil())
}

fn length(value: CompactLength) -> Option<Au> {
    (value.tag() == CompactLength::LENGTH_TAG).then(|| Au::from_f32_px(value.value()))
}

fn percent(value: CompactLength) -> Option<Percentage> {
    (value.tag() == CompactLength::PERCENT_TAG).then(|| Percentage(value.value().max(0.0)))
}

impl TableLayout {
    // Servo compute_grid_min_max, excluding the table insets and inter-column gaps.
    fn intrinsic_widths(&self, expand_percent: bool) -> ContentSizes {
        let mut sizes = ContentSizes::default();
        let mut non_percent = Au(0);
        let mut percent_sum = 0.;
        let mut largest = Au(0);
        for col in &self.columns {
            let widths = col.content_sizes;
            sizes.min_content += widths.min_content;
            sizes.max_content += widths.max_content;
            match col.percentage {
                Some(Percentage(p)) if p > 0. => {
                    largest.max_assign(widths.max_content.scale_by(1.0 / p));
                    percent_sum += p;
                }
                _ => non_percent += widths.max_content,
            }
        }
        sizes.max_content.max_assign(largest);
        if percent_sum > 0. && non_percent > Au(0) {
            if percent_sum < 1. {
                sizes
                    .max_content
                    .max_assign(non_percent.scale_by(1. / (1. - percent_sum)));
            } else if expand_percent {
                sizes.max_content = app_units::MAX_AU;
            }
        }
        sizes
    }
}

fn measure_auto_cell(
    doc: &mut LayoutPassState<'_>,
    cell: &TableCell,
    constrained: bool,
    width: Option<Au>,
    pb: Au,
    natural_width: &mut f32,
) -> ContentSizes {
    let s = &cell.style;
    let outer = |v: Au| outer_size(v, s.box_sizing, pb);
    // Ask Blitz for border-box intrinsic sizes without reapplying the cell's width.
    let mut measure = |width| {
        let result = doc.compute_child_layout(
            crate::taffy_node_id(cell.node_id),
            LayoutInput {
                axis: RequestedAxis::Horizontal,
                run_mode: RunMode::ComputeSize,
                sizing_mode: SizingMode::ContentSize,
                available_space: Size {
                    width,
                    height: AvailableSpace::MaxContent,
                },
                ..LayoutInput::HIDDEN
            },
        );
        // Intrinsic measurements include the DOM cell borders. Collapsed
        // borders are already represented by the table gaps. Round up so
        // converting a text width to app units cannot force a line break.
        let measured = (result.size.width - cell.collapsed_border).max(0.);
        if cell.colspan == 1 && width == AvailableSpace::MaxContent {
            *natural_width = natural_width.max(measured);
        }
        ceil_au(measured)
    };
    let min = length(s.min_size.width.into_raw()).map(outer).unwrap_or(pb);
    let max = length(s.max_size.width.into_raw()).map(outer);
    let clamp = |value: Au| max.map_or(value, |max| value.min(max)).max(min);
    let min_content = clamp(measure(AvailableSpace::MinContent));
    let intrinsic = if constrained {
        min_content
    } else {
        measure(AvailableSpace::MaxContent)
    };
    let max_content = clamp(intrinsic.max(width.unwrap_or(pb))).max(min_content);
    ContentSizes {
        min_content,
        max_content,
    }
}

fn outer_size(size: Au, sizing: BoxSizing, padding_border: Au) -> Au {
    match sizing {
        BoxSizing::ContentBox => size + padding_border,
        BoxSizing::BorderBox => size.max(padding_border),
    }
}

/// Gather table-specific constraints before asking Grid to position the cells.
fn collect_measures(
    doc: &mut LayoutPassState<'_>,
    ctx: &TableContext,
    spacing: Au,
    preferred: Option<Au>,
) -> (TableLayout, Vec<f32>) {
    let count = ctx.column_count;
    let fixed = ctx.is_fixed;
    let mut solver = TableLayout {
        columns: vec![
            ColumnLayout {
                has_originating_cells: fixed,
                ..Default::default()
            };
            count
        ],
        spacing,
    };
    for (col, declared) in solver.columns.iter_mut().zip(&ctx.columns) {
        let min = length(declared.sizing.min.into_raw()).unwrap_or_default();
        let max = length(declared.sizing.max.into_raw());
        col.constrained = max.is_some();
        col.percentage = percent(declared.sizing.max.into_raw());
        col.content_sizes = ContentSizes {
            min_content: if fixed || max.is_none() { min } else { Au(0) },
            max_content: max.unwrap_or(min),
        };
    }

    // Establish constrainedness for the whole column before measuring any of its cells.
    for cell in &ctx.cells {
        let Some(col) = solver.columns.get_mut(cell.column as usize) else {
            continue;
        };
        col.has_originating_cells = true;
        if cell.colspan == 1
            && (!fixed || cell.row == 0)
            && cell.width.tag() == CompactLength::LENGTH_TAG
        {
            col.constrained = true;
        }
    }
    // Preserve Parley’s fractional advances when every track stays at its
    // natural size. App units alone can shift glyphs near rounding boundaries.
    let mut natural = if fixed {
        Vec::new()
    } else {
        vec![0.0_f32; count]
    };
    let mut spans = Vec::new();
    for cell in &ctx.cells {
        let start = cell.column as usize;
        let span = usize::from(cell.colspan);
        if span == 0 || start + span > count || (fixed && cell.row > 0) {
            continue;
        }
        let col = &mut solver.columns[start];
        if fixed
            && span == 1
            && ctx
                .columns
                .get(start)
                .is_some_and(|c| !c.sizing.max.is_auto())
        {
            continue;
        }
        let s = &cell.style;
        let pad = s.padding.resolve_or_zero(None, resolve_calc_value);
        let border = s.border.resolve_or_zero(None, resolve_calc_value);
        let pb = Au::from_f32_px(pad.left + pad.right + border.left + border.right);
        let width = length(cell.width.into_raw()).map(|v| outer_size(v, s.box_sizing, pb));
        let mut percentage = percent(cell.width.into_raw());
        if fixed && span > 1 {
            // In fixed layout, the first row divides a spanning cell's declared
            // width among its tracks. Explicit <col> sizes take precedence.
            let share = width.map(|w| {
                (w - spacing * (span as i32 - 1))
                    .max(Au(0))
                    .scale_by(1. / span as f32)
            });
            for item in &mut solver.columns[start..start + span] {
                if item.percentage.is_none() && !item.constrained {
                    item.percentage = percentage.map(|p| Percentage(p.0 / span as f32));
                    if let Some(value) = share {
                        item.constrained = true;
                        item.content_sizes = ContentSizes {
                            min_content: value,
                            max_content: value,
                        };
                    }
                }
            }
            continue;
        }
        if fixed
            && s.box_sizing == BoxSizing::ContentBox
            && let (Some(p), Some(target)) = (&mut percentage, preferred)
            && target > Au(0)
        {
            // Percentages on a content-box cell exclude its padding and borders.
            p.0 += pb.to_f32_px() / target.to_f32_px();
        }
        let content_sizes = if fixed {
            let value = width.unwrap_or_default();
            ContentSizes {
                min_content: value,
                max_content: value,
            }
        } else {
            measure_auto_cell(doc, cell, col.constrained, width, pb, &mut natural[start])
        };
        if span != 1 {
            spans.push(ColspanToDistribute {
                starting_column: start,
                span,
                content_sizes,
                percentage,
            });
        } else {
            col.content_sizes
                .min_content
                .max_assign(content_sizes.min_content);
            col.content_sizes
                .max_content
                .max_assign(content_sizes.max_content);
            if let Some(p) = percentage {
                col.percentage = Some(Percentage(p.0.max(col.percentage.unwrap_or_default().0)));
            }
        }
    }
    spans.sort_by(ColspanToDistribute::comparison_for_sort);
    solver.distribute_colspanned_cells_to_columns(spans);
    if !fixed {
        let mut remaining = 1.0;
        for col in &mut solver.columns {
            if let Some(p) = &mut col.percentage {
                p.0 = p.0.min(remaining);
                remaining -= p.0;
            }
        }
    }

    (solver, natural)
}

impl TableTreeWrapper<'_, '_> {
    pub(in crate::layout) fn size_columns(&mut self, inputs: &mut LayoutInput) {
        let ctx = &self.ctx;
        let count = ctx.column_count;
        if count == 0 {
            return;
        }
        let fixed = ctx.is_fixed;
        let style = &mut self.style;
        let basis = inputs.parent_size.width;
        let padding = style.padding.resolve_or_zero(basis, resolve_calc_value);
        let border = style.border.resolve_or_zero(basis, resolve_calc_value);
        let edges = padding.left + padding.right + border.left + border.right;
        let spacing = Au::from_f32_px(style.gap.width.resolve_or_zero(basis, resolve_calc_value));
        let inset = Au::from_f32_px(edges) + spacing * (count as i32 - 1);
        let adjustment = if style.box_sizing == BoxSizing::ContentBox {
            edges
        } else {
            0.
        };
        let available = |px: f32| (Au::from_f32_px(px) - inset).max(Au(0));
        let specified = |px: f32| available(px + adjustment);
        let preferred = inputs.known_dimensions.width.map(available).or_else(|| {
            if inputs.sizing_mode == SizingMode::ContentSize {
                return None;
            }
            style
                .size
                .width
                .maybe_resolve(basis, resolve_calc_value)
                .map(specified)
        });
        // Even tracks without originating cells share in fixed layout.
        let (solver, natural) = collect_measures(self.doc, ctx, spacing, preferred);
        // Avoid an infinite inverse percentage contribution in unconstrained
        // intrinsic queries (particularly flex bases and nested tables).
        let mut intrinsic = solver.intrinsic_widths(matches!(
            inputs.available_space.width,
            AvailableSpace::Definite(_)
        ));
        if ctx.nested_in_cell && inputs.available_space.width == AvailableSpace::MaxContent {
            intrinsic.max_content = solver
                .columns
                .iter()
                .map(|c| c.content_sizes.max_content)
                .sum();
        }
        let preferred = preferred.or_else(|| match style.size.width.tag() {
            CompactLength::MIN_CONTENT_TAG => Some(intrinsic.min_content),
            CompactLength::MAX_CONTENT_TAG => Some(
                solver
                    .columns
                    .iter()
                    .map(|c| c.content_sizes.max_content)
                    .sum(),
            ),
            CompactLength::STRETCH_TAG => inputs.available_space.width.into_option().map(available),
            _ => None,
        });
        let mut target = preferred.unwrap_or_else(|| match inputs.available_space.width {
            AvailableSpace::MinContent => intrinsic.min_content,
            AvailableSpace::MaxContent => intrinsic.max_content,
            AvailableSpace::Definite(w) => intrinsic.max_content.min(available(w)),
        });
        if let Some(max) = style
            .max_size
            .width
            .maybe_resolve(basis, resolve_calc_value)
        {
            target = target.min(specified(max));
            // Grid's second clamp would override the table's min-content floor.
            style.max_size.width = style_helpers::auto();
        }
        if let Some(min) = style
            .min_size
            .width
            .maybe_resolve(basis, resolve_calc_value)
        {
            target = target.max(specified(min));
        }
        target = target.max(intrinsic.min_content);
        // The sum of rounded columns can exceed an exactly fitting line of text.
        // Keep the unrounded maximum advances in that case, including when an
        // absolutely positioned ancestor is itself sized to this table.
        let raw_width = natural.iter().sum::<f32>() + inset.to_f32_px();
        let preserve_advance = preferred.is_none()
            && !fixed
            && ctx.border_collapse == BorderCollapse::Separate
            && inputs
                .available_space
                .width
                .into_option()
                .is_none_or(|w| raw_width <= w)
            && inputs.available_space.width != AvailableSpace::MinContent
            && target >= available(raw_width)
            && target <= intrinsic.max_content
            && solver.columns.iter().zip(&natural).all(|(col, &raw)| {
                col.percentage.is_none() && ceil_au(raw) == col.content_sizes.max_content
            });
        let widths = if preserve_advance {
            inputs.known_dimensions.width = Some(raw_width);
            natural
        } else {
            inputs.known_dimensions.width = Some((target + inset).to_f32_px());
            TableLayout::distribute_width_to_columns(target, &solver.columns)
                .into_iter()
                .map(Au::to_f32_px)
                .collect()
        };
        style.grid_template_columns = widths
            .into_iter()
            .map(|w| {
                let track: TrackSizingFunction = style_helpers::length(w);
                track.into()
            })
            .collect();
    }
}
