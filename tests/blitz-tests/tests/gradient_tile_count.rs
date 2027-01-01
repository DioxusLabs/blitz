//! A tiled gradient background with more than 500 tiles still paints.
use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

#[test]
fn a_dot_grid_of_many_tiles_paints() {
    // 640x480 in 16px tiles: 1,200 tiles, each a black dot on a white box.
    let (width, height) = (640, 480);
    let html = "<html><body style='margin:0'><div style='width:640px;height:480px;background-color:white;\
        background-image:radial-gradient(circle, black 3px, transparent 4px);background-size:16px 16px'>\
        </div></body></html>";
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(width, height, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    let pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, doc.as_mut(), 1.0, width, height, 0, 0),
        width,
        height,
    );
    let at = |x: u32, y: u32| {
        let i = ((y * width + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    // A dot's centre, in the first tile and in the last.
    assert_eq!(at(8, 8), [0, 0, 0]);
    assert_eq!(at(632, 472), [0, 0, 0]);
    // Between dots.
    assert_eq!(at(0, 0), [255, 255, 255]);
}
