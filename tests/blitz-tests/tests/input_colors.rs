//! Text fields have their own text color, so they stay readable on pages with
//! light text on a dark background.

use blitz_dom::{CopyStyleGetters, DocumentConfig};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use style::color::AbsoluteColor;

/// The text and background colors of the element matching `selector`
fn colors(doc: &HtmlDocument, selector: &str) -> (AbsoluteColor, AbsoluteColor) {
    let id = doc.query_selector(selector).unwrap().unwrap();
    let styles = doc.get_node(id).unwrap().primary_styles().unwrap();
    let text = styles.clone_color();
    let background = styles
        .get_background()
        .background_color
        .clone()
        .resolve_to_absolute(&text);
    (text, background)
}

#[test]
fn text_fields_do_not_inherit_the_page_color() {
    let white = AbsoluteColor::srgb_legacy(255, 255, 255, 1.0);
    let html = r#"
        <style>:root { color-scheme: light dark } body { color: white; background: black }</style>
        <input id="input"><textarea id="textarea"></textarea><input id="own" style="color: white">
    "#;
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let mut doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                viewport: Some(Viewport::new(400, 300, 1.0, scheme)),
                ..Default::default()
            },
        );
        doc.resolve_at_time_origin();
        for selector in ["#input", "#textarea"] {
            let (text, background) = colors(&doc, selector);
            assert_ne!(text, white, "{selector} inherits the color of the page");
            let contrast = (text.components.0 - background.components.0).abs();
            assert!(contrast > 0.5, "{selector}: {text:?} on {background:?}");
        }
        assert_eq!(colors(&doc, "#own").0, white);
    }
}
