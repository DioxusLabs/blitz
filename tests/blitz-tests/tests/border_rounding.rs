//! Borders snapped by Stylo to whole device pixels must keep all four edges when
//! layout is rounded, including sub-CSS-pixel borders (`0.5px` at scale 2) and
//! `1px` borders at fractional scales (`1.25`, `1.5`, `1.75`).

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};

#[test]
fn border_0_5px_at_scale_2_keeps_all_edges() {
    let mut harness = Harness::from_html_with(
        r#"<html><body style="margin:0;background:#fff">
            <div id="b0" style="position:absolute;left:8px;top:8px;width:60px;height:28px;box-sizing:border-box;border:0.5px solid #1f5fbf;background:#eef4ff"></div>
            <div id="b1" style="position:absolute;left:88.2px;top:8.2px;width:60px;height:28px;box-sizing:border-box;border:0.5px solid #1f5fbf;background:#eef4ff"></div>
            <div id="b2" style="position:absolute;left:168.4px;top:8.4px;width:60px;height:28px;box-sizing:border-box;border:0.5px solid #1f5fbf;background:#eef4ff"></div>
            <div id="b3" style="position:absolute;left:248.6px;top:8.6px;width:60px;height:28px;box-sizing:border-box;border:0.5px solid #1f5fbf;background:#eef4ff"></div>
            <div id="b4" style="position:absolute;left:328.8px;top:8.8px;width:60px;height:28px;box-sizing:border-box;border:0.5px solid #1f5fbf;background:#eef4ff"></div>
        </body></html>"#,
        HarnessOptions {
            width: 400,
            height: 60,
            scale: 2.0,
            ..Default::default()
        },
    );

    for id in ["#b0", "#b1", "#b2", "#b3", "#b4"] {
        let b = harness
            .base()
            .get_node(harness.node(id))
            .unwrap()
            .final_layout()
            .border;
        assert_eq!(
            (b.left, b.right, b.top, b.bottom),
            (0.5, 0.5, 0.5, 0.5),
            "{id} should keep 0.5px border on all sides"
        );
    }

    // Verify every box renders both left/right and top/bottom 1-device-pixel edges.
    let (w, h) = (800u32, 120u32);
    let rgba = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, w, h, 0, 0),
        w,
        h,
    );
    let is_border = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        rgba[i] < 100 && rgba[i + 2] > 150
    };
    let border_xs: Vec<u32> = (0..w).filter(|&x| is_border(x, 30)).collect();
    assert_eq!(
        border_xs,
        vec![16, 135, 176, 295, 337, 456, 497, 616, 658, 777]
    );
    for (col_x, expected_ys) in [
        (40, vec![16, 71]),
        (200, vec![16, 71]),
        (360, vec![17, 72]),
        (520, vec![17, 72]),
        (680, vec![18, 73]),
    ] {
        let border_ys: Vec<u32> = (0..h).filter(|&y| is_border(col_x, y)).collect();
        assert_eq!(border_ys, expected_ys, "vertical edges at x={col_x}");
    }
}

#[test]
fn border_1px_at_fractional_scales_keeps_all_edges() {
    for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
        let expected_device_px = (1.0 * scale).floor().max(1.0);
        let expected_css_px = expected_device_px / scale;
        for offset in [0.0f32, 0.2, 0.4, 0.6, 0.8] {
            let left = 168.0 + offset;
            let top = 24.0 + offset;
            let html = format!(
                r#"<div id="a" style="position:absolute;left:{left}px;top:{top}px;
                    width:60px;height:28px;box-sizing:border-box;border:1px solid #000"></div>"#
            );
            let harness = Harness::from_html_with(
                &html,
                HarnessOptions {
                    scale,
                    ..Default::default()
                },
            );
            let b = harness
                .base()
                .get_node(harness.node("#a"))
                .unwrap()
                .final_layout()
                .border;
            for (side, val) in [
                ("left", b.left),
                ("right", b.right),
                ("top", b.top),
                ("bottom", b.bottom),
            ] {
                assert!(
                    (val - expected_css_px).abs() < 1e-5,
                    "scale {scale} offset {offset} {side}: got {val}, expected {expected_css_px}"
                );
            }
        }
    }
}
