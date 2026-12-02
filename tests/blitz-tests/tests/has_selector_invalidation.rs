//! `:has()` re-matches after the DOM changes (Selectors 4 §4.5).
//!
//! Changes inside a `:has()` argument (an element state, an attribute, or an
//! inserted or removed element) invalidate the anchor through Stylo's relative
//! selector invalidation, so the anchor's style follows without restyling the
//! rest of the document.

use blitz_dom::{LocalName, NodeId, QualName, ns};
use blitz_test_harness::Harness;
use style::color::AbsoluteColor;
use style::properties::ComputedValues;
use style::servo_arc::Arc;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];

fn styles_of(harness: &Harness, selector: &str) -> Arc<ComputedValues> {
    let id = harness.node(selector);
    let doc = harness.base();
    let styles = doc.get_node(id).unwrap().primary_styles().unwrap();
    (*styles).clone()
}

fn background_of(harness: &Harness, selector: &str) -> [u8; 3] {
    let c = styles_of(harness, selector)
        .get_background()
        .background_color
        .resolve_to_absolute(&AbsoluteColor::BLACK)
        .components;
    [c.0, c.1, c.2].map(|v| (v * 255.0).round() as u8)
}

fn page(body: &str) -> Harness {
    Harness::from_html(&format!(
        "<html><head><style>\
         div {{ background-color: rgb(255, 0, 0); width: 100px; height: 20px; }} \
         .a:has(input:checked) {{ background-color: rgb(0, 128, 0); }} \
         .b:has(> .x) {{ background-color: rgb(0, 128, 0); }} \
         .c:has(+ .x) {{ background-color: rgb(0, 128, 0); }} \
         .d:has(.x) {{ background-color: rgb(0, 128, 0); }} \
         </style></head><body>{body}</body></html>"
    ))
}

fn qual_name(name: &str) -> QualName {
    QualName::new(None, ns!(html), LocalName::from(name))
}

fn attr_name(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

fn create_x(harness: &mut Harness, tag: &str) -> NodeId {
    let mut doc = harness.base_mut();
    let mut mutator = doc.mutate();
    let id = mutator.create_element(qual_name(tag), Vec::new());
    mutator.set_attribute(id, attr_name("class"), "x");
    id
}

#[test]
fn has_rematches_after_a_state_change() {
    let mut harness = page(
        "<div id=anchor class=a><input id=box type=checkbox></div>\
         <div id=other></div>",
    );
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let other = styles_of(&harness, "#other");

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), RED);

    // Only the anchor is invalidated: an unrelated element keeps its style.
    assert!(Arc::ptr_eq(&other, &styles_of(&harness, "#other")));
}

