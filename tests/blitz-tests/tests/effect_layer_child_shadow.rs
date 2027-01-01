//! A faded parent keeps what its children draw outside it: a child's box-shadow, and a positioned child.
use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

#[test]
fn a_faded_parent_keeps_its_childrens_overflow() {
    let (width, height) = (200, 120);
    // The card fills its faded parent; its shadow falls 12px below and right of it. The positioned square starts
    // 10px left of its faded parent.
    let html = "<html><body style='margin:0;background:white'>\
        <div style='position:absolute;left:10px;top:10px;opacity:.5'>\
          <div style='width:60px;height:40px;background:white;box-shadow:12px 12px 0 black'></div></div>\
        <div style='position:absolute;left:120px;top:10px;width:40px;height:40px;opacity:.5'>\
          <div style='position:absolute;left:-10px;top:0;width:20px;height:20px;background:black'></div></div>\
        </body></html>";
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
    let at = |x: u32, y: u32| pixels[((y * width + x) * 4) as usize];
    // Half-faded black is about 128: the shadow below the card, and the square left of its parent.
    assert!(
        at(40, 58).abs_diff(128) <= 2,
        "child shadow: {}",
        at(40, 58)
    );
    assert!(
        at(115, 15).abs_diff(128) <= 2,
        "positioned child: {}",
        at(115, 15)
    );
}
