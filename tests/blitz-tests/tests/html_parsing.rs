use std::sync::Arc;

use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};

fn config() -> DocumentConfig {
    DocumentConfig {
        viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
        html_parser_provider: Some(Arc::new(HtmlProvider) as _),
        ..Default::default()
    }
}

const XHTML_DOCTYPE: &str = r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd">"#;

fn p_width_and_body_height(head: &str, body: &str) -> (f32, f32) {
    let html = format!(
        r#"{XHTML_DOCTYPE}
<html xmlns="https://www.w3.org/1999/xhtml" lang="en">
<head>{head}<title>Mail</title><style type="text/css">#p {{ width: 123px; margin: 0; height: 20px }}</style></head>
<body style="margin:0">{body}</body>
</html>"#
    );
    let mut doc = HtmlDocument::from_html(&html, config());
    doc.resolve_at_time_origin();
    let layout = |sel: &str| {
        let id = doc.query_selector(sel).unwrap().expect(sel);
        doc.get_node(id).unwrap().final_layout()
    };
    (layout("#p").size.width, layout("body").size.height)
}

#[test]
fn from_html_parses_xhtml_doctype_with_https_namespace_as_html() {
    let (width, height) = p_width_and_body_height("", r#"<p id="p"></p>"#);
    assert_eq!((width, height), (123.0, 20.0));
}

#[test]
fn from_html_parses_non_well_formed_html_with_xhtml_doctype_as_html() {
    let (width, height) = p_width_and_body_height(
        r#"<meta charset="utf-8">"#,
        r#"<p id="p">a&nbsp;b<br>c</p>"#,
    );
    assert_eq!((width, height), (123.0, 20.0));
}

#[test]
fn from_html_parses_xml_prolog_as_html() {
    let html = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><meta charset="utf-8"><style>#p { width: 123px; margin: 0; height: 20px }</style></head>
<body style="margin:0"><p id="p">a&nbsp;b<br>c</p></body>
</html>"#;
    let mut doc = HtmlDocument::from_html(html, config());
    doc.resolve_at_time_origin();
    let p_id = doc.query_selector("#p").unwrap().expect("#p");
    let body_id = doc.query_selector("body").unwrap().expect("body");
    assert_eq!(doc.get_node(p_id).unwrap().final_layout().size.width, 123.0);
    assert_eq!(
        doc.get_node(body_id).unwrap().final_layout().size.height,
        20.0
    );
}

#[test]
fn from_markup_sniffs_xhtml_and_html() {
    // Self-closing <div /> in XML does not swallow the following sibling.
    let xhtml = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><div id="a"/><div id="b"/></body></html>"#;
    let doc = HtmlDocument::from_markup(xhtml, config());
    let a = doc.query_selector("#a").unwrap().expect("#a");
    let b = doc.query_selector("#b").unwrap().expect("#b");
    assert_eq!(
        doc.get_node(b).unwrap().parent,
        doc.get_node(a).unwrap().parent
    );

    // Without XML markers, from_markup parses as HTML (where <div/> does not self-close).
    let html = r#"<html><body><div id="a"/><div id="b"/></body></html>"#;
    let doc = HtmlDocument::from_markup(html, config());
    let a = doc.query_selector("#a").unwrap().expect("#a");
    let b = doc.query_selector("#b").unwrap().expect("#b");
    assert_eq!(doc.get_node(b).unwrap().parent, Some(a));
}