#[test]
fn has_rematches_after_an_attribute_change() {
    let mut harness = page("<div id=anchor class=b><span id=child></span></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let child = harness.node("#child");

    harness
        .base_mut()
        .mutate()
        .set_attribute(child, attr_name("class"), "x");
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness
        .base_mut()
        .mutate()
        .clear_attribute(child, attr_name("class"));
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_after_inserting_and_removing_a_child() {
    let mut harness = page("<div id=anchor class=b><span></span></div><div id=other></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let other = styles_of(&harness, "#other");
    let anchor = harness.node("#anchor");

    let x = create_x(&mut harness, "span");
    harness.base_mut().mutate().append_children(anchor, &[x]);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.base_mut().mutate().remove_node(x);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);

    assert!(Arc::ptr_eq(&other, &styles_of(&harness, "#other")));
}

#[test]
fn has_rematches_after_inserting_and_removing_a_descendant() {
    let mut harness = page("<div id=anchor class=d><span><span id=parent></span></span></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let parent = harness.node("#parent");

    let x = create_x(&mut harness, "span");
    harness.base_mut().mutate().append_children(parent, &[x]);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.base_mut().mutate().remove_node(x);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_after_inserting_and_removing_a_sibling() {
    let mut harness = page("<div id=anchor class=c></div><p></p>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let anchor = harness.node("#anchor");

    let x = create_x(&mut harness, "p");
    harness.base_mut().mutate().insert_nodes_after(anchor, &[x]);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.base_mut().mutate().remove_node(x);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_a_nested_negated_has_after_a_state_change() {
    // hx-native issue #44: a box is ticked only when it holds an icon and no
    // unchecked input.
    let mut harness = Harness::from_html(
        "<html><head><style>\
         .box { background-color: rgb(255, 0, 0); width: 100px; height: 20px; } \
         .ck .box:has(svg):not(:has(input:not(:checked))) { background-color: rgb(0, 128, 0); } \
         </style></head><body><div class=ck><div id=anchor class=box>\
         <input id=box type=checkbox><svg width=10 height=10></svg></div></div></body></html>",
    );
    assert_eq!(background_of(&harness, "#anchor"), RED);

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_after_an_attribute_change_then_a_removal_or_move() {
    let mut harness = page(
        "<div id=removed class=d><span><span id=x1 class=x></span></span></div>\
         <div id=moved class=d><span><span id=x2 class=x></span></span></div>",
    );
    assert_eq!(background_of(&harness, "#removed"), GREEN);
    assert_eq!(background_of(&harness, "#moved"), GREEN);
    let (x1, x2) = (harness.node("#x1"), harness.node("#x2"));
    let body = harness.node("body");

    // Both in one batch: the anchor must be found before the element leaves it.
    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        mutator.clear_attribute(x1, attr_name("class"));
        mutator.remove_node(x1);
        mutator.clear_attribute(x2, attr_name("class"));
        mutator.append_children(body, &[x2]);
    }
    harness.pump();
    assert_eq!(background_of(&harness, "#removed"), RED);
    assert_eq!(background_of(&harness, "#moved"), RED);
}

#[test]
fn has_rematches_after_an_attribute_change_on_an_inserted_element() {
    let mut harness = page("<div id=anchor class=d><span id=parent></span></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let parent = harness.node("#parent");

    // The element has never been styled when its class is set.
    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let span = mutator.create_element(qual_name("span"), Vec::new());
        mutator.append_children(parent, &[span]);
        mutator.set_attribute(span, attr_name("class"), "x");
    }
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
}

#[test]
fn has_rematches_after_inserting_several_siblings_between() {
    let mut harness = page("<div id=anchor class=c></div><p class=x></p>");
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
    let anchor = harness.node("#anchor");

    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let nodes = [
            mutator.create_element(qual_name("p"), Vec::new()),
            mutator.create_element(qual_name("p"), Vec::new()),
        ];
        mutator.insert_nodes_after(anchor, &nodes);
    }
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_when_matching_siblings_are_inserted_together() {
    let mut harness = page("<div class=d id=anchor><section id=list></section></div>");
    let list = harness.node("#list");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let nodes = [
        create_x(&mut harness, "span"),
        create_x(&mut harness, "span"),
    ];
    harness.base_mut().mutate().append_children(list, &nodes);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
}

#[test]
fn has_rematches_when_matching_siblings_are_cleared_together() {
    for (survivor, expected) in [("", RED), ("<b class=x></b>", GREEN)] {
        let mut harness = page(&format!(
            "<div class=d id=anchor>{survivor}<section id=list>\
             <span class=x></span>text<span class=x></span></section></div>"
        ));
        let list = harness.node("#list");
        assert_eq!(background_of(&harness, "#anchor"), GREEN);
        harness
            .base_mut()
            .mutate()
            .remove_and_drop_all_children(list);
        harness.pump();
        assert_eq!(background_of(&harness, "#anchor"), expected);
    }
}

#[test]
fn has_rematches_adjacent_siblings_within_a_changed_range() {
    let mut harness = Harness::from_html(
        "<style>#anchor {background:red} #anchor:has(.x + .x) {background:green}</style>\
         <div id=anchor><section id=list><i></i></section></div>",
    );
    let list = harness.node("#list");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let nodes = [
        create_x(&mut harness, "span"),
        create_x(&mut harness, "span"),
    ];
    harness.base_mut().mutate().append_children(list, &nodes);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
    harness
        .base_mut()
        .mutate()
        .remove_and_drop_all_children(list);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}
