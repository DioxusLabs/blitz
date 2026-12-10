//! Layout rounding must snap to device pixels rather than CSS pixels. At
//! fractional scale factors (such as Android's 2.5x, 2.625x and 2.75x), Stylo
//! snaps `1px` borders to whole device pixels (e.g. ~0.733 CSS px = 2 device
//! px), which CSS-pixel rounding previously collapsed to 0 on the bottom edge.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

#[test]
fn fractional_hidpi_borders_stay_uniform_and_crisp() {
    let html = r#"<!doctype html>
    <html><body style="margin:0; padding:30px 0 0 0; background:#fff;">
      <div id="bar" style="padding:6px; background:#f9f9f9; border-bottom:1px solid #888;">
        <div id="box" style="height:20px; padding:8px 6px; border:1px solid #000; background:#fff;"></div>
      </div>
    </body></html>"#;

    for &scale in &[1.0f32, 1.25, 1.5, 2.0, 2.5, 2.625, 2.75, 3.0, 3.5] {
        let css_w = 200u32;
        let css_h = 120u32;
        let phys_w = (css_w as f32 * scale).round() as u32;
        let phys_h = (css_h as f32 * scale).round() as u32;

        let mut doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                viewport: Some(Viewport::new(phys_w, phys_h, scale, ColorScheme::Light)),
                html_parser_provider: Some(Arc::new(HtmlProvider) as _),
                ..Default::default()
            },
        );
        doc.resolve_at_time_origin();

        let bar_id = doc.query_selector("#bar").unwrap().unwrap();
        let bar_border = doc.get_node(bar_id).unwrap().final_layout().border;
        let expected_px = (scale.floor()).max(1.0);
        assert!(
            (bar_border.bottom * scale - expected_px).abs() < 1e-3,
            "scale={scale}: bar bottom border={} CSS px ({} dev px), expected {expected_px} dev px",
            bar_border.bottom,
            bar_border.bottom * scale,
        );

        let box_id = doc.query_selector("#box").unwrap().unwrap();
        let box_layout = *doc.get_node(box_id).unwrap().final_layout();
        let b = box_layout.border;
        assert_eq!(
            b.top, b.bottom,
            "scale={scale}: top != bottom border ({b:?})"
        );
        assert_eq!(b.top, b.left, "scale={scale}: top != left border ({b:?})");
        assert_eq!(b.top, b.right, "scale={scale}: top != right border ({b:?})");
        assert!(
            (b.top * scale - expected_px).abs() < 1e-3,
            "scale={scale}: box border={} CSS px ({} dev px), expected {expected_px} dev px",
            b.top,
            b.top * scale,
        );

        // Verify the rendered top and bottom borders have the same thickness in device pixels.
        let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
            |scene| paint_scene(scene, &mut doc, scale as f64, phys_w, phys_h, 0, 0),
            phys_w,
            phys_h,
        );
        let x = phys_w / 2;
        let black_rows: Vec<u32> = (0..phys_h)
            .filter(|&y| {
                let idx = ((y * phys_w + x) * 4) as usize;
                buffer[idx] == 0 && buffer[idx + 1] == 0 && buffer[idx + 2] == 0
            })
            .collect();
        let expected_count = expected_px as usize;
        assert_eq!(
            black_rows.len(),
            expected_count * 2,
            "scale={scale}: expected {expected_count} top + {expected_count} bottom crisp black border rows, got {black_rows:?}",
        );
    }
}

#[test]
fn adjacent_boxes_have_no_gap_or_overlap_at_fractional_scale() {
    let html = r#"<!doctype html>
    <html><body style="margin:0;">
      <div id="a" style="height:10.3px;"></div>
      <div id="b" style="height:10.3px;"></div>
    </body></html>"#;

    for &scale in &[1.25f32, 1.5, 2.625, 2.75] {
        let mut doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                viewport: Some(Viewport::new(400, 400, scale, ColorScheme::Light)),
                html_parser_provider: Some(Arc::new(HtmlProvider) as _),
                ..Default::default()
            },
        );
        doc.resolve_at_time_origin();

        let a = *doc
            .get_node(doc.query_selector("#a").unwrap().unwrap())
            .unwrap()
            .final_layout();
        let b = *doc
            .get_node(doc.query_selector("#b").unwrap().unwrap())
            .unwrap()
            .final_layout();

        let a_bottom_px = (a.location.y + a.size.height) * scale;
        let b_top_px = b.location.y * scale;
        assert!(
            (a_bottom_px - b_top_px).abs() < 1e-3,
            "scale={scale}: gap/overlap between adjacent boxes: a_bottom={a_bottom_px}px, b_top={b_top_px}px",
        );
    }
}
