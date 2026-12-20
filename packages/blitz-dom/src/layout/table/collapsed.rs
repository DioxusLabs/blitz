/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
// Adapted from Servo's CollapsedBorder and TableLayout border resolution.
// https://github.com/servo/servo/blob/eeea6a92549526fd70a8550caf68e0695ec1256f/components/layout/table/layout.rs
use super::{
    BaseDocument, BorderCollapse, CopyStyleGetters, NodeId, TableCell, TableContext, WritingMode,
};
use app_units::Au;
use std::{collections::BTreeMap, ops::Range};
use style::{color::AbsoluteColor, logical_geometry::PhysicalSide, values::computed::BorderStyle};
use stylo_taffy::WritingModeExt;
use taffy::{Rect, style_helpers::length};

#[derive(Clone, Copy, Debug)]
pub struct Border {
    pub style: BorderStyle,
    pub width: Au,
    source: Option<(NodeId, PhysicalSide)>,
}

impl Border {
    const NONE: Self = Self {
        style: BorderStyle::None,
        width: Au(0),
        source: None,
    };
    const HIDDEN: Self = Self {
        style: BorderStyle::Hidden,
        ..Self::NONE
    };

    fn new(style: BorderStyle, width: Au, id: NodeId, side: PhysicalSide) -> Self {
        Self {
            style,
            width: if style.none_or_hidden() { Au(0) } else { width },
            source: Some((id, side)),
        }
    }

    /// Resolve currentColor at paint time, even for restyles that skip layout.
    pub fn color(self, doc: &BaseDocument) -> Option<AbsoluteColor> {
        if self.width == Au(0) {
            return None;
        }
        let (id, side) = self.source?;
        let style = doc.get_node(id)?.primary_styles()?;
        let b = style.get_border();
        let color = match side {
            PhysicalSide::Top => &b.border_top_color,
            PhysicalSide::Right => &b.border_right_color,
            PhysicalSide::Bottom => &b.border_bottom_color,
            PhysicalSide::Left => &b.border_left_color,
        };
        Some(color.resolve_to_absolute(&style.clone_color()))
    }

    // CSS Tables 3, border specificity. Exact ties keep the first candidate,
    // including when the colors differ. Stylo orders the visible styles.
    fn priority(self) -> (bool, Au, BorderStyle) {
        (self.style == BorderStyle::Hidden, self.width, self.style)
    }
}

// Boundaries are stored as runs. A large colspan needn't allocate an entire
// matrix of identical border records for every other row of the table.
#[derive(Clone, Debug, Default)]
struct Line(BTreeMap<usize, Border>);

impl Line {
    fn at(&self, i: usize) -> Border {
        self.0
            .range(..=i)
            .next_back()
            .map_or(Border::NONE, |(_, b)| *b)
    }

    fn apply(&mut self, range: Range<usize>, candidate: Border) {
        if candidate.style == BorderStyle::None || range.is_empty() {
            return;
        }
        for index in [range.start, range.end] {
            let old = self.at(index);
            self.0.entry(index).or_insert(old);
        }
        for (_, edge) in self.0.range_mut(range) {
            if candidate.priority() > edge.priority() {
                *edge = candidate;
            }
        }
    }

    fn half_width(&self, range: Range<usize>) -> f32 {
        let start = self.at(range.start).width;
        let width = self.0.range(range).fold(start, |w, (_, b)| w.max(b.width));
        width.to_f32_px() / 2.
    }
}

#[derive(Debug)]
pub struct CollapsedBorders {
    block: Vec<Line>,
    inline: Vec<Line>,
    pub wm: WritingMode,
    pub rtl: bool,
}

impl CollapsedBorders {
    fn taffy_order<T>(&self, mut sides: Rect<T>) -> Rect<T> {
        if self.rtl {
            std::mem::swap(&mut sides.left, &mut sides.right);
        }
        sides
    }

    fn apply(&mut self, doc: &BaseDocument, id: NodeId, rows: Range<usize>, cols: Range<usize>) {
        let Some(style) = doc.nodes[id].primary_styles() else {
            return;
        };
        let b = style.get_border();
        let sides = Rect {
            top: Border::new(
                b.border_top_style,
                b.border_top_width.0,
                id,
                PhysicalSide::Top,
            ),
            bottom: Border::new(
                b.border_bottom_style,
                b.border_bottom_width.0,
                id,
                PhysicalSide::Bottom,
            ),
            left: Border::new(
                b.border_left_style,
                b.border_left_width.0,
                id,
                PhysicalSide::Left,
            ),
            right: Border::new(
                b.border_right_style,
                b.border_right_width.0,
                id,
                PhysicalSide::Right,
            ),
        };
        let sides = self.taffy_order(self.wm.logical_rect(sides));
        self.block[rows.start].apply(cols.clone(), sides.top);
        self.block[rows.end].apply(cols.clone(), sides.bottom);
        self.inline[cols.start].apply(rows.clone(), sides.left);
        self.inline[cols.end].apply(rows, sides.right);
    }

