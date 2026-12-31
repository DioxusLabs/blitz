//! `blitz_paint::paint_scene` reads the layout scale from `doc.viewport().scale_f64()`
//! and applies its `zoom` argument as a visual root transform so text, boxes and clips
//! scale together without re-running layout.

use anyrender::{GlyphPixelSnap, Scene, recording::RenderCommand, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};

fn dark_pixel_bbox(rgba: &[u8], width: u32, height: u32) -> (u32, u32, u32, u32) {
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0;
    let mut max_y = 0;
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let [r, g, b, a] = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
            // Text is black on a white background; the box border is pure red.
            if a > 0 && r < 128 && g < 128 && b < 128 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    assert!(
        min_x <= max_x && min_y <= max_y,
        "expected dark text pixels"
    );
    (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1)
}

#[test]
fn zoom_scales_text_with_boxes() {
    let html = r#"<html><body style="margin:0;background:white">
        <p style="margin:0;width:160px;border:2px solid red;font:16px sans-serif;color:black">Hello world, hello world, hello world</p>
    </body></html>"#;
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(200, 100, 1.0, ColorScheme::Light)),
            ..Default::default()
        },
    )
    .into_inner();
    doc.resolve_at_time_origin();

    let buf_1x = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, 200, 100, 0, 0),
        200,
        100,
    );
    let buf_2x = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 2.0, 400, 200, 0, 0),
        400,
        200,
    );
    let buf_half = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 0.5, 100, 50, 0, 0),
        100,
        50,
    );

    let (_, _, w1, h1) = dark_pixel_bbox(&buf_1x, 200, 100);
    let (_, _, w2, h2) = dark_pixel_bbox(&buf_2x, 400, 200);
    let (_, _, wh, hh) = dark_pixel_bbox(&buf_half, 100, 50);

    assert!(
        (w2 as i32 - (w1 * 2) as i32).abs() <= 4 && (h2 as i32 - (h1 * 2) as i32).abs() <= 4,
        "2x zoom text bbox ({w2}x{h2}) should be ~2x the 1x bbox ({w1}x{h1})"
    );
    assert!(
        (wh as i32 - (w1 / 2) as i32).abs() <= 4 && (hh as i32 - (h1 / 2) as i32).abs() <= 4,
        "0.5x zoom text bbox ({wh}x{hh}) should be ~0.5x the 1x bbox ({w1}x{h1})"
    );
}

#[test]
fn paint_scene_uses_viewport_scale_and_disables_hinting_when_zoomed() {
    let html = r#"<html><body style="margin:0;background:white">
        <p style="margin:0;font:16px sans-serif;color:black">Hello</p>
    </body></html>"#;
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 200, 2.0, ColorScheme::Light)),
            ..Default::default()
        },
    )
    .into_inner();
    doc.resolve_at_time_origin();

    let mut scene_1x = Scene::new();
    paint_scene(&mut scene_1x, &mut doc, 1.0, 400, 200, 0, 0);
    let glyph_cmd_1x = scene_1x
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            RenderCommand::GlyphRun(g) => Some(g),
            _ => None,
        })
        .expect("expected GlyphRun command at zoom 1.0");
    let coeffs_1x = glyph_cmd_1x.transform.as_coeffs();
    assert_eq!(
        (coeffs_1x[0], coeffs_1x[1], coeffs_1x[2], coeffs_1x[3]),
        (1.0, 0.0, 0.0, 1.0),
        "zoom 1.0 must not add a scale transform"
    );
    assert_ne!(
        glyph_cmd_1x.pixel_snap,
        GlyphPixelSnap::None,
        "zoom 1.0 should keep pixel snapping / hinting enabled"
    );
    assert!(
        (glyph_cmd_1x.font_size - 32.0).abs() < 0.01,
        "viewport scale 2.0 should paint 16px text at 32px layout size, got {}",
        glyph_cmd_1x.font_size
    );

    let mut scene_zoomed = Scene::new();
    paint_scene(&mut scene_zoomed, &mut doc, 1.5, 600, 300, 0, 0);
    let glyph_cmd_zoomed = scene_zoomed
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            RenderCommand::GlyphRun(g) => Some(g),
            _ => None,
        })
        .expect("expected GlyphRun command at zoom 1.5");
    let coeffs_zoomed = glyph_cmd_zoomed.transform.as_coeffs();
    assert_eq!(
        (coeffs_zoomed[0], coeffs_zoomed[3]),
        (1.5, 1.5),
        "zoom 1.5 should apply a 1.5x scale transform"
    );
    assert_eq!(
        glyph_cmd_zoomed.pixel_snap,
        GlyphPixelSnap::None,
        "zoom != 1.0 must disable hinting and baseline snapping"
    );
}
