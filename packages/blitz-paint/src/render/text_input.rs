use std::ops::Range;

use super::ElementCx;
use crate::SELECTION_COLOR;
use crate::color::ToColorColor;
use crate::text::{TextPaintOptions, stroke_text};
use anyrender::{AntiAliasing, PaintScene};
use blitz_dom::{NodeId, node::TextBrush};
use kurbo::{Affine, Point, Rect};
use parley::{Affinity, BoundingBox, Cursor, Layout, Selection};
use peniko::Fill;
use style::values::computed::ColorOrAuto;

/// A document-local lookup borrowed by [`crate::paint_scene_with_text_inputs`].
pub trait TextInputs {
    /// Return `None` to paint this textarea with the built-in editor.
    fn get(&self, node: NodeId) -> Option<&dyn TextInputLayout>;
}

/// Read-only paint data for one textarea. All coordinates are in layout device
/// pixels (including the viewport scale, before visual zoom).
pub trait TextInputLayout {
    /// Vertical scroll distance from the beginning of the text.
    fn scroll_y(&self) -> f64;

    /// Emit fragments in paint order. The interval is relative to the unscrolled
    /// text origin and includes room for ink overflow. It can be unbounded, for
    /// example when text shadows could bring any line into view.
    fn visit(&self, visible: Range<f64>, emit: &mut dyn FnMut(TextFragment<'_>));
}

/// Part of a textarea, typically a cached group of paragraphs.
pub struct TextFragment<'a> {
    /// Shape at the document's layout scale with the textarea's node id as its brush.
    pub layout: &'a Layout<TextBrush>,
    /// Lines to draw. Exclude any synthetic trailing line at a paragraph boundary.
    pub lines: Range<usize>,
    /// Layout origin relative to the top of the unscrolled text.
    pub y: f64,
    /// Selection in this layout's local text offsets.
    pub selection: Option<Selection>,
    /// Caret in layout-local coordinates. Only the containing fragment supplies it.
    pub caret: Option<BoundingBox>,
}

impl ElementCx<'_, '_> {
    pub(super) fn draw_text_input_text(&self, scene: &mut impl PaintScene, pos: Point) {
        let Some(input) = self.text_input else { return };
        let external = if input.is_multiline {
            self.context
                .text_inputs
                .and_then(|inputs| inputs.get(self.node.id))
        } else {
            None
        };
        let offset = input.content_box_subpixel_offset;
        let scroll = input.scroll_offset as f64 * self.scale;
        let (scroll_x, scroll_y) = if input.is_multiline {
            (0.0, external.map_or(scroll, |layout| layout.scroll_y()))
        } else {
            (scroll, 0.0)
        };
        let x = (pos.x + offset.x as f64) * self.scale - scroll_x;
        let y = (pos.y + offset.y as f64 + self.node.text_input_v_centering_offset()) * self.scale
            - scroll_y;

        let visible = if input.is_multiline {
            self.visible_text_interval(y)
        } else {
            f64::NEG_INFINITY..f64::INFINITY
        };

        let mut draw = |fragment: TextFragment<'_>| {
            let lines = fragment.visible_lines(&visible);
            if lines.is_empty() {
                return;
            }
            let transform = self.transform * Affine::translate((x, y + fragment.y));
            if self.node.is_focussed() {
                self.draw_input_selection(scene, &fragment, &lines, transform);
            }
            stroke_text(
                scene,
                lines.map(|i| fragment.layout.get(i).unwrap()),
                self.context.dom,
                transform,
                TextPaintOptions {
                    scale: self.scale,
                    brush_override: None,
                    hint: self.visual_zoom == 1.0,
                },
                self.node.id,
                &mut self.context.draw_text_context.borrow_mut(),
            );
        };

        if let Some(layout) = external {
            layout.visit(visible.clone(), &mut draw);
        } else if let Some(layout) = input.editor.try_layout() {
            draw(TextFragment {
                layout,
                lines: 0..layout.len(),
                y: 0.0,
                selection: Some(input.editor.display_selection()),
                caret: if self.node.is_focussed() && input.editor.selection_is_collapsed() {
                    input.editor.cursor_geometry(1.5)
                } else {
                    None
                },
            });
        }
    }

