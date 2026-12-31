//! An absolutely positioned child is placed against a grid area only while its
//! containing block is a grid container. The grid recorded by an earlier layout
//! must not be reused once the container stops being a grid.

use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

const HTML: &str = r#"<!DOCTYPE html>
<style>
  body { margin: 0 }
  #g { position: relative; display: grid; grid-template-columns: 100px 100px; width: 200px }
  #g:hover { display: block }
  #flow { height: 20px }
  #abs { position: absolute; grid-column: 2 / 3; left: 3px; top: 0; width: 10px; height: 10px }
</style>
<div id="g"><div id="flow"></div><div id="abs"></div></div>"#;

fn abs_x(doc: &HtmlDocument) -> f32 {
    let id = doc.query_selector("#abs").unwrap().unwrap();
    doc.get_node(id).unwrap().final_layout().location.x
}

#[test]
fn grid_area_is_not_reused_after_display_change() {
    for incremental in [true, false] {
        let mut doc = HtmlDocument::from_html(
            HTML,
            DocumentConfig {
                viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
                html_parser_provider: Some(Arc::new(HtmlProvider) as _),
                ..Default::default()
            },
        );
        doc.set_incremental_layout(incremental);
        doc.resolve_at_time_origin();
        assert_eq!(abs_x(&doc), 103.0, "grid (incremental={incremental})");

        assert!(doc.set_hover_to(5.0, 5.0));
        doc.resolve_at_time_origin();
        assert_eq!(abs_x(&doc), 3.0, "block (incremental={incremental})");
    }
}