    fn widths(&self, rows: Range<usize>, cols: Range<usize>) -> Rect<f32> {
        self.taffy_order(Rect {
            top: self.block[rows.start].half_width(cols.clone()),
            bottom: self.block[rows.end].half_width(cols.clone()),
            left: self.inline[cols.start].half_width(rows.clone()),
            right: self.inline[cols.end].half_width(rows),
        })
    }

    /// Physical sides for the slot in logical row and column order.
    pub fn slot(&self, row: usize, col: usize) -> Rect<Border> {
        self.wm.physical_rect(self.taffy_order(Rect {
            top: self.block[row].at(col),
            bottom: self.block[row + 1].at(col),
            left: self.inline[col].at(row),
            right: self.inline[col + 1].at(row),
        }))
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.block.len() - 1, self.inline.len() - 1)
    }
}

fn set_widths(doc: &mut BaseDocument, id: NodeId, widths: Option<Rect<f32>>) {
    let node = &mut doc.nodes[id];
    if node.layout_data().collapsed_border != widths {
        node.layout_data_mut().collapsed_border = widths;
        node.clear_layout_cache();
    }
}

impl TableContext {
    pub(super) fn resolve_borders(
        &mut self,
        doc: &mut BaseDocument,
        root: NodeId,
        wm: WritingMode,
    ) {
        // Direct table-cell children occupy an implicit row.
        let rows = 0..self.rows.len().max(usize::from(!self.cells.is_empty()));
        let cols = 0..self.column_count;
        if self.border_collapse != BorderCollapse::Collapse {
            set_widths(doc, root, None);
            for cell in &self.cells {
                set_widths(doc, cell.node_id, None);
            }
            return;
        }

        // A grid with no slots has no shared edges, even on the outside.
        if rows.is_empty() || cols.is_empty() {
            self.style.border = Rect::ZERO.map(length);
            set_widths(doc, root, Some(Rect::ZERO));
            return;
        }

        let mut edges = CollapsedBorders {
            block: vec![Line::default(); rows.end + 1],
            inline: vec![Line::default(); cols.end + 1],
            rtl: self.style.direction == taffy::Direction::Rtl,
            wm,
        };
        let area = |cell: &TableCell| {
            let r = cell.row as usize;
            let c = cell.column as usize;
            (
                r..(r + cell.rowspan as usize).min(rows.end),
                c..(c + cell.colspan as usize).min(cols.end),
            )
        };

        // Apply in descending origin precedence and then in table order.
        // A spanning cell suppresses even wide row and column borders inside it.
        for cell in &self.cells {
            let (r, c) = area(cell);
            for y in r.start + 1..r.end {
                edges.block[y].apply(c.clone(), Border::HIDDEN);
            }
            for x in c.start + 1..c.end {
                edges.inline[x].apply(r.clone(), Border::HIDDEN);
            }
            edges.apply(doc, cell.node_id, r, c);
        }
        for (i, row) in self.rows.iter().enumerate() {
            edges.apply(doc, row.node_id, i..i + 1, cols.clone());
        }
        let mut start = 0;
        for group in self.rows.chunk_by(|a, b| a.group == b.group) {
            if let Some(id) = group[0].group {
                edges.apply(doc, id, start..start + group.len(), cols.clone());
            }
            start += group.len();
        }
        // A childless colgroup supplies its own repeated tracks. Apply its
        // perimeter once, after individual columns have competed.
        let group_of = |col: &super::TableColumn| {
            col.group.or_else(|| {
                doc.nodes[col.node_id]
                    .display_style()
                    .is_some_and(|d| d.inside() == super::DisplayInside::TableColumnGroup)
                    .then_some(col.node_id)
            })
        };
        for (i, col) in self.columns.iter().enumerate() {
            if group_of(col) != Some(col.node_id) {
                edges.apply(doc, col.node_id, rows.clone(), i..i + 1);
            }
        }
        let mut start = 0;
        for group in self.columns.chunk_by(|a, b| group_of(a) == group_of(b)) {
            if let Some(id) = group_of(&group[0]) {
                edges.apply(doc, id, rows.clone(), start..start + group.len());
            }
            start += group.len();
        }
        edges.apply(doc, root, rows.clone(), cols.clone());

        for cell in &mut self.cells {
            let (r, c) = area(cell);
            let widths = edges.widths(r, c);
            cell.style.border = widths.map(length);
            set_widths(doc, cell.node_id, Some(wm.physical_rect(widths)));
        }
        let widths = edges.widths(rows, cols);
        self.style.border = widths.map(length);
        set_widths(doc, root, Some(wm.physical_rect(widths)));
        // A borderless collapsed table still overrides the CSS widths,
        // but does not need to visit any slots during painting.
        if edges
            .block
            .iter()
            .chain(&edges.inline)
            .any(|l| l.0.values().any(|b| b.width > Au(0)))
        {
            self.collapsed_borders = Some(edges);
        }
    }
}
