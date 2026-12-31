//! SVG `<text>` selects its fonts from the document's `FontContext`, like HTML text.

use blitz_dom::{DocumentConfig, build_single_font_ctx};
use blitz_html::{HtmlDocument, HtmlProvider};
use std::sync::Arc;

const FONT: &[u8] = include_bytes!("../../../examples/todomvc/assets/DejaVuSans.woff2");

fn text_width(group: &usvg::Group) -> Option<f32> {
    group.children().iter().find_map(|node| match node {
        usvg::Node::Group(group) => text_width(group),
        usvg::Node::Text(text) => Some(text.bounding_box().width()),
        _ => None,
    })
}

#[test]
fn svg_text_uses_the_document_fonts() {
    let mut doc = HtmlDocument::from_html(
        r#"<html><body style="margin: 0">
            <span id="html" style="display: inline-block; font: 100px monospace">mmmm</span>
            <svg id="svg" width="1000" height="200">
                <text y="100" font-family="monospace" font-size="100">mmmm</text>
            </svg>
        </body></html>"#,
        DocumentConfig {
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            font_ctx: Some(build_single_font_ctx(FONT)),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let html_id = doc.query_selector("#html").unwrap().unwrap();
    let html_width = doc.get_node(html_id).unwrap().final_layout().size.width;
    let svg_id = doc.query_selector("#svg").unwrap().unwrap();
    let tree = doc
        .get_node(svg_id)
        .unwrap()
        .element_data()
        .unwrap()
        .svg_data()
        .unwrap();
    let svg_width = text_width(tree.root()).expect("SVG text should be rendered");

    assert!(html_width > 0.0);
    assert!(
        (svg_width - html_width).abs() < 1.0,
        "SVG text is {svg_width}px wide, HTML text {html_width}px"
    );
}
