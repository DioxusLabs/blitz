use anyrender::{AntiAliasing, PaintScene};
use blitz_dom::CopyStyleGetters;
use blitz_dom::node::SpecialElementData;
use kurbo::{BezPath, Cap, Circle, Insets, Join, PathEl, Point, Rect, Shape as _, Stroke, Vec2};
use peniko::{Color, Fill};
use smallvec::SmallVec;
use style::{
    computed_values::{
        border_collapse::T as BorderCollapse, direction::T as StyloDirection,
        position::T as Position,
    },
    values::{
        computed::{
            BorderStyle, CSSPixelLength, Color as StyloColor, ColumnCount, ColumnSpan,
            OutlineStyle, length::NonNegativeLengthOrAuto,
        },
        generics::length::GenericLengthPercentageOrNormal as LengthPercentageOrNormal,
    },
};

use crate::{
    color::{ToColorColor as _, contrast_ratio},
    kurbo_css::{CssBox, Edge, NonUniformRoundedRectRadii},
    render::{ElementCx, PhysicalTracks},
};

/// A darker version of a colour (mirrors WebKit/Blink's `Color::Dark`): the
/// brightest channel is reduced by a fixed amount and the others scaled to match,
/// preserving hue.
fn darken(color: Color) -> Color {
    let [r, g, b, a] = color.components;
    let v = r.max(g).max(b);
    if v == 0.0 {
        return color;
    }
    let multiplier = ((v - 0.33) / v).max(0.0);
    Color::new([r * multiplier, g * multiplier, b * multiplier, a])
}

/// A lighter version of a colour (mirrors WebKit/Blink's `Color::Light`): the
/// brightest channel is increased by a fixed amount and the others scaled to
/// match, preserving hue.
fn lighten(color: Color) -> Color {
    let [r, g, b, a] = color.components;
    let v = r.max(g).max(b);
    if v == 0.0 {
        // Pure black: WebKit uses a fixed dark grey (0x545454).
        return Color::new([0.33, 0.33, 0.33, a]);
    }
    let multiplier = (v + 0.33).min(1.0) / v;
    Color::new([r * multiplier, g * multiplier, b * multiplier, a])
}

/// The colour of a single edge of an `inset`/`outset` border.
///
/// An `outset` border is raised: the top/left edges use the "lighter" shade and
/// the bottom/right edges the "darker" shade (`inset` is the reverse). The exact
/// shading matches Chrome's `CalculateInsetOutsetColor`:
///
/// * The darker edge is always darkened.
/// * The lighter edge keeps the base colour unchanged, *except* for colours dark
///   enough that the darkened edge wouldn't have enough contrast against the base
///   colour, which are lightened instead so the bevel stays visible.
fn beveled_edge_color(color: Color, edge: Edge, inset: bool) -> Color {
    let top_or_left = matches!(edge, Edge::Top | Edge::Left);
    let should_darken = top_or_left == inset;

    let dark_color = darken(color);
    if should_darken {
        return dark_color;
    }

    // Lighter edge. Chrome uses the base colour as-is unless the colour is dark
    // enough that the darkened edge lacks contrast against it. The red/green
    // shortcut mirrors Chrome: for those colours the contrast is always
    // sufficient, so the base colour is used without a contrast check.
    let [r, g, _, _] = color.components;
    if r >= 150.0 / 255.0 || g >= 92.0 / 255.0 {
        return color;
    }

    // Lighten only when the darkened edge would be too low-contrast to read.
    const MIN_CONTRAST_RATIO: f32 = 1.75;
    if contrast_ratio(color, dark_color) < MIN_CONTRAST_RATIO {
        lighten(color)
    } else {
        color
    }
}

/// The (outer half, inner half) colours of a single edge of a `groove`/`ridge`
/// border.
///
/// A `groove` looks carved into the page: its outer half is shaded like `inset`
/// and its inner half like `outset`. `ridge` is the reverse (raised).
fn grooved_edge_colors(color: Color, edge: Edge, ridge: bool) -> (Color, Color) {
    let outer = beveled_edge_color(color, edge, !ridge);
    let inner = beveled_edge_color(color, edge, ridge);
    (outer, inner)
}