    fn visible_text_interval(&self, origin_y: f64) -> Range<f64> {
        // Shadows and author-specified decorations can reach arbitrarily far.
        if !self.style.get_inherited_text().text_shadow.0.is_empty()
            || !self.style.get_text().text_decoration_line.is_empty()
        {
            return f64::NEG_INFINITY..f64::INFINITY;
        }
        // Text controls clip vertically at the padding box. Include the node's
        // own scroll translation, already applied to the content transform.
        let clip = self.frame.padding_box();
        let top = self.node.scroll_offset().y * self.scale - origin_y;
        // Keep extra lines for glyphs and IME underlines outside the line box.
        let overscan =
            (4.0 * self.style.get_font().font_size.used_size().px() as f64 * self.scale).max(128.0);
        top + clip.y0 - overscan..top + clip.y1 + overscan
    }

    fn draw_input_selection(
        &self,
        scene: &mut impl PaintScene,
        fragment: &TextFragment<'_>,
        lines: &Range<usize>,
        transform: Affine,
    ) {
        let mut fill = |rect: BoundingBox, color: crate::color::Color| {
            scene.fill(
                Fill::NonZero,
                transform,
                color,
                None,
                &Rect::new(rect.x0, rect.y0, rect.x1, rect.y1),
                AntiAliasing::Enabled,
            );
        };
        if let Some(selection) = fragment.selection.filter(|s| !s.is_collapsed()) {
            let selection = visible_selection(fragment.layout, selection, lines);
            selection.geometry_with(fragment.layout, |rect, line| {
                if lines.contains(&line) {
                    fill(rect, SELECTION_COLOR);
                }
            });
        } else if let Some(caret) = fragment.caret {
            let color = self.style.get_inherited_text().color;
            let caret_color = match &self.style.get_inherited_ui().caret_color.0 {
                ColorOrAuto::Auto => color,
                ColorOrAuto::Color(caret_color) => caret_color.resolve_to_absolute(&color),
            };
            fill(caret, caret_color.as_srgb_color());
        }
    }
}

impl TextFragment<'_> {
    fn visible_lines(&self, visible: &Range<f64>) -> Range<usize> {
        let mut start = self.lines.start;
        let mut end = self.lines.end.min(self.layout.len());
        if start >= end || (visible.start == f64::NEG_INFINITY && visible.end == f64::INFINITY) {
            return start..end;
        }
        // Skip directly to the first visible line even near the end of a large document.
        let limit = end;
        while start < end {
            let mid = start + (end - start) / 2;
            if self.y + (self.layout.get(mid).unwrap().metrics().block_max_coord as f64)
                < visible.start
            {
                start = mid + 1;
            } else {
                end = mid;
            }
        }
        while end < limit
            && self.y + self.layout.get(end).unwrap().metrics().block_min_coord as f64
                <= visible.end
        {
            end += 1;
        }
        start..end
    }
}

// Parley visits every selected line and treats the two endpoint lines specially.
// Keep one neighbouring line on either side so selecting all stays cheap without
// changing how wrapped lines, newlines and bidi runs at the clip edges are painted.
fn visible_selection(
    layout: &Layout<TextBrush>,
    selection: Selection,
    lines: &Range<usize>,
) -> Selection {
    let start = layout
        .get(lines.start.saturating_sub(1))
        .unwrap()
        .text_range()
        .start;
    let end = layout
        .get(lines.end)
        .map_or(usize::MAX, |line| line.text_range().end);
    let clamp = |cursor: Cursor| {
        if cursor.index() < start {
            Cursor::from_byte_index(layout, start, Affinity::Downstream)
        } else if cursor.index() > end {
            Cursor::from_byte_index(layout, end, Affinity::Upstream)
        } else {
            cursor
        }
    };
    Selection::new(clamp(selection.anchor()), clamp(selection.focus()))
}
