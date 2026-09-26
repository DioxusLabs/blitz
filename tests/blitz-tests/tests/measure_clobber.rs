//! Regression tests: a measure (ComputeSize) pass must not overwrite the
//! persistent Parley inline layout or inline children's stored layouts. If it
//! does, a later cache hit on the container's PerformLayout leaves paint with
//! measure-time line breaks or child geometry.

use blitz_dom::{BaseDocument, node::TextLayout};
use blitz_test_harness::Harness;

fn inline<'a>(doc: &'a BaseDocument, selector: &str) -> &'a TextLayout {
    let id = doc.query_selector(selector).unwrap().unwrap();
    let node = doc.get_node(id).unwrap();
    if let Some(il) = node
        .element_data()
        .and_then(|e| e.inline_layout_data.as_deref())
    {
        return il;
    }
    let child_id = node.layout_children.borrow().as_ref().unwrap()[0];
    doc.get_node(child_id)
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_deref()
        .unwrap()
}

#[test]
fn flex_sibling_hover_does_not_clobber_text_line_wrapping() {
    let mut harness = Harness::from_html(
        r#"
        <style>
            :not(:hover) { scrollbar-color: rgb(0 0 0 / 0%) rgb(0 0 0 / 0%); }
            :hover { scrollbar-color: #888 rgb(0 0 0 / 0%); }
            .outer { display: flex; width: 800px; }
            .pane { display: flex; flex: 1; flex-direction: column; }
            .row { display: flex; }
            .tabs { display: flex; flex-direction: column; }
            .tabs-list { display: flex; width: fit-content; flex: 1; flex-direction: row; gap: 4px; }
            .tab { padding: 4px 8px; border: none; color: #555; }
            .tab:hover { color: #111; }
        </style>
        <div class="outer">
            <div class="pane">
                <div class="row">
                    <div class="tabs">
                        <div class="tabs-list">
                            <button id="t1" class="tab">All <span>210</span></button>
                            <button id="t2" class="tab">Unread <span>10</span></button>
                            <button id="t3" class="tab">Flagged <span>35</span></button>
                        </div>
                    </div>
                </div>
            </div>
        </div>
        "#,
    );

    assert_eq!(inline(&harness.base(), "#t1").layout.len(), 1);
    assert_eq!(inline(&harness.base(), "#t2").layout.len(), 1);
    assert_eq!(inline(&harness.base(), "#t3").layout.len(), 1);

    // Hovering #t2 marks it and its flex ancestors dirty, but not its siblings.
    // Taffy probes #t1 and #t3 with ComputeSize at a narrower width and then
    // hits their cached PerformLayout entries; their retained Parley layouts
    // must keep their 1-line breaks.
    let t2 = harness.node("#t2");
    let pos = harness
        .base()
        .get_node(t2)
        .unwrap()
        .absolute_position(0.0, 0.0);
    harness.move_mouse_to(pos.x + 5.0, pos.y + 5.0);
    harness.pump();

    assert_eq!(inline(&harness.base(), "#t1").layout.len(), 1);
    assert_eq!(inline(&harness.base(), "#t2").layout.len(), 1);
    assert_eq!(inline(&harness.base(), "#t3").layout.len(), 1);
}

#[test]
fn flex_sibling_hover_does_not_clobber_inline_child_layout() {
    let mut harness = Harness::from_html(
        r#"
        <style>
            :not(:hover) { scrollbar-color: rgb(0 0 0 / 0%) rgb(0 0 0 / 0%); }
            :hover { scrollbar-color: #888 rgb(0 0 0 / 0%); }
            .outer { display: flex; width: 800px; }
            .pane { display: flex; flex: 1; flex-direction: column; }
            .row { display: flex; }
            .tabs { display: flex; flex-direction: column; }
            .tabs-list { display: flex; width: fit-content; flex: 1; flex-direction: row; gap: 4px; }
            .tab { padding: 4px 8px; border: none; }
            img { max-width: 100%; }
        </style>
        <div class="outer">
            <div class="pane">
                <div class="row">
                    <div class="tabs">
                        <div class="tabs-list">
                            <button id="t1" class="tab">All <img id="pic" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADUlEQVR4nGNgYGD4DwABBAEAX+XBhAAAAABJRU5ErkJggg==" width="100" height="20"></button>
                            <button id="t2" class="tab">Unread <span>10</span></button>
                            <button id="t3" class="tab">Flagged <span>35</span></button>
                        </div>
                    </div>
                </div>
            </div>
        </div>
        "#,
    );

    let rect_before = harness.layout_rect("#pic");
    assert_eq!(rect_before.width, 100.0);

    let t2 = harness.node("#t2");
    let pos = harness
        .base()
        .get_node(t2)
        .unwrap()
        .absolute_position(0.0, 0.0);
    harness.move_mouse_to(pos.x + 5.0, pos.y + 5.0);
    harness.pump();

    let rect_after = harness.layout_rect("#pic");
    assert_eq!(
        rect_after, rect_before,
        "measure pass must not modify stored child layouts"
    );
}
