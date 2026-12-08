//! Painting the lines of laid-out text, as [`TTextLayout::lines`] reads them.

use anyrender::filters::{Filter, FilterEffect};
use anyrender::{AntiAliasing, PaintScene};
use blitz_dom::text::{Glyph, GlyphRun, TTextLayout, TextLine};
use blitz_dom::{BaseDocument, CopyStyleGetters, NodeId};
use kurbo::{Affine, Rect};
use peniko::{Fill, Mix};
use std::sync::Arc;

use super::{DrawTextContext, RunRecord, TextPaintOptions, font_embolden, paint_selection};
use crate::FONT_EMBOLDEN_ENABLED;
use crate::color::{Color, ToColorColor as _};
use crate::text_decorations::{
    DecorationRunGeometry, LineDecoration, ResolvedDecoration, WinAscentCache,
    flush_line_decorations, resolve_decoration_entry,
};

/// Paints an inline formatting context: its inline elements' backgrounds, the selection
/// highlight, and its text and decorations.
///
/// `transform` takes the content box's device pixels, moved down by the layout's block offset,
/// onto the scene.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_inline_layout(
    scene: &mut impl PaintScene,
    text_layout: &impl TTextLayout,
    doc: &BaseDocument,
    transform: Affine,
    options: TextPaintOptions,
    root: NodeId,
    selection: Option<(usize, usize)>,
    context: &mut DrawTextContext,
) {
    // Render inline element backgrounds (e.g. `<span style="background: ...">`)
    // behind the text and selection highlight.
    draw_inline_backgrounds(scene, text_layout.lines(), doc, transform, root);

    // Render text selection highlight (if any) using cached selection ranges
    if let Some((sel_start, sel_end)) = selection {
        paint_selection(scene, text_layout, transform, sel_start, sel_end);
    }

    // Render text
    stroke_text(
        scene,
        text_layout.lines(),
        doc,
        transform,
        options,
        root,
        context,
    );
}

/// Paints only the text of an inline formatting context, for a `background-clip: text` mask.
///
/// `transform` takes the content box's device pixels, moved down by the layout's block offset,
/// onto the scene.
pub(crate) fn paint_inline_text(
    scene: &mut impl PaintScene,
    text_layout: &impl TTextLayout,
    doc: &BaseDocument,
    transform: Affine,
    options: TextPaintOptions,
    root: NodeId,
    context: &mut DrawTextContext,
) {
    stroke_text(
        scene,
        text_layout.lines(),
        doc,
        transform,
        options,
        root,
        context,
    );
}

/// Draw the backgrounds of inline elements (e.g. `<span style="background: ...">`).
///
/// Each glyph run carries the node id of the innermost inline element it belongs to
/// (via its brush). We look up that node's `background-color` and, if non-transparent,
/// fill a rectangle covering the run's advance and its font's ascent/descent so that the
/// background sits behind the text.
///
/// The inline root's own background is painted separately (as a normal block box), so
/// runs belonging to the root are skipped to avoid drawing it twice.
fn draw_inline_backgrounds<'a, G>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = TextLine<impl Iterator<Item = GlyphRun<'a, G>>>>,
    doc: &BaseDocument,
    transform: Affine,
    inline_root_id: NodeId,
) {
    for line in lines {
        for glyph_run in line.runs {
            let node_id = glyph_run.node_id;
            if node_id == inline_root_id {
                continue;
            }

            let Some(styles) = doc.get_node(node_id).and_then(|node| node.primary_styles()) else {
                continue;
            };

            let current_color = styles.clone_color();
            let bg_color = styles
                .get_background()
                .background_color
                .resolve_to_absolute(&current_color)
                .as_srgb_color();
            if bg_color == Color::TRANSPARENT {
                continue;
            }

            let metrics = glyph_run.metrics;
            let x = glyph_run.offset as f64;
            let w = glyph_run.advance as f64;
            let baseline = glyph_run.baseline as f64;
            let y0 = baseline - metrics.ascent as f64;
            let y1 = baseline + metrics.descent as f64;
            let rect = Rect::new(x, y0, x + w, y1);

            scene.fill(
                Fill::NonZero,
                transform,
                bg_color,
                None,
                &rect,
                AntiAliasing::Enabled,
            );
        }
    }
}