/// The `(dash, gap)` lengths of a dashed border, as multiples of the border
/// thickness.
///
/// Matches Chrome: borders that are at least 3px use a 2:1 dash-to-gap ratio,
/// while thinner borders use longer dashes and gaps (3:2) so they still read as
/// dashes rather than dots or a solid line. `thickness` and `scale` are in device
/// pixels; the 3px threshold is applied in CSS pixels.
fn dashed_ratios(thickness: f64, scale: f64) -> (f64, f64) {
    if thickness >= 3.0 * scale {
        (2.0, 1.0)
    } else {
        (3.0, 2.0)
    }
}

/// Return `count` points spaced `spacing` apart (by arc length) along `path`,
/// starting at its beginning. Used to place dots along a rounded border.
fn sample_points_along_path(path: &BezPath, spacing: f64, count: usize) -> Vec<Point> {
    // Flatten to a polyline so we can walk it by arc length.
    let mut poly: Vec<Point> = Vec::new();
    kurbo::flatten(path.iter(), 0.1, |el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => poly.push(p),
        PathEl::ClosePath => {
            if let Some(&first) = poly.first() {
                poly.push(first);
            }
        }
        _ => {}
    });

    let mut points = Vec::with_capacity(count);
    if poly.len() < 2 {
        return points;
    }

    let mut seg = 0;
    let mut seg_start = 0.0;
    let mut seg_len = (poly[1] - poly[0]).hypot();
    for i in 0..count {
        let target = i as f64 * spacing;
        while seg + 2 < poly.len() && target > seg_start + seg_len {
            seg_start += seg_len;
            seg += 1;
            seg_len = (poly[seg + 1] - poly[seg]).hypot();
        }
        let t = if seg_len > 0.0 {
            ((target - seg_start) / seg_len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        points.push(poly[seg].lerp(poly[seg + 1], t));
    }
    points
}

/// The style and colour of one edge of a border or outline.
#[derive(Clone, Copy)]
struct BorderSide {
    style: BorderStyle,
    color: Color,
}

impl ElementCx<'_, '_> {
    /// Draw all borders for a node
    pub(crate) fn draw_border(&self, scene: &mut impl PaintScene) {
        let border = self.style.get_border();
        let current_color = self.style.clone_color();
        let side = |style: BorderStyle, color: &StyloColor| BorderSide {
            style,
            color: color.resolve_to_absolute(&current_color).as_srgb_color(),
        };
        let sides = [
            side(border.border_top_style, &border.border_top_color),
            side(border.border_right_style, &border.border_right_color),
            side(border.border_bottom_style, &border.border_bottom_color),
            side(border.border_left_style, &border.border_left_color),
        ];
        self.draw_border_frame(scene, &self.frame, sides);
    }

    /// Draw the border region of `frame`, with `sides` giving the style and colour of
    /// its top, right, bottom and left edges. Paints both borders and outlines.
    fn draw_border_frame(
        &self,
        scene: &mut impl PaintScene,
        frame: &CssBox,
        sides: [BorderSide; 4],
    ) {
        // Fast path: a uniform-width, single-color solid border whose corners are
        // all circular arcs (equal x and y radius — sharp rectangles, ordinary
        // rounded rectangles and circles all qualify) can be drawn as a single
        // stroke along its center-line instead of a fill per edge. Besides being
        // faster, this works around Vello seam artifacts at the quarter-arc joins
        // when a thin circular/elliptical border is drawn as the
        // border-box/padding-box annulus.
        //
        // A full ellipse (`border-radius: 50%` on a non-square box) has the same
        // seam problem but no rounded-rect representation, so it is stroked as an
        // ellipse.
        let color = sides[0].color;
        let uniform_solid = sides
            .iter()
            .all(|side| side.style == BorderStyle::Solid && side.color == color);
        if uniform_solid {
            let bw = frame.border_width;
            let uniform_width = bw.x0 == bw.y0 && bw.x0 == bw.x1 && bw.x0 == bw.y1 && bw.x0 > 0.0;
            if uniform_width && color.components[3] > 0.0 {
                let bb = frame.border_box;
                let pb = frame.padding_box();
                let width = (bb.width() - pb.width()) / 2.0;
                // Miter join keeps sharp corners square. It has no effect on rounded
                // corners, whose arcs meet the straight edges tangentially.
                let stroke = Stroke::new(width).with_join(Join::Miter);

                if frame.is_uniform_corner_border() {
                    let radii = frame.border_radii;
                    // The stroke matches the CSS border shape only when each corner is
                    // sharp or its radius is at least the border width (outer radius
                    // `r`, inner radius `r - width`, concentric). For 0 < r < width CSS
                    // draws a rounded outer edge against a sharp inner corner, which a
                    // stroke can't represent — leave those to the per-edge fill.
                    let is_exact = |r: Vec2| r.x == 0.0 || r.x >= width;
                    let stroke_is_exact = is_exact(radii.top_left)
                        && is_exact(radii.top_right)
                        && is_exact(radii.bottom_right)
                        && is_exact(radii.bottom_left);
                    if stroke_is_exact {
                        let half_width = width / 2.0;
                        // Center-line rect, and corner radii shrunk to match.
                        let centerline_box = bb - Insets::uniform(half_width);
                        let centerline_radius = |r: Vec2| (r.x - half_width).max(0.0);
                        let radii = kurbo::RoundedRectRadii::new(
                            centerline_radius(radii.top_left),
                            centerline_radius(radii.top_right),
                            centerline_radius(radii.bottom_right),
                            centerline_radius(radii.bottom_left),
                        );
                        let rr = kurbo::RoundedRect::from_rect(centerline_box, radii);
                        scene.stroke(
                            &stroke,
                            self.transform,
                            color,
                            None,
                            &rr,
                            AntiAliasing::Enabled,
                        );
                        return;
                    }
                } else if frame.is_elliptical_border() {
                    // Center-line radii, straight from the boxes.
                    let rx = (bb.width() + pb.width()) / 4.0;
                    let ry = (bb.height() + pb.height()) / 4.0;
                    let e = kurbo::Ellipse::new(bb.center(), (rx, ry), 0.0);
                    scene.stroke(
                        &stroke,
                        self.transform,
                        color,
                        None,
                        &e,
                        AntiAliasing::Enabled,
                    );
                    return;
                }
            }
        }

        // (colour, path) pairs to be filled. Several entries may share a colour;
        // they are grouped before filling so that adjacent same-coloured regions
        // are drawn together, avoiding anti-aliasing seams between them.
        //
        // At most 8 entries: 4 edges, each of which can contribute 2 (the outer
        // and inner halves of a `groove`/`ridge`).
        let mut borders: SmallVec<[(Color, BezPath); 8]> = SmallVec::new();

        let edges = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];
        for (edge, side) in edges.into_iter().zip(sides) {
            let color = side.color;
            if color.components[3] <= 0.0 {
                continue;
            }

            match side.style {
                // `none`/`hidden` produce a zero-width border during layout, but
                // guard against drawing them anyway.
                BorderStyle::None | BorderStyle::Hidden => {}

                // Dashed and dotted edges are drawn immediately as their own
                // (clipped) shapes rather than being batched with the solid edges.
                BorderStyle::Dotted => self.draw_dotted_border_edge(scene, frame, edge, color),
                BorderStyle::Dashed => self.draw_dashed_border_edge(scene, frame, edge, color),

                // A double border is two solid lines separated by a gap, splitting
                // the border width into three equal parts (outer line / gap / inner
                // line). Both lines share a color, so both rings are placed into a
                // single path.
                BorderStyle::Double => {
                    // Needs at least 3px (one device pixel per line and per gap) to
                    // render as two lines; thinner borders fall back to a solid
                    // fill, matching browser behaviour.
                    let path = if frame.edge_width(edge) < 3.0 * self.scale {
                        frame.border_edge_shape(edge)
                    } else {
                        let mut path = frame.border_slice(0.0, 1.0 / 3.0).border_edge_shape(edge);
                        path.extend(&frame.border_slice(2.0 / 3.0, 1.0).border_edge_shape(edge));
                        path
                    };
                    borders.push((color, path));
                }

                // `inset`/`outset` are solid, but each edge is shaded lighter or
                // darker to give a bevelled (3D) appearance.
                BorderStyle::Inset | BorderStyle::Outset => {
                    let inset = side.style == BorderStyle::Inset;
                    let shade = beveled_edge_color(color, edge, inset);
                    borders.push((shade, frame.border_edge_shape(edge)));
                }

                // `groove`/`ridge` split each edge into an outer and an inner half,
                // each shaded as if it were `inset`/`outset`, producing a carved or
                // raised ridge.
                BorderStyle::Groove | BorderStyle::Ridge => {
                    let ridge = side.style == BorderStyle::Ridge;
                    let (outer, inner) = grooved_edge_colors(color, edge, ridge);
                    borders.push((outer, frame.border_slice(0.0, 0.5).border_edge_shape(edge)));
                    borders.push((inner, frame.border_slice(0.5, 1.0).border_edge_shape(edge)));
                }

                // Solid fills the whole edge region with the border colour.
                BorderStyle::Solid => {
                    borders.push((color, frame.border_edge_shape(edge)));
                }
            }
        }

        if borders.is_empty() {
            return;
        }

        // Group together identical colors by sorting, then fill each group as a
        // single path.
        borders.sort_unstable_by(|a, b| {
            a.0.components
                .partial_cmp(&b.0.components)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut start = 0;
        while start < borders.len() {
            let color = borders[start].0;
            let mut path = std::mem::take(&mut borders[start].1);
            let mut next = start + 1;
            while next < borders.len() && borders[next].0 == color {
                path.extend(&borders[next].1);
                next += 1;
            }
            scene.fill(
                Fill::NonZero,
                self.transform,
                color,
                None,
                &path,
                AntiAliasing::Enabled,
            );
            start = next;
        }
    }

    /// Draw a single `dashed` border edge.
    ///
    /// The dashes are produced by stroking the centre line of the border with a
    /// dash pattern (butt caps give them flat, square ends). Everything is clipped
    /// to the edge's region (the same trapezoid used by the solid path) so corners
    /// are mitred, adjacent edges of different colors don't overlap, and any
    /// border-radius is respected.
    fn draw_dashed_border_edge(
        &self,
        scene: &mut impl PaintScene,
        frame: &CssBox,
        edge: Edge,
        color: Color,
    ) {
        let thickness = frame.edge_width(edge);
        if thickness <= 0.0 {
            return;
        }

        let (dash_ratio, gap_ratio) = dashed_ratios(thickness, self.scale);

        // Work out the centre line to stroke and the dash/gap lengths along it.
        let (centerline, dash, gap) = if frame.has_border_radius() {
            // Rounded corners: stroke the rounded centre line running through the
            // whole perimeter. Every edge uses the same centre line and pattern, so
            // dashes stay continuous and aligned as they wrap around each corner.
            // Dash and gap keep their ratio, sized so a whole number of periods fit
            // exactly around the perimeter (kurbo merges the dash across the seam).
            let mut centerline = frame.border_slice(0.0, 0.5).padding_box_path();
            centerline.close_path();
            let perimeter = centerline.perimeter(0.1);
            if perimeter <= 0.0 {
                return;
            }
            let period0 = (dash_ratio + gap_ratio) * thickness;
            let count = (perimeter / period0).round().max(1.0);
            let period = perimeter / count;
            let dash = period * dash_ratio / (dash_ratio + gap_ratio);
            (centerline, dash, period - dash)
        } else {
            // Square corners: stroke a straight line through the middle of the edge,
            // corner to corner. Dash and gap keep their ratio but are scaled so the
            // edge both starts and ends with a dash (covering the corners).
            let bb = frame.border_box;
            let half = thickness / 2.0;
            let (start, end, length) = match edge {
                Edge::Top => (
                    Point::new(bb.x0, bb.y0 + half),
                    Point::new(bb.x1, bb.y0 + half),
                    bb.width(),
                ),
                Edge::Bottom => (
                    Point::new(bb.x0, bb.y1 - half),
                    Point::new(bb.x1, bb.y1 - half),
                    bb.width(),
                ),
                Edge::Left => (
                    Point::new(bb.x0 + half, bb.y0),
                    Point::new(bb.x0 + half, bb.y1),
                    bb.height(),
                ),
                Edge::Right => (
                    Point::new(bb.x1 - half, bb.y0),
                    Point::new(bb.x1 - half, bb.y1),
                    bb.height(),
                ),
            };
            if length <= 0.0 {
                return;
            }
            let dash0 = dash_ratio * thickness;
            let gap0 = gap_ratio * thickness;
            // `count` dashes with `count - 1` gaps between them.
            let count = ((length + gap0) / (dash0 + gap0)).round().max(1.0);
            let r = dash_ratio / gap_ratio;
            let gap = length / (count * r + count - 1.0);

            let mut line = BezPath::new();
            line.move_to(start);
            line.line_to(end);
            (line, r * gap, gap)
        };

        let stroke = Stroke::new(thickness)
            .with_caps(Cap::Butt)
            .with_dashes(0.0, [dash, gap]);
        let clip = frame.border_edge_shape(edge);
        scene.push_clip_layer(Fill::NonZero, self.transform, &clip);
        scene.stroke(
            &stroke,
            self.transform,
            color,
            None,
            &centerline,
            AntiAliasing::Enabled,
        );
        scene.pop_layer();
    }

    /// Draw a single `dotted` border edge.
    ///
    /// Dots are filled circles (diameter == border thickness). Unlike dashes they
    /// can't be produced by stroking, because kurbo doesn't emit zero-length dashes
    /// (so a round-capped dash pattern would render nothing); drawing them
    /// explicitly also lets us anchor a dot in each square corner. Everything is
    /// clipped to the edge's region, as for the other styles.
    fn draw_dotted_border_edge(
        &self,
        scene: &mut impl PaintScene,
        frame: &CssBox,
        edge: Edge,
        color: Color,
    ) {
        let thickness = frame.edge_width(edge);
        if thickness <= 0.0 {
            return;
        }
        let radius = thickness / 2.0;

        let mut path = BezPath::new();
        if frame.has_border_radius() {
            // Rounded corners: dots spaced evenly around the rounded centre line so
            // the ring wraps seamlessly around the corners.
            let mut centerline = frame.border_slice(0.0, 0.5).padding_box_path();
            centerline.close_path();
            let perimeter = centerline.perimeter(0.1);
            if perimeter <= 0.0 {
                return;
            }
            let count = (perimeter / (2.0 * thickness)).round().max(1.0);
            let spacing = perimeter / count;
            for center in sample_points_along_path(&centerline, spacing, count as usize) {
                path.extend(Circle::new(center, radius).path_elements(0.1));
            }
        } else {
            // Square corners: a dot is anchored in each corner (both ends of the
            // edge, inset by the radius so it sits snugly in the corner) and the
            // rest are spread evenly between them.
            let bb = frame.border_box;
            let length = match edge {
                Edge::Top | Edge::Bottom => bb.width(),
                Edge::Left | Edge::Right => bb.height(),
            };
            if length <= 0.0 {
                return;
            }
            let dot_center = |along: f64| -> Point {
                match edge {
                    Edge::Top => Point::new(bb.x0 + along, bb.y0 + radius),
                    Edge::Bottom => Point::new(bb.x0 + along, bb.y1 - radius),
                    Edge::Left => Point::new(bb.x0 + radius, bb.y0 + along),
                    Edge::Right => Point::new(bb.x1 - radius, bb.y0 + along),
                }
            };

            let span = length - thickness;
            if span <= 0.0 {
                // Edge too short to fit two dots; place a single centred dot.
                let center = dot_center(length / 2.0);
                path.extend(Circle::new(center, radius).path_elements(0.1));
            } else {
                // Aim for a centre-to-centre spacing of about two dot diameters,
                // then adjust it so the first and last dots land in the corners.
                let gaps = (span / (2.0 * thickness)).round().max(1.0) as usize;
                let spacing = span / gaps as f64;
                for i in 0..=gaps {
                    let center = dot_center(radius + i as f64 * spacing);
                    path.extend(Circle::new(center, radius).path_elements(0.1));
                }
            }
        }

        let clip = frame.border_edge_shape(edge);
        scene.push_clip_layer(Fill::NonZero, self.transform, &clip);
        scene.fill(
            Fill::NonZero,
            self.transform,
            color,
            None,
            &path,
            AntiAliasing::Enabled,
        );
        scene.pop_layer();
    }

    pub(crate) fn draw_table_borders(&self, scene: &mut impl PaintScene) {
        let SpecialElementData::TableRoot(table) = &self.element.special_data else {
            return;
        };
        // Borders are only handled at the table level when BorderCollapse::Collapse
        if table.border_collapse != BorderCollapse::Collapse {
            return;
        }

        let Some(grid_info) = &mut *table.computed_grid_info.borrow_mut() else {
            return;
        };
        let Some(border_style) = table.border_style.as_deref() else {
            return;
        };

        let outer_border_style = self.style.get_border();

        let cols = PhysicalTracks::from_tracks(&grid_info.columns);
        let rows = PhysicalTracks::from_tracks(&grid_info.rows);

        // TODO: support different colors for different borders
        let current_color = self.style.clone_color();
        let border_color = border_style
            .border_top_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();

        // No need to draw transparent borders (as they won't be visible anyway)
        if border_color == Color::TRANSPARENT {
            return;
        }

        // Border widths are not adjusted for border-style in computed styles,
        // so a border with `none`/`hidden` style must be treated as zero-width.
        if border_style.border_top_style.none_or_hidden() {
            return;
        }

        // The borders are laid out as the gutters between the tracks, and as the border
        // of the table around them. Track positions are relative to the table's border box.
        let border_width = table.style.gap.map(|gap| gap.into_raw().value() as f64);
        let left = cols.origin() as f64 - border_width.width;
        let right = (cols.origin() + cols.span()) as f64 + border_width.width;
        let top = rows.origin() as f64 - border_width.height;
        let bottom = (rows.origin() + rows.span()) as f64 + border_width.height;

        let mut fill = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let shape = Rect::new(x0, y0, x1, y1).scale_from_origin(self.scale);
            scene.fill(
                Fill::NonZero,
                self.transform,
                border_color,
                None,
                &shape,
                AntiAliasing::Enabled,
            );
        };

        // Horizontal borders: the outer edges, then the gutters between adjacent row tracks.
        // The vertical borders are drawn between them so that no corner is painted twice.
        if outer_border_style.border_top_style != BorderStyle::Hidden {
            fill(left, top, right, top + border_width.height);
        }
        if outer_border_style.border_bottom_style != BorderStyle::Hidden {
            fill(left, bottom - border_width.height, right, bottom);
        }
        for (prev, next) in rows.iter().zip(rows.iter().skip(1)) {
            fill(left, prev.end as f64, right, next.start as f64);
        }

        // Vertical borders, one segment per row
        for row in rows.iter() {
            let (y0, y1) = (row.start as f64, row.end as f64);
            if outer_border_style.border_left_style != BorderStyle::Hidden {
                fill(left, y0, left + border_width.width, y1);
            }
            if outer_border_style.border_right_style != BorderStyle::Hidden {
                fill(right - border_width.width, y0, right, y1);
            }
            for (prev, next) in cols.iter().zip(cols.iter().skip(1)) {
                fill(prev.end as f64, y0, next.start as f64, y1);
            }
        }
    }

    /// Draw a node's outline as a uniform border around its border box, pushed out by
    /// `outline-offset`. `outline-style: auto` is not painted.
    pub(crate) fn draw_outline(&self, scene: &mut impl PaintScene) {
        let outline = self.style.get_outline();
        let OutlineStyle::BorderStyle(style) = outline.outline_style else {
            return;
        };
        if style.none_or_hidden() {
            return;
        }
        let width = outline.outline_width.0.to_f64_px() * self.scale;
        if width <= 0.0 {
            return;
        }

        let current_color = self.style.clone_color();
        let color = outline
            .outline_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();
        let offset = outline.outline_offset.to_f64_px() * self.scale;
        let frame = self.frame.outline_as_border(width, offset);
        self.draw_border_frame(scene, &frame, [BorderSide { style, color }; 4]);
    }

    /// Draw column rules between populated columns of a multi-column container.
    ///
    /// Column positions are derived from the container's style and direct in-flow
    /// children rather than stored on each node, matching `compute_multicol_layout`.
    pub(crate) fn draw_column_rules(&self, scene: &mut impl PaintScene) {
        let column = self.style.get_column();
        if !column.is_multicol() {
            return;
        }
        let rule_style = column.column_rule_style;
        if rule_style.none_or_hidden() {
            return;
        }
        let rule_width = column.column_rule_width.0.to_f64_px() * self.scale;
        if rule_width <= 0.0 {
            return;
        }

        // Only containers laid out by `compute_multicol_layout` have columns.
        if self.node.flags.is_inline_root()
            || !matches!(self.element.special_data, SpecialElementData::None)
            || !matches!(
                self.node.taffy_display(),
                taffy::Display::Block | taffy::Display::FlowRoot
            )
        {
            return;
        }

        let current_color = self.style.clone_color();
        let color = column
            .column_rule_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();
        if color.components[3] == 0.0 {
            return;
        }

        let layout = self.node.final_layout();
        let content_width = layout.content_box_width().max(0.0);
        let content_height = layout.content_box_height().max(0.0);
        if content_height <= 0.0 {
            return;
        }

        let gap = match &self.style.get_position().column_gap {
            LengthPercentageOrNormal::LengthPercentage(gap) => gap
                .0
                .resolve(CSSPixelLength::new(content_width))
                .px()
                .max(0.0),
            LengthPercentageOrNormal::Normal => {
                self.style.get_font().font_size.computed_size().px()
            }
        };

        let column_count = match column.column_count {
            ColumnCount::Integer(count) => Some(count.0.clamp(1, u16::MAX as i32) as usize),
            ColumnCount::Auto => None,
        };
        let column_width = match column.column_width {
            NonNegativeLengthOrAuto::LengthPercentage(width) => Some(width.0.px()),
            NonNegativeLengthOrAuto::Auto => None,
        };
        let (_, column_width) =
            blitz_dom::used_multicol_columns(content_width, gap, column_count, column_width);
        let column_stride = column_width + gap;
        if column_stride <= 0.0 {
            return;
        }

        let is_rtl = self.style.clone_direction() == StyloDirection::Rtl;
        let content_left = layout.border.left + layout.padding.left;
        let content_right = content_left + content_width;

        // Find the last populated column from direct in-flow children. Bail out if a
        // direct child is a `column-span: all` spanner, which layout keeps single-column.
        let layout_children = self.node.layout_children.borrow();
        let Some(children) = layout_children.as_deref() else {
            return;
        };
        let mut max_column: Option<usize> = None;
        for &child_id in children {
            let Some(child) = self.context.dom.get_node(child_id) else {
                continue;
            };
            if let Some(child_style) = child.primary_styles() {
                if child_style.get_column().column_span == ColumnSpan::All {
                    return;
                }
                if child_style.get_box().display.is_none()
                    || matches!(
                        child_style.get_box().position,
                        Position::Absolute | Position::Fixed
                    )
                {
                    continue;
                }
            }
            let child_layout = child.final_layout();
            let offset = if is_rtl {
                content_right
                    - (child_layout.location.x
                        + child_layout.size.width
                        + child_layout.margin.right)
            } else {
                child_layout.location.x - child_layout.margin.left - content_left
            };
            let col = (offset / column_stride).round().max(0.0) as usize;
            max_column = Some(max_column.map_or(col, |m| m.max(col)));
        }

        let Some(rule_count) = max_column.filter(|&c| c > 0) else {
            return;
        };

        // CSS Multicol interprets `column-rule-style` in the collapsing border model:
        // `inset` is drawn like `ridge` and `outset` like `groove`.
        let mapped_style = match rule_style {
            BorderStyle::Inset => BorderStyle::Ridge,
            BorderStyle::Outset => BorderStyle::Groove,
            other => other,
        };
        let none = BorderSide {
            style: BorderStyle::None,
            color: Color::TRANSPARENT,
        };
        let sides = [
            none,
            none,
            none,
            BorderSide {
                style: mapped_style,
                color,
            },
        ];

        let y0 = (layout.border.top + layout.padding.top) as f64 * self.scale;
        let y1 = y0 + content_height as f64 * self.scale;
        let half_width = rule_width / 2.0;

        for i in 0..rule_count {
            let center_css = if is_rtl {
                content_right as f64
                    - (i as f64 * column_stride as f64 + column_width as f64 + gap as f64 / 2.0)
            } else {
                content_left as f64
                    + i as f64 * column_stride as f64
                    + column_width as f64
                    + gap as f64 / 2.0
            };
            let x = center_css * self.scale;
            let frame = CssBox::new(
                Rect::new(x - half_width, y0, x + half_width, y1),
                Insets::new(rule_width, 0.0, 0.0, 0.0),
                Insets::ZERO,
                NonUniformRoundedRectRadii::default(),
            );
            self.draw_border_frame(scene, &frame, sides);
        }
    }
}
