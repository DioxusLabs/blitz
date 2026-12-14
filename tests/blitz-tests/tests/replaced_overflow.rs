//! A replaced element is never a scroll container: `overflow: hidden`, which the UA stylesheet
//! gives every inner `<svg>`, clips it as `clip` does, so as a flex item it keeps its automatic
//! minimum size rather than shrinking to zero beside content that wants the room.

use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

fn width(html: &str, selector: &str) -> f32 {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve(0.0);
    let id = doc.query_selector(selector).unwrap().unwrap();
    doc.get_node(id).unwrap().final_layout().size.width
}

#[test]
fn inline_svg_keeps_its_width_beside_text_that_wraps() {
    let html = r#"<div style="display:flex;width:120px">
        <svg id="icon" width="16" height="16"></svg>
        <span>Text long enough to wrap onto several lines of this narrow row</span>
    </div>"#;
    assert_eq!(width(html, "#icon"), 16.0);
}

#[test]
fn replaced_element_with_overflow_hidden_keeps_its_width() {
    let html = r#"<div style="display:flex;width:120px">
        <canvas id="picture" width="16" height="16" style="overflow:hidden"></canvas>
        <span>Text long enough to wrap onto several lines of this narrow row</span>
    </div>"#;
    assert_eq!(width(html, "#picture"), 16.0);
}
