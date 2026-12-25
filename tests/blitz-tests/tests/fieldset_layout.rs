//! `<fieldset>` anonymous fieldset-content box layout and invalidation tests.

use blitz_dom::{BaseDocument, DocumentConfig, NodeId, qual_name};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

fn make_doc(html: &str) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

fn node(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

fn y_and_height(doc: &BaseDocument, id: NodeId) -> (f32, f32) {
    let node = doc.get_node(id).unwrap();
    let pos = node.absolute_position(0.0, 0.0);
    let size = node.final_layout().size;
    (pos.y, size.height)
}

#[test]
fn fieldset_flex_gap_excludes_rendered_legend() {
    let doc = make_doc(
        r#"<!DOCTYPE html>
        <html><body style="margin:0;">
            <fieldset id="fs" style="display:flex; flex-direction:column; gap:16px; padding:12px; border:2px solid black; margin:0;">
                <legend id="leg" style="height:20px; padding:0; margin:0;">Title</legend>
                <div id="a" style="height:30px;">A</div>
                <div id="b" style="height:30px;">B</div>
            </fieldset>
        </body></html>"#,
    );

    let fs = node(&doc, "#fs");
    let leg = node(&doc, "#leg");
    let a = node(&doc, "#a");
    let b = node(&doc, "#b");

    // Anonymous fieldset-content box must never be inserted as a real DOM child.
    let element_children: Vec<NodeId> = doc
        .get_node(fs)
        .unwrap()
        .children
        .iter()
        .copied()
        .filter(|&id| doc.get_node(id).unwrap().is_element())
        .collect();
    assert_eq!(element_children, vec![leg, a, b]);

    let (leg_y, leg_h) = y_and_height(&doc, leg);
    let (a_y, a_h) = y_and_height(&doc, a);
    let (b_y, _) = y_and_height(&doc, b);

    // Flex gap applies between A and B inside the anonymous content box, not between legend and A.
    let ab_gap = b_y - (a_y + a_h);
    assert!(
        (ab_gap - 16.0).abs() < 0.5,
        "expected 16px gap between A and B, got {ab_gap}"
    );
    let leg_to_a = a_y - (leg_y + leg_h);
    assert!(
        (leg_to_a - 12.0).abs() < 0.5,
        "expected 12px padding (0 flex gap) between legend and A, got {leg_to_a}"
    );
}

#[test]
fn fieldset_out_of_flow_and_display_none_legend_stay_in_content_box() {
    let doc = make_doc(
        r#"<!DOCTYPE html>
        <html><body style="margin:0;">
            <fieldset style="display:flex; flex-direction:column; gap:16px; padding:0; border:0; margin:0;">
                <legend style="display:none; height:20px;">Hidden</legend>
                <legend style="position:absolute; height:20px;">Abs</legend>
                <legend id="rendered" style="height:20px; padding:0; margin:0;">Rendered</legend>
                <div id="a" style="height:30px;">A</div>
                <div id="b" style="height:30px;">B</div>
            </fieldset>
        </body></html>"#,
    );

    let (leg_y, leg_h) = y_and_height(&doc, node(&doc, "#rendered"));
    let (a_y, a_h) = y_and_height(&doc, node(&doc, "#a"));
    let (b_y, _) = y_and_height(&doc, node(&doc, "#b"));

    assert!(
        leg_y.abs() < 0.5,
        "expected third legend at y=0, got {leg_y}"
    );
    assert!(
        (a_y - (leg_y + leg_h)).abs() < 0.5,
        "expected 0 gap between rendered legend and A"
    );
    assert!(
        (b_y - (a_y + a_h) - 16.0).abs() < 0.5,
        "expected 16px gap between A and B"
    );
}

#[test]
fn fieldset_dynamic_gap_and_legend_position_toggle_invalidation() {
    let mut doc = make_doc(
        r#"<!DOCTYPE html>
        <html><body style="margin:0;">
            <fieldset id="fs" style="display:flex; flex-direction:column; gap:16px; padding:0; border:0; margin:0;">
                <legend id="leg" style="height:20px; padding:0; margin:0;">Title</legend>
                <div id="a" style="height:30px;">A</div>
                <div id="b" style="height:30px;">B</div>
            </fieldset>
        </body></html>"#,
    );

    let fs = node(&doc, "#fs");
    let leg = node(&doc, "#leg");
    let a = node(&doc, "#a");
    let b = node(&doc, "#b");

    doc.mutate().set_attribute(
        fs,
        qual_name!("style"),
        "display:flex; flex-direction:column; gap:32px; padding:0; border:0; margin:0;",
    );
    doc.resolve_at_time_origin();

    let (leg_y, leg_h) = y_and_height(&doc, leg);
    let (a_y, a_h) = y_and_height(&doc, a);
    let (b_y, _) = y_and_height(&doc, b);
    assert!((a_y - (leg_y + leg_h)).abs() < 0.5);
    assert!((b_y - (a_y + a_h) - 32.0).abs() < 0.5);

    doc.mutate().set_attribute(
        leg,
        qual_name!("style"),
        "position:absolute; height:20px; padding:0; margin:0;",
    );
    doc.resolve_at_time_origin();

    let (a_y, a_h) = y_and_height(&doc, a);
    let (b_y, _) = y_and_height(&doc, b);
    assert!(
        a_y.abs() < 0.5,
        "abspos legend should move A to y=0, got {a_y}"
    );
    assert!((b_y - (a_y + a_h) - 32.0).abs() < 0.5);

    doc.mutate().set_attribute(
        leg,
        qual_name!("style"),
        "position:static; height:20px; padding:0; margin:0;",
    );
    doc.resolve_at_time_origin();

    let (leg_y, leg_h) = y_and_height(&doc, leg);
    let (a_y, a_h) = y_and_height(&doc, a);
    let (b_y, _) = y_and_height(&doc, b);
    assert!((a_y - (leg_y + leg_h)).abs() < 0.5);
    assert!((b_y - (a_y + a_h) - 32.0).abs() < 0.5);
}