/// Paints the text and decorations of `lines`, the lines of an inline formatting context, a
/// text input or a marker.
///
/// `transform` takes the lines' device pixels onto the scene.
pub(super) fn stroke_text<'a, G: Iterator<Item = Glyph> + Clone>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = TextLine<impl Iterator<Item = GlyphRun<'a, G>> + Clone>>,
    doc: &BaseDocument,
    transform: Affine,
    options: TextPaintOptions,
    inline_root_id: NodeId,
    context: &mut DrawTextContext,
) {
    let TextPaintOptions {
        scale,
        brush_override,
    } = options;
    let DrawTextContext {
        stack,
        path_scratch,
        deco_boxes,
        run_records,
        win_ascent_ratios,
    } = context;
    stack.clear();
    path_scratch.clear();
    deco_boxes.clear();
    run_records.clear();

    // Persistent stack mirroring the ancestor path (inline root -> current run's
    // node) as we walk the runs. The `text-decoration-*` properties are *not*
    // inherited; instead a decoration set on an ancestor is propagated to the
    // descendant text it wraps. Rather than re-resolving styles for the whole
    // ancestor chain on every run, we cache each node's resolved values here and,
    // for each run, only resolve styles for the nodes newly descended into (popping
    // as we ascend). `path_scratch` is a reusable buffer for the run's node path.
    for line in lines {
        // Decorations accumulated for this line, keyed by decorating box, so each box is
        // painted once (spanning all its runs) using its own font — matching Firefox, which
        // draws one decoration per box rather than one stepped segment per differently-sized
        // run. Clearing preserves the allocation for the next line and inline context.
        deco_boxes.clear();
        run_records.clear();
        let mut line_has_shadows = false;
        // The underline of the text an input method is composing on this line, spanning its runs.
        let mut composing: Option<LineDecoration> = None;

        // Pass 1: resolve styles for every glyph run on the line (recording the values
        // needed to paint it) and accumulate decorations. Painting is deferred so text
        // shadows can be drawn beneath *all* of the line's text and decorations.
        for glyph_run in line.runs.clone() {
            let font = glyph_run.font;
            let font_size = glyph_run.font_size;
            let metrics = glyph_run.metrics;

            let css_font_size = font_size as f64 / scale;

            // Reconcile the stack with this run's ancestor path. Build the path
            // (inline root -> run node), keep the shared prefix already on the stack,
            // pop the rest, and resolve styles only for the newly-descended nodes.
            path_scratch.clear();
            let mut walk_id = Some(glyph_run.node_id);
            while let Some(node_id) = walk_id {
                path_scratch.push(node_id);
                if node_id == inline_root_id {
                    break;
                }
                walk_id = doc.get_node(node_id).and_then(|node| node.parent);
            }
            path_scratch.reverse();

            let shared = stack
                .iter()
                .zip(path_scratch.iter())
                .take_while(|(entry, node_id)| entry.node_id == **node_id)
                .count();
            stack.truncate(shared);
            for &node_id in &path_scratch[shared..] {
                let entry = resolve_decoration_entry(doc, node_id, stack.last(), scale);
                stack.push(entry);
            }

            // The glyph colour and `text-shadow` come from the run's own node (the stack
            // top): both inherit, so the innermost inline element already carries the
            // right values. Shadows are not part of a `background-clip: text` mask, so
            // they are dropped when the brush is overridden.
            let (fill_color, shadows) = stack
                .last()
                .map(|e| (e.fill_color, e.text_shadows.clone()))
                .unwrap_or((Color::BLACK, None));
            let fill_color = brush_override.unwrap_or(fill_color);
            let shadows = shadows.filter(|_| brush_override.is_none());
            line_has_shadows |= shadows.is_some();
            run_records.push(RunRecord {
                fill_color,
                shadows,
            });

            // Accumulate this run's contribution to each decorating box on its ancestor
            // path. The decoration is drawn once per box after the whole line has been
            // walked (see `flush_line_decorations`), so mixed font sizes within a box
            // produce a single straight line rather than one stepped segment per run.
            let geometry = DecorationRunGeometry {
                baseline: glyph_run.baseline,
                ascent: metrics.ascent,
                descent: metrics.descent,
                underline_offset: metrics.underline_offset,
                underline_size: metrics.underline_size,
                strikethrough_size: metrics.strikethrough_size,
                font: font.clone(),
                font_size,
                css_font_size,
            };
            let run_node_id = glyph_run.node_id;
            let run_x0 = glyph_run.offset as f64;
            let run_x1 = run_x0 + glyph_run.advance as f64;

            for entry in stack.iter() {
                if entry.decoration.is_none() {
                    continue;
                }
                let idx = match deco_boxes.iter().position(|d| d.node_id == entry.node_id) {
                    Some(idx) => idx,
                    None => {
                        deco_boxes.push(LineDecoration {
                            node_id: entry.node_id,
                            deco: entry.decoration.clone().unwrap(),
                            min_x: f64::INFINITY,
                            max_x: f64::NEG_INFINITY,
                            own: None,
                            first: None,
                        });
                        deco_boxes.len() - 1
                    }
                };
                let acc = &mut deco_boxes[idx];
                acc.min_x = acc.min_x.min(run_x0);
                acc.max_x = acc.max_x.max(run_x1);
                if acc.first.is_none() {
                    acc.first = Some(geometry.clone());
                }
                // A run whose innermost node is the box itself is the box's own text, so
                // its font is the one Firefox positions and sizes the decoration with.
                if entry.node_id == run_node_id {
                    acc.own = Some(geometry.clone());
                }
            }

            // A text input's editor underlines the text an input method is composing.
            if glyph_run.composing {
                let acc = composing.get_or_insert_with(|| LineDecoration {
                    node_id: run_node_id,
                    deco: ResolvedDecoration::composition_underline(fill_color),
                    min_x: f64::INFINITY,
                    max_x: f64::NEG_INFINITY,
                    own: None,
                    first: None,
                });
                acc.min_x = acc.min_x.min(run_x0);
                acc.max_x = acc.max_x.max(run_x1);
                acc.first.get_or_insert(geometry);
            }
        }

        // Pass 2: text shadows, beneath all of the line's text and decorations.
        if line_has_shadows {
            draw_line_text_shadows(
                scene,
                &line,
                run_records,
                deco_boxes,
                win_ascent_ratios,
                transform,
                options,
                inline_root_id,
            );
        }

        // Pass 3: the glyphs themselves.
        for (glyph_run, record) in line.runs.clone().zip(run_records.iter()) {
            draw_glyph_run(scene, &glyph_run, record.fill_color, transform);
        }

        // Pass 4: decorations, on top of the glyphs.
        flush_line_decorations(
            scene,
            transform,
            options,
            deco_boxes,
            win_ascent_ratios,
            inline_root_id,
            line.baseline,
            None,
        );
        if let Some(composing) = composing {
            flush_line_decorations(
                scene,
                transform,
                options,
                std::slice::from_ref(&composing),
                win_ascent_ratios,
                inline_root_id,
                line.baseline,
                None,
            );
        }
    }
}

