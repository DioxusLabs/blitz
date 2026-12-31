//! A border-box replaced element whose percentage max size resolves below its
//! padding and border must not get a negative content size.

use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

#[test]
fn percentage_max_width_under_min_content_with_border_box() {
    let mut doc = HtmlDocument::from_html(
        r#"<html><body>
            <table><tr><td>
                <img id="img" style="max-width: 100%; border: 3px solid red; box-sizing: border-box"
                     src="data:image/gif;base64,R0lGODlhAQABAAAAACw=">
            </td></tr></table>
        </body></html>"#,
        DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let img_id = doc.query_selector("#img").unwrap().expect("#img not found");
    let layout = doc.get_node(img_id).unwrap().final_layout();
    assert!(layout.content_box_width() >= 0.0);
    assert!(layout.content_box_height() >= 0.0);
}
