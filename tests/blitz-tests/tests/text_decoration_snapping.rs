//! Axis-aligned `solid` and `double` text-decoration lines must snap their
//! vertical edges to device pixel rows so 1px lines render crisply instead of
//! straddling two rows with anti-aliased blur.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};

fn render_html(html: &str, width: u32, height: u32, scale: f32) -> (Vec<u8>, u32, u32) {
    let mut harness = Harness::from_html_with(
        html,
        HarnessOptions {
            width,
            height,
            scale,
            ..Default::default()
        },
    );
    let device_w = (width as f32 * scale).round() as u32;
    let device_h = (height as f32 * scale).round() as u32;
    let rgba = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| {
            paint_scene(
                scene,
                &mut harness.base_mut(),
                1.0,
                device_w,
                device_h,
                0,
                0,
            )
        },
        device_w,
        device_h,
    );
    (rgba, device_w, device_h)
}

/// Inspect a vertical column `x` and return `(solid_black_rows, gray_antialiased_rows)`.
fn classify_column(rgba: &[u8], w: u32, h: u32, x: u32) -> (Vec<u32>, Vec<(u32, u8)>) {
    let mut black = Vec::new();
    let mut gray = Vec::new();
    for y in 0..h {
        let i = ((y * w + x) * 4) as usize;
        let r = rgba[i];
        if r == 0 {
            black.push(y);
        } else if r < 255 {
            gray.push((y, r));
        }
    }
    (black, gray)
}

#[test]
fn solid_text_decorations_snap_to_device_pixels() {
    let html = r#"<html><body style="margin:0;background:#fff;font:20px/40px sans-serif">
        <div style="color:transparent;text-decoration:underline solid #000 1px;text-underline-offset:2.3px">MMMMMMMM</div>
        <div style="color:transparent;text-decoration:overline solid #000 1px">MMMMMMMM</div>
        <div style="color:transparent;text-decoration:line-through solid #000 1px">MMMMMMMM</div>
    </body></html>"#;

    let (rgba, w, h) = render_html(html, 200, 120, 1.0);
    let (black, gray) = classify_column(&rgba, w, h, 40);
    assert_eq!(
        gray,
        Vec::new(),
        "solid 1px text decorations should not blur across adjacent rows"
    );
    assert_eq!(
        black.len(),
        3,
        "expected 3 crisp 1px lines (underline, overline, line-through), got rows {black:?}"
    );
}

#[test]
fn double_text_decoration_snaps_at_fractional_scale() {
    let html = r#"<html><body style="margin:0;background:#fff;font:20px/40px sans-serif">
        <div style="color:transparent;text-decoration:underline double #000 1px;text-underline-offset:2.3px">MMMMMMMM</div>
    </body></html>"#;

    for scale in [1.0f32, 1.25, 1.5] {
        let (rgba, w, h) = render_html(html, 200, 60, scale);
        let (black, gray) = classify_column(&rgba, w, h, (40.0 * scale) as u32);
        assert_eq!(
            gray,
            Vec::new(),
            "scale {scale}: double 1px underline should not blur across adjacent rows"
        );
        assert_eq!(
            black.len(),
            2,
            "scale {scale}: expected 2 crisp 1px rows for double underline, got {black:?}"
        );
        assert!(
            black[1] - black[0] >= 2,
            "scale {scale}: double underline lines should have at least a 1px gap, got {black:?}"
        );
    }
}

#[test]
fn rotated_text_decoration_still_paints() {
    let html = r#"<html><body style="margin:0;background:#fff;font:20px/40px sans-serif">
        <div style="margin:30px;transform:rotate(15deg);color:transparent;text-decoration:underline solid #000 2px">MMMMMMMM</div>
    </body></html>"#;

    let (rgba, _w, _h) = render_html(html, 200, 120, 1.0);
    let non_white = rgba.chunks_exact(4).filter(|px| px[0] < 250).count();
    assert!(
        non_white > 50,
        "rotated solid text decoration should still paint via stroke fallback (got {non_white} pixels)"
    );
}
