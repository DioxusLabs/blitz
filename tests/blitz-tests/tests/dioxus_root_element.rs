//! IDs on the elements that `dioxus-native-dom` creates itself (the `#main` root and
//! `<head>` elements) must be in the null namespace, or `#id` selectors don't match them.

use blitz_test_harness::Harness;
use dioxus_core::prelude::*;

#[test]
fn main_root_matches_id_selector() {
    let harness = Harness::from_component(|| {
        rsx! {
            style { "html, body, #main {{ margin: 0; height: 100%; }}" }
            div { "Hello" }
        }
    });

    assert!(harness.query("#main").is_some());
    assert_eq!(harness.layout_rect("#main").height, 600.0);
}

#[test]
fn head_element_matches_id_selector() {
    let mut harness = Harness::from_component(|| rsx! { div {} });
    harness.doc.create_head_element(
        "meta",
        &[("id".to_string(), "head-meta".to_string())],
        &None,
    );
    harness.pump();

    assert!(harness.query("head > #head-meta").is_some());
}