/// Draw a glyph run's glyphs in a single colour.
fn draw_glyph_run(
    scene: &mut impl PaintScene,
    glyph_run: &GlyphRun<'_, impl Iterator<Item = Glyph> + Clone>,
    color: Color,
    transform: Affine,
) {
    let font_size = glyph_run.font_size;
    // Zero-size text is invisible, but hinting can give its glyphs ink. Fully
    // transparent text is skipped too: backends draw color (emoji) glyphs opaque.
    if font_size <= 0.0 || color.components[3] <= 0.0 {
        return;
    }
    let glyph_xform = glyph_run
        .skew
        .map(|angle| Affine::skew(-angle.to_radians().tan() as f64, 0.0));

    let embolden = if FONT_EMBOLDEN_ENABLED {
        font_embolden(font_size as f64, color, transform)
    } else {
        kurbo::Vec2::default()
    };

    let normalized_coords: &[i16] = bytemuck::cast_slice(glyph_run.normalized_coords);
    scene.draw_glyphs(
        glyph_run.font,
        font_size,
        !FONT_EMBOLDEN_ENABLED,
        normalized_coords,
        embolden,
        Fill::NonZero,
        &anyrender::Paint::from(color),
        1.0,
        transform,
        glyph_xform,
        glyph_run.glyphs.clone().map(|glyph| anyrender::Glyph {
            id: glyph.id,
            x: glyph.x,
            y: glyph.y,
        }),
        AntiAliasing::Enabled,
    );
}

