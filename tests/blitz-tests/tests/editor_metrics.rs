use blitz_dom::node::TextInputData;
use blitz_dom::{BaseDocument, NodeId};
use blitz_test_harness::{Harness, HarnessOptions};

fn editor(doc: &BaseDocument, node: NodeId) -> &TextInputData {
    doc.get_node(node)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
}

#[test]
fn textarea_metrics_exclude_hanging_spaces() {
    let harness = Harness::from_html_with(
        r#"<textarea id="field" style="width:100px; border:0; padding:0; font:20px monospace; white-space:pre-wrap">aaaa                    bbbb</textarea>"#,
        HarnessOptions {
            scale: 2.0,
            ..Default::default()
        },
    );
    let doc = harness.base();
    let field = editor(&doc, harness.node("#field"));
    let layout = field.editor.plain_editor().try_layout().unwrap();
    assert_eq!(layout.len(), 2);
    assert!(layout.full_width() / layout.scale() > 100.0);
    assert!(field.metrics().unwrap().width <= 100.0);
}

#[test]
fn input_metrics_include_trailing_spaces() {
    let harness = Harness::from_html(
        r#"<input id="plain" value="aaaaaa" style="font:20px monospace">
           <input id="spaces" value="aaaaaa     " style="font:20px monospace">"#,
    );
    let doc = harness.base();
    let plain = editor(&doc, harness.node("#plain")).metrics().unwrap();
    let spaces = editor(&doc, harness.node("#spaces")).metrics().unwrap();
    assert!(spaces.width > plain.width);
}
