use blitz_dom::text::TTextEditor as _;
use blitz_test_harness::{Harness, HarnessOptions};

#[test]
fn inline_boxes_and_line_breaks_use_css_pixels_at_fractional_scale() {
    for scale in [1.0, 1.25, 2.0] {
        let harness = Harness::from_html_with(
            r#"<div style="width: 100px; padding: 0 4px; font: 16px/20px monospace">
                <span id="first" style="display: inline-block; width: 60px; height: 10px; vertical-align: top"></span>
                <span id="second" style="display: inline-block; width: 60px; height: 10px; vertical-align: top"></span>
            </div>"#,
            HarnessOptions {
                scale,
                ..Default::default()
            },
        );
        let doc = harness.base();
        let rect = |selector| {
            doc.get_node(harness.node(selector))
                .unwrap()
                .unrounded_layout()
        };
        let first = rect("#first");
        let second = rect("#second");
        assert_eq!(first.size.width, 60.0, "scale {scale}");
        assert_eq!(first.location.x, 4.0, "scale {scale}");
        assert_eq!(second.location.x, 4.0, "scale {scale}");
        assert_eq!(second.location.y - first.location.y, 20.0, "scale {scale}");
    }
}

#[test]
fn editor_hit_testing_uses_css_pixels_at_fractional_scale() {
    let caret_at_scale = |scale| {
        let mut harness = Harness::from_html_with(
            r#"<body style="margin:0">
                <input id="field" value="abcdefghij"
                       style="width:200px; height:40px; border:0; padding:0; font:20px monospace">
            </body>"#,
            HarnessOptions {
                scale,
                ..Default::default()
            },
        );
        let field = harness.node("#field");
        let selection = |harness: &Harness<_>| {
            let doc = harness.base();
            let selection = doc
                .get_node(field)
                .unwrap()
                .element_data()
                .unwrap()
                .text_input_data()
                .unwrap()
                .editor
                .selection();
            (selection.start, selection.end)
        };
        harness.click_at(60.0, 20.0);
        let (_, caret) = selection(&harness);
        harness.drag((26.0, 20.0), (60.0, 20.0), 1);
        let (anchor, focus) = selection(&harness);
        assert!(anchor < focus, "scale {scale}: drag did not select text");
        assert_eq!(focus, caret, "scale {scale}: drag and click must agree");
        caret
    };
    let caret = caret_at_scale(1.0);
    assert!((1..10).contains(&caret), "caret at byte {caret}");
    assert_eq!(caret_at_scale(1.25), caret);
    assert_eq!(caret_at_scale(2.0), caret);
}