/// The layout-space box covered by a glyph run: its advance horizontally and the font's
/// ascent/descent vertically.
fn glyph_run_rect<G>(glyph_run: &GlyphRun<'_, G>) -> Rect {
    let metrics = glyph_run.metrics;
    let x0 = glyph_run.offset as f64;
    let x1 = x0 + glyph_run.advance as f64;
    let baseline = glyph_run.baseline as f64;
    let y0 = baseline - metrics.ascent as f64;
    let y1 = baseline + metrics.descent as f64;
    Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
}

/// Paint the `text-shadow`s of one line.
///
/// Like Blink and Gecko, a shadow is painted by drawing the text again, offset and in the
/// shadow colour, beneath the real text; the shadows in a list are drawn last-to-first so
/// the first one ends up on top. An unblurred shadow is just an extra glyph draw. A
/// blurred one needs a blur filter layer, which is the expensive part, so consecutive runs
/// that share the same `text-shadow` list (by `Arc` identity: a paragraph's runs normally
/// all inherit one list) are batched into a single layer per shadow.
#[allow(clippy::too_many_arguments)]
fn draw_line_text_shadows<'a>(
    scene: &mut impl PaintScene,
    line: &TextLine<
        impl Iterator<Item = GlyphRun<'a, impl Iterator<Item = Glyph> + Clone>> + Clone,
    >,
    run_records: &[RunRecord],
    deco_boxes: &[LineDecoration],
    win_ascent_ratios: &mut WinAscentCache,
    transform: Affine,
    options: TextPaintOptions,
    inline_root_id: NodeId,
) {
    let line_baseline = line.baseline;
    let line_height = (line.block_max - line.block_min) as f64;

    let mut start = 0;
    while start < run_records.len() {
        let Some(shadow_list) = &run_records[start].shadows else {
            start += 1;
            continue;
        };

        // The batch: this run plus following runs with the same shadow list.
        let end = start
            + run_records[start..]
                .iter()
                .take_while(|record| {
                    record
                        .shadows
                        .as_ref()
                        .is_some_and(|list| Arc::ptr_eq(list, shadow_list))
                })
                .count();
        let batch = || line.runs.clone().skip(start).take(end - start);

        let glyph_bounds = batch()
            .map(|run| glyph_run_rect(&run))
            .reduce(|a, b| a.union(b))
            .unwrap_or(Rect::ZERO);
        // Decorations drawn under these runs are shadowed with them, clipped to the runs'
        // horizontal extent. The vertical extent is generous to cover any decoration style.
        let has_decorations = deco_boxes
            .iter()
            .any(|acc| acc.max_x > glyph_bounds.x0 && acc.min_x < glyph_bounds.x1);
        let deco_clip = Rect::new(
            glyph_bounds.x0,
            line.block_min as f64 - line_height,
            glyph_bounds.x1,
            line.block_max as f64 + line_height,
        );
        let batch_bounds = if has_decorations {
            glyph_bounds.union(deco_clip)
        } else {
            glyph_bounds
        };

        for shadow in shadow_list.iter().rev() {
            if shadow.color.components[3] <= 0.0 {
                continue;
            }
            if shadow.is_blurred() {
                let filter = Arc::new(Filter::single(
                    FilterEffect::blur(shadow.std_dev as f32),
                    batch_bounds + shadow.offset,
                ));
                // Layer clip: the shadowed content's bounds, offset, plus room for the blur.
                let margin = 3.0 * shadow.std_dev;
                let clip = (batch_bounds + shadow.offset).inflate(margin, margin);
                scene.push_layer(
                    Fill::NonZero,
                    Mix::Normal,
                    1.0,
                    transform,
                    &clip,
                    Some(filter),
                    None,
                );
            }

            let shadow_transform = transform * Affine::translate(shadow.offset);
            for run in batch() {
                draw_glyph_run(scene, &run, shadow.color, shadow_transform);
            }
            if has_decorations {
                flush_line_decorations(
                    scene,
                    transform,
                    options,
                    deco_boxes,
                    win_ascent_ratios,
                    inline_root_id,
                    line_baseline,
                    Some((shadow, deco_clip)),
                );
            }

            if shadow.is_blurred() {
                scene.pop_layer();
            }
        }

        start = end;
    }
}
