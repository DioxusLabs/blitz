//! The quirks-mode rules for the root and the body of a quirks-mode document.
//!
//! In quirks mode the `html` element fills the viewport and the `body` element fills the
//! `html` element (the quirks standard, §3.6 and §3.7). The numbers below are the ones
//! Chrome gives for the same page, measured at a 600 by 220 viewport.

use blitz_dom::{DocumentConfig, QuirksMode};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

/// The viewport Chrome was measured at.
const VIEWPORT_WIDTH: u32 = 600;
const VIEWPORT_HEIGHT: u32 = 220;

/// The page: a wrapping flex body, whose second row moves down when the body is taller
/// than its content.
const PAGE: &str = r#"<style>
        body { margin: 10px; display: flex; gap: 14px; flex-wrap: wrap; }
        div { width: 110px; height: 70px; border: 2px solid #333; }
    </style>
    <body>
        <div></div><div></div><div></div><div></div><div></div><div></div>
    </body>"#;

/// The page, laid out at the viewport above.
fn document(quirks_mode: QuirksMode) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        PAGE,
        DocumentConfig {
            viewport: Some(Viewport::new(
                VIEWPORT_WIDTH,
                VIEWPORT_HEIGHT,
                1.0,
                ColorScheme::Light,
            )),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            quirks_mode: Some(quirks_mode),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

/// The size of the root element's box.
fn root_size(doc: &HtmlDocument) -> (f32, f32) {
    let size = doc
        .try_root_element()
        .expect("the document has a root element")
        .final_layout()
        .size;
    (size.width, size.height)
}

/// The size of the body element's box.
fn body_size(doc: &HtmlDocument) -> (f32, f32) {
    let id = doc
        .query_selector("body")
        .expect("the query runs")
        .expect("the document has a body");
    let size = doc
        .get_node(id)
        .expect("the body is a node")
        .final_layout()
        .size;
    (size.width, size.height)
}

#[test]
fn in_quirks_mode_the_root_element_fills_the_viewport() {
    let doc = document(QuirksMode::Quirks);
    assert_eq!(root_size(&doc), (600.0, 220.0));
}

#[test]
fn in_quirks_mode_the_body_fills_the_root_element() {
    let doc = document(QuirksMode::Quirks);
    // The body's margins (10px on each side) are its own, so its border box is the root
    // element's content box less them.
    assert_eq!(body_size(&doc), (580.0, 200.0));
}

#[test]
fn in_standards_mode_the_body_is_as_tall_as_its_content() {
    let doc = document(QuirksMode::NoQuirks);
    assert_eq!(body_size(&doc), (580.0, 162.0));
}

#[test]
fn a_body_taller_than_the_viewport_still_grows() {
    // The rules take the larger of the viewport's height and the height the box would have
    // anyway, so a document with more content than the viewport is as tall as its content.
    let page = "<style>body { margin: 8px } #tall { height: 400px }</style>\
               <body><div id=\"tall\"></div></body>";
    let mut doc = HtmlDocument::from_html(
        page,
        DocumentConfig {
            viewport: Some(Viewport::new(
                VIEWPORT_WIDTH,
                VIEWPORT_HEIGHT,
                1.0,
                ColorScheme::Light,
            )),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            quirks_mode: Some(QuirksMode::Quirks),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    assert_eq!(root_size(&doc), (600.0, 416.0));
    assert_eq!(body_size(&doc), (584.0, 400.0));
}
