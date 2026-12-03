use blitz_test_harness::Harness;

/// Copies the text between the start of `from` and the end of `to`.
fn copy(html: &str, from: &str, to: &str) -> String {
    let mut harness = Harness::from_html(html);
    let (start, end) = (
        harness.layout_rect(from).center(),
        harness.layout_rect(to).center(),
    );
    let mut doc = harness.base_mut();
    let (start, _) = doc.find_text_position(start.0, start.1).unwrap();
    let (end, _) = doc.find_text_position(end.0, end.1).unwrap();
    let end_len = doc.get_node(end).unwrap().text_content().len();
    doc.set_text_selection(start, 0, end, end_len);
    doc.get_selected_text().unwrap()
}

#[test]
fn blocks_are_copied_on_separate_lines() {
    let html = r#"<html><body><p id="a">One</p><div>Outer<div>Nested</div>After</div><p id="b">Two</p></body></html>"#;
    assert_eq!(copy(html, "#a", "#b"), "One\nOuter\nNested\nAfter\nTwo");
}

#[test]
fn table_cells_are_copied_with_tabs_between_them() {
    let html = r#"<html><body><table>
        <tr><td id="a">A1</td><td>B1</td></tr>
        <tr><td>A2</td><td id="b">B2</td></tr>
        </table></body></html>"#;
    assert_eq!(copy(html, "#a", "#b"), "A1\tB1\nA2\tB2");
}
