//! Painting text inputs and markers, which Parley lays out.

use anyrender::{AntiAliasing, PaintScene};
use blitz_dom::node::Marker;
use blitz_dom::text::TTextLayout as _;
use blitz_dom::text::backend;
use blitz_dom::text::parley::{ParleyMarkerLayout, ParleyTextEditor, lines};
use blitz_dom::{BaseDocument, NodeId};
use kurbo::{Affine, Point};
use peniko::Fill;

use super::{DrawTextContext, TextPaintOptions, layout::stroke_text};
use crate::SELECTION_COLOR;
use crate::color::Color;

/// Paints the text of an `<input>` or `<textarea>`, and its selection and caret where it is
/// focussed.
///
/// `transform` takes the text's device pixels onto the scene.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_text_input(
    scene: &mut impl PaintScene,
    editor: &ParleyTextEditor,
    focussed: bool,
    caret_color: Color,
    doc: &BaseDocument,
    transform: Affine,
    options: TextPaintOptions,
    node_id: NodeId,
    context: &mut DrawTextContext,
) {
    let editor = editor.plain_editor();
    if focussed {
        // Render selection/caret
        for (rect, _line_idx) in editor.selection_geometry().iter() {
            scene.fill(
                Fill::NonZero,
                transform,
                SELECTION_COLOR,
                None,
                &convert_rect(rect),
                AntiAliasing::Enabled,
            );
        }
        if let Some(cursor) = editor.cursor_geometry(1.5) {
            scene.fill(
                Fill::NonZero,
                transform,
                caret_color,
                None,
                &convert_rect(&cursor),
                AntiAliasing::Enabled,
            );
        };
    }

    // Render text
    let Some(layout) = editor.try_layout() else {
        return;
    };
    stroke_text(
        scene,
        lines(layout),
        doc,
        transform,
        options,
        node_id,
        context,
    );
}

/// Paints a list item's outside marker, right-aligned before its border box, on the baseline of
/// the item's first line of text.
///
/// `pos` is the item's content box origin in CSS pixels, and `transform` takes the element's CSS
/// pixels, scaled to device pixels, onto the scene.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_marker(
    scene: &mut impl PaintScene,
    marker: &Marker,
    layout: &ParleyMarkerLayout,
    text_layout: Option<&backend::TextLayout>,
    item_layout: &taffy::Layout,
    doc: &BaseDocument,
    pos: Point,
    transform: Affine,
    options: TextPaintOptions,
    node_id: NodeId,
    context: &mut DrawTextContext,
) {
    // Right align and pad the bullet when rendering outside
    let x_padding = match marker {
        Marker::Char(_) => 8.0,
        Marker::String(_) => 0.0,
    };
    // Outside markers are placed outside the list item's border box
    // (`pos` is the origin of its content box)
    let x_offset = -(layout.full_width() / layout.scale()
        + x_padding
        + item_layout.padding.left
        + item_layout.border.left);

    // Align the marker with the baseline of the first line of text in the list item
    let y_offset = text_layout
        .and_then(|text_layout| text_layout.first_baseline())
        .zip(lines(layout).next())
        .map_or(0.0, |(baseline, marker_line)| {
            baseline - marker_line.baseline / layout.scale()
        });

    let pos = Point {
        x: pos.x + x_offset as f64,
        y: pos.y + y_offset as f64,
    };

    let transform = transform * Affine::translate((pos.x * options.scale, pos.y * options.scale));

    stroke_text(
        scene,
        lines(layout),
        doc,
        transform,
        options,
        node_id,
        context,
    );
}

/// Converts parley BoundingBox into peniko Rect
fn convert_rect(rect: &blitz_dom::text::parley::parley::BoundingBox) -> kurbo::Rect {
    peniko::kurbo::Rect::new(rect.x0, rect.y0, rect.x1, rect.y1)
}
