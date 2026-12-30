//! In the collapsed borders model each outer edge of a table is the border won by the
//! table and the cells touching that edge. The expected sizes match Chromium.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};

/// Lay out a collapsed table of 20x10 cells, returning its size and the position of
/// the first cell within it
fn layout(table_attrs: &str, rows: &str) -> ((f32, f32), (f32, f32)) {
    let harness = Harness::from_html(&format!(
        "<style>body {{ margin: 0 }} table {{ border-collapse: collapse }}
         td {{ padding: 0; width: 20px; height: 10px }}</style>
         <table {table_attrs}>{rows}</table>"
    ));
    let table = harness.layout_rect("table");
    let cell = harness.layout_rect("td");
    (
        (table.width, table.height),
        (cell.x - table.x, cell.y - table.y),
    )
}

#[test]
fn bottom_borders_do_not_give_the_table_a_top_edge() {
    let harness = Harness::from_html(
        "<style>table { border-collapse: collapse }
         td { height: 20px; padding: 8px 12px; border-bottom: 1px solid #d0d7de }</style>
         <table><thead><tr><td>A</td></tr></thead>
         <tbody><tr id=first><td id=cell>1</td></tr><tr><td>2</td></tr><tr><td>3</td></tr>
         <tr><td>4</td></tr></tbody></table>",
    );
    let table = harness.layout_rect("table");
    assert_eq!(table.height, 185.0);
    assert_eq!(harness.layout_rect("#cell").y - table.y, 37.0);
}

#[test]
fn each_edge_uses_the_cells_that_touch_it() {
    let cell = "<td></td>";
    let top_right = format!("<tr>{cell}<td style='border-top:4px solid'></td></tr>");
    assert_eq!(layout("", &top_right), ((40.0, 14.0), (0.0, 4.0)));

    let second_row = format!("<tr>{cell}</tr><tr><td style='border-left:4px solid'></td>");
    assert_eq!(layout("", &second_row), ((24.0, 20.0), (4.0, 0.0)));
}

#[test]
fn spanning_cells_touch_the_edges_they_reach() {
    let cell = "<td></td>";
    let rowspan = format!(
        "<tr>{cell}<td rowspan=2 style='height:20px;border-bottom:4px solid'></td></tr><tr>{cell}</tr>"
    );
    assert_eq!(layout("", &rowspan), ((40.0, 24.0), (0.0, 0.0)));

    let colspan = format!(
        "<tr>{cell}{cell}</tr><tr><td colspan=2 style='width:40px;border-right:4px solid'></td></tr>"
    );
    assert_eq!(layout("", &colspan), ((44.0, 20.0), (0.0, 0.0)));
}

#[test]
fn the_tables_own_border_competes_with_its_cells() {
    let row = |style: &str| format!("<tr><td style='{style}'></td></tr>");
    let table = "style='border:6px solid'";
    assert_eq!(layout(table, &row("")), ((32.0, 22.0), (6.0, 6.0)));
    assert_eq!(
        layout(table, &row("border-top:10px solid")),
        ((32.0, 26.0), (6.0, 10.0))
    );
    assert_eq!(
        layout(table, &row("border-left:hidden")),
        ((26.0, 22.0), (0.0, 6.0))
    );
}

#[test]
fn rtl_tables_keep_physical_sides() {
    let rows = "<tr><td></td><td style='border-left:4px solid'></td></tr>";
    let ((width, _), (x, _)) = layout("dir=rtl", rows);
    assert_eq!((width, x), (44.0, 24.0));
}

/// Paint a page at 60x40, returning a function to read the colour of a pixel
fn paint(html: &str) -> impl Fn(usize, usize) -> [u8; 3] {
    let options = HarnessOptions {
        width: 60,
        height: 40,
        ..Default::default()
    };
    let mut harness = Harness::from_html_with(html, options);
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.doc, 1.0, 60, 40, 0, 0),
        60,
        40,
    );
    move |x, y| {
        let i = (y * 60 + x) * 4;
        [buffer[i], buffer[i + 1], buffer[i + 2]]
    }
}

#[test]
fn outer_borders_are_painted_on_their_own_side() {
    let pixel = paint(
        "<style>body { margin: 0; background: white }
         table { border-collapse: collapse; border-left: 6px solid blue }
         td { padding: 0; width: 20px; height: 20px; border-bottom: 4px solid red }</style>
         <table><tr><td></td></tr></table>",
    );
    assert_eq!(pixel(3, 10), [0, 0, 255], "left: the table's border");
    assert_eq!(pixel(16, 22), [255, 0, 0], "bottom: the cell's border");
    assert_eq!(pixel(16, 1), [255, 255, 255], "no top border");
    assert_eq!(pixel(28, 10), [255, 255, 255], "no right border");
}

#[test]
fn corners_between_table_and_cell_borders_are_filled() {
    let pixel = paint(
        "<style>body { margin: 0; background: white }
         table { border-collapse: collapse; border: 6px solid blue }
         td { padding: 0; width: 20px; height: 20px; border-left: 10px solid red }</style>
         <table><tr><td></td></tr></table>",
    );
    assert_eq!(pixel(16, 3), [0, 0, 255], "top: the table's border");
    assert_eq!(pixel(1, 4), [255, 0, 0], "corner: the cell's border");
}
