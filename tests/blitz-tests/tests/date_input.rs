use blitz_test_harness::Harness;

/// There is no date picker yet, so `type="date"` shows its value in a text field.
#[test]
fn date_input_shows_its_value() {
    let harness = Harness::from_html(
        r#"<html><body><input type="date" autofocus value="2027-01-01"></body></html>"#,
    );
    let input = harness.focused().unwrap();
    let doc = harness.base();
    let node = doc.get_node(input).unwrap();

    let data = node.element_data().unwrap().text_input_data();
    assert_eq!(data.unwrap().editor.text().to_string(), "2027-01-01");
    assert!(node.final_layout().size.width > 100.0);
}
