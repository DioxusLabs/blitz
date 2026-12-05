use std::sync::Arc;

use blitz_dom::{DocumentConfig, qual_name};
use blitz_html::{HtmlDocument, HtmlProvider};

#[test]
fn detached_attribute_before_insertion_resolves_with_descendant_selector() {
    let mut doc = HtmlDocument::from_html(
        r#"<!doctype html><html><head>
<style>.page-header h1 { margin: 0 0 8px; }</style>
</head><body></body></html>"#,
        DocumentConfig {
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            ..Default::default()
        },
    );

    let body_id = doc.query_selector("body").unwrap().unwrap();
    let mut mutator = doc.mutate();

    let header = mutator.create_element(qual_name!("header", html), Vec::new());
    mutator.set_attribute(header, qual_name!("class"), "page-header");

    let h1 = mutator.create_element(qual_name!("h1", html), Vec::new());
    let text = mutator.create_text_node("Title");
    mutator.append_children(h1, &[text]);
    mutator.append_children(header, &[h1]);
    mutator.append_children(body_id, &[header]);
    drop(mutator);

    doc.resolve(0.0);
    assert_eq!(doc.query_selector(".page-header h1").unwrap(), Some(h1));
}
