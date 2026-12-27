use std::sync::Arc;

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::{ImageData, RasterImageData, SpecialElementData};
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};

fn paint_raster_image(style: &str, scale: f32) -> Vec<u8> {
    let mut harness = Harness::from_html_with(
        &format!(
            r#"<body style="margin:0;background:white">
                <img id="image" style="display:block;background:red;{style}">
            </body>"#
        ),
        HarnessOptions {
            width: 32,
            height: 32,
            scale,
            ..Default::default()
        },
    );
    let image = harness.node("#image");
    harness
        .base_mut()
        .get_node_mut(image)
        .unwrap()
        .element_data_mut()
        .unwrap()
        .special_data = SpecialElementData::Image(Box::new(ImageData::Raster(
        RasterImageData::new(1, 1, Arc::new(vec![0, 0, 255, 255])),
    )));

    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, 32, 32, 0, 0),
        32,
        32,
    )
}

#[test]
fn raster_image_fills_content_box_at_fractional_scale() {
    let pixels = paint_raster_image("width:20.8px;height:20.8px", 1.25);
    for y in 0..26 {
        for x in 0..26 {
            let i = (y * 32 + x) * 4;
            assert_eq!(&pixels[i..i + 4], &[0, 0, 255, 255], "pixel ({x}, {y})");
        }
    }
}

#[test]
fn raster_image_does_not_paint_when_snapped_insets_exceed_the_box() {
    let pixels = paint_raster_image(
        "width:0;height:12px;border:.5px solid transparent;padding:0 .07px 0 .25px",
        2.0,
    );
    assert!(
        !pixels
            .chunks_exact(4)
            .any(|pixel| pixel == [0, 0, 255, 255])
    );
}

#[test]
fn object_fit_none_paints_the_natural_size_in_css_pixels() {
    let pixels = paint_raster_image("width:8px;height:8px;object-fit:none", 2.0);
    let blue = pixels
        .chunks_exact(4)
        .filter(|pixel| *pixel == [0, 0, 255, 255])
        .count();
    assert_eq!(blue, 4);
}
