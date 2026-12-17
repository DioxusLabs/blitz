use blitz_dom::{BaseDocument, Document, DocumentConfig, qual_name};
use blitz_html::HtmlDocument;
use blitz_traits::events::{BlitzImeEvent, UiEvent, UiEventData};
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;

fn doc_from_html(html: &str) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

fn editor_text(doc: &BaseDocument, id_attr: &str) -> String {
    let node_id = doc
        .get_element_by_id(id_attr)
        .expect("element with id must exist");
    doc.get_node(node_id)
        .and_then(|n| n.element_data())
        .and_then(|el| el.text_input_data())
        .expect("textarea must have initialized TextInputData")
        .editor
        .raw_text()
        .to_string()
}

#[test]
fn textarea_initial_value_attr_hydrates_editor() {
    let doc = doc_from_html(
        r#"<html><body><textarea id="ta" value="line1&#10;line2"></textarea></body></html>"#,
    );
    assert_eq!(editor_text(&doc, "ta"), "line1\nline2");
}

#[test]
fn textarea_child_text_takes_precedence_over_value_attr_on_hydration() {
    let doc = doc_from_html(
        r#"<html><body><textarea id="ta" value="ignored">from child</textarea></body></html>"#,
    );
    assert_eq!(editor_text(&doc, "ta"), "from child");
}

#[test]
fn textarea_set_node_text_updates_editor_on_flush() {
    let mut doc =
        doc_from_html(r#"<html><body><textarea id="ta">initial</textarea></body></html>"#);
    assert_eq!(editor_text(&doc, "ta"), "initial");

    let ta_id = doc.get_element_by_id("ta").unwrap();
    let text_child_id = doc.get_node(ta_id).unwrap().children[0];

    {
        let mut mutator = doc.mutate();
        mutator.set_node_text(text_child_id, "updated\nmultiline");
    }

    assert_eq!(editor_text(&doc, "ta"), "updated\nmultiline");
}

#[test]
fn textarea_append_and_remove_child_text_syncs_editor() {
    let mut doc = doc_from_html(r#"<html><body><textarea id="ta">hello</textarea></body></html>"#);
    let ta_id = doc.get_element_by_id("ta").unwrap();
    let text_child_id = doc.get_node(ta_id).unwrap().children[0];

    {
        let mut mutator = doc.mutate();
        mutator
            .append_text_to_node(text_child_id, " world")
            .unwrap();
    }
    assert_eq!(editor_text(&doc, "ta"), "hello world");

    {
        let mut mutator = doc.mutate();
        let extra = mutator.create_text_node("!");
        mutator.append_children(ta_id, &[extra]);
    }
    assert_eq!(editor_text(&doc, "ta"), "hello world!");

    {
        let mut mutator = doc.mutate();
        mutator.remove_and_drop_all_children(ta_id);
    }
    assert_eq!(editor_text(&doc, "ta"), "");
}

#[test]
fn textarea_comment_placeholder_does_not_clobber_value_attr() {
    let mut doc =
        doc_from_html(r#"<html><body><textarea id="ta" value="kept"></textarea></body></html>"#);
    assert_eq!(editor_text(&doc, "ta"), "kept");

    let ta_id = doc.get_element_by_id("ta").unwrap();
    let comment_id = {
        let mut mutator = doc.mutate();
        let comment = mutator.create_comment_node("placeholder");
        mutator.append_children(ta_id, &[comment]);
        comment
    };
    assert_eq!(editor_text(&doc, "ta"), "kept");

    {
        let mut mutator = doc.mutate();
        mutator.remove_node(comment_id);
    }
    assert_eq!(editor_text(&doc, "ta"), "kept");
}

#[test]
fn textarea_value_attr_takes_precedence_in_same_batch_and_clear_restores_child_text() {
    let mut doc =
        doc_from_html(r#"<html><body><textarea id="ta">child default</textarea></body></html>"#);
    let ta_id = doc.get_element_by_id("ta").unwrap();

    // Concurrent child mutation + explicit value attribute write in the same batch:
    // the explicit value write takes precedence.
    {
        let mut mutator = doc.mutate();
        let extra = mutator.create_text_node(" extra");
        mutator.append_children(ta_id, &[extra]);
        mutator.set_attribute(ta_id, qual_name!("value"), "explicit value");
    }
    assert_eq!(editor_text(&doc, "ta"), "explicit value");

    // Clearing the value attribute falls back to the textarea's child text rather than "".
    {
        let mut mutator = doc.mutate();
        mutator.clear_attribute(ta_id, qual_name!("value"));
    }
    assert_eq!(editor_text(&doc, "ta"), "child default extra");
}

#[test]
fn textarea_form_reset_uses_value_attr_when_children_empty() {
    let mut doc = doc_from_html(
        r#"<html><body><form id="f"><textarea id="ta" value="from attr"></textarea></form></body></html>"#,
    );
    assert_eq!(editor_text(&doc, "ta"), "from attr");

    let ta_id = doc.get_element_by_id("ta").unwrap();
    let form_id = doc.get_element_by_id("f").unwrap();

    // Simulate user editing the textarea editor directly without changing DOM default.
    doc.set_focus_to(ta_id);
    doc.handle_ui_event(UiEvent::new(
        UiEventData::Ime(BlitzImeEvent::Commit("edited: ".into())),
        Timestamp::default(),
    ));
    assert_eq!(editor_text(&doc, "ta"), "edited: from attr");

    // Resetting the form should restore the default value ("from attr"), not "".
    doc.reset_form(form_id);
    assert_eq!(editor_text(&doc, "ta"), "from attr");
}
