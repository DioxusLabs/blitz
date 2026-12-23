//! `border-spacing`, `border-collapse` and `table-layout` are baked into the table
//! context when the table is constructed, so changing them must reconstruct it.

use blitz_dom::{QualName, ns};
use blitz_html::HtmlDocument;
use blitz_test_harness::Harness;

fn harness(table_style: &str) -> Harness<HtmlDocument> {
    Harness::from_html(&format!(
        r#"<body style="margin:0"><table id="t" style="{table_style}"><tr>
            <td id="a" style="width:43px;padding:0;border:4px solid"></td>
            <td id="b" style="padding:0;border:4px solid"><div style="width:70px;height:20px"></div></td>
        </tr></table></body>"#
    ))
}

/// Changing the table's style from `before` to `after` must give the same layout as
/// a document which starts out with `after`.
fn assert_change_matches_fresh(before: &str, after: &str) {
    let rects =
        |harness: &Harness<_>| ["#t", "#a", "#b"].map(|selector| harness.layout_rect(selector));

    let mut changed = harness(before);
    let fresh = harness(after);
    assert_ne!(rects(&changed), rects(&fresh), "change has no effect");

    let table = changed.node("#t");
    let style_attr = QualName::new(None, ns!(), "style".into());
    changed
        .base_mut()
        .mutate()
        .set_attribute(table, style_attr, after);
    changed.pump();
    assert_eq!(rects(&changed), rects(&fresh), "{before} -> {after}");
}

#[test]
fn border_spacing_change() {
    assert_change_matches_fresh("border-spacing:0", "border-spacing:2px");
}

#[test]
fn border_collapse_change() {
    assert_change_matches_fresh("border-collapse:separate", "border-collapse:collapse");
}

#[test]
fn table_layout_change() {
    assert_change_matches_fresh(
        "width:100px;table-layout:auto",
        "width:100px;table-layout:fixed",
    );
}
