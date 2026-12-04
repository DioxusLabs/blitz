use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_dom::node::{ImageData, RasterImageData, SpecialElementData};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

#[test]
fn scaled_img_clamps_to_its_own_edges() {
    let mut doc = HtmlDocument::from_html(
        "<!doctype html><body style='margin:0'><img style='width:16px;height:16px'>",
        DocumentConfig {
            viewport: Some(Viewport::new(16, 16, 1.0, ColorScheme::Light)),
            ..Default::default()
        },
    );
    let id = doc.query_selector("img").unwrap().unwrap();
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let blue = [0, 0, 255, 255];
    let yellow = [255, 255, 0, 255];
    let pixels = Arc::new([red, green, blue, yellow].concat());
    let image = ImageData::Raster(RasterImageData::new(2, 2, pixels));
    doc.get_node_mut(id)
        .unwrap()
        .element_data_mut()
        .unwrap()
        .special_data = SpecialElementData::Image(Box::new(image));

    doc.resolve(0.0);
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, doc.as_mut(), 1.0, 16, 16, 0, 0),
        16,
        16,
    );

    for (x, y, expected) in [(0, 0, red), (15, 0, green), (0, 15, blue), (15, 15, yellow)] {
        let offset = (y * 16 + x) * 4;
        assert_eq!(&buffer[offset..offset + 4], &expected, "pixel ({x}, {y})");
    }
}
