//! Drag text selection must work over bare text that gets wrapped in an
//! anonymous block during box-tree construction.
//!
//! Mirrors the `mutations` example: `<body>Outer<div>Inner</div></body>`.
//! The bare "Outer" text next to a block sibling is wrapped in an anonymous
//! block, so text hits report the anonymous block as the hit node while the
//! pointer event's target is the canonicalized DOM node (the body). The
//! selection drag path must not require these to be the same node.

use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler, NodeId};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::Harness;
use blitz_traits::{
    events::{
        BlitzPointerEvent, BlitzPointerId, BlitzSelectEvent, DomEvent, DomEventData, DomEventKind,
        EventDispatchSource, EventState, MouseEventButton, MouseEventButtons, Point, PointerCoords,
        PointerDetails, UiEvent, UiEventData,
    },
    shell::{ColorScheme, Viewport},
};
use std::{range::Range, sync::Arc};

const HTML: &str = r#"<!DOCTYPE html>
<html><head><style> body { margin: 0; } </style></head>
<body>Outer<div id="inner">Inner</div></body></html>
"#;

/// A point inside the "Outer" text (near its start).
const OUTER_POS: (f32, f32) = (2.0, 8.0);

fn make_doc() -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        HTML,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

fn pointer_event(x: f32, y: f32, buttons: MouseEventButtons) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: PointerCoords {
            page_x: x,
            page_y: y,
            screen_x: x,
            screen_y: y,
            client_x: x,
            client_y: y,
        },
        button: MouseEventButton::Main,
        buttons,
        mods: Default::default(),
        details: PointerDetails::default(),
        element: Point::default(),
        active_pointers: Default::default(),
    }
}

/// Verify that OUTER_POS hits text inside an anonymous block. Returns false
/// (skip the test) if no usable font is available, in which case text
/// measures 0x0 and text hits are impossible.
fn hit_is_text_in_anonymous_block(doc: &HtmlDocument) -> bool {
    let Some(hit) = doc.hit(OUTER_POS.0, OUTER_POS.1) else {
        return false;
    };
    if !hit.is_text {
        return false;
    }
    assert!(
        doc.get_node(hit.node_id).unwrap().is_anonymous(),
        "expected the text hit to be inside an anonymous block"
    );
    true
}

/// Press at `from` and drag to `to` with the main button held.
fn drag(doc: &mut HtmlDocument, from: (f32, f32), to: (f32, f32)) {
    let held = MouseEventButtons::from(MouseEventButton::Main);
    doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(pointer_event(
        from.0, from.1, held,
    ))));
    doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerMove(pointer_event(
        to.0, to.1, held,
    ))));
    doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(pointer_event(
        to.0,
        to.1,
        MouseEventButtons::None,
    ))));
}

fn node_center(doc: &HtmlDocument, node_id: NodeId) -> (f32, f32) {
    let rect = doc.get_client_bounding_rect(node_id).unwrap();
    (
        (rect.x + rect.width / 2.0) as f32,
        (rect.y + rect.height / 2.0) as f32,
    )
}

#[test]
fn selected_inline_box_without_text_adds_no_separator() {
    let mut harness = Harness::from_html(
        r#"<div id="first">First</div>
           <div id="box"><span style="display:inline-block; width:10px; height:10px"></span></div>
           <div id="last">Last</div>"#,
    );
    let first = harness.node("#first");
    let inline_box_root = harness.node("#box");
    let last = harness.node("#last");
    let mut doc = harness.base_mut();

    doc.set_text_selection(first, 0, last, "Last".len());
    assert!(
        doc.get_text_selection_ranges()
            .iter()
            .any(|(id, _, _)| *id == inline_box_root)
    );
    assert_eq!(doc.get_selected_text().as_deref(), Some("First Last"));

    doc.set_text_selection(first, 0, inline_box_root, '\u{fffc}'.len_utf8());
    assert_eq!(doc.get_selected_text().as_deref(), Some("First"));
}

/// Regression test: dragging across "Outer" (wrapped in an anonymous block)
/// must extend the selection, even though the pointer event's canonical
/// target (the body) differs from the precise hit node (the anonymous block).
#[test]
fn drag_selection_within_anonymous_block_wrapped_text() {
    let mut doc = make_doc();
    if !hit_is_text_in_anonymous_block(&doc) {
        eprintln!("skipping: no usable font (text measures 0x0)");
        return;
    }

    drag(&mut doc, OUTER_POS, (35.0, OUTER_POS.1));

    assert!(
        doc.has_text_selection(),
        "expected an active text selection"
    );
    let selected = doc.get_selected_text().expect("expected selected text");
    assert!(
        !selected.is_empty() && "Outer".contains(&selected),
        "expected a non-empty part of \"Outer\" to be selected, got {selected:?}"
    );
}

/// Dragging from the anonymous-block-wrapped "Outer" into the "Inner" div
/// must produce a selection spanning both inline roots.
#[test]
fn drag_selection_extends_from_anonymous_block_into_sibling_block() {
    let mut doc = make_doc();
    if !hit_is_text_in_anonymous_block(&doc) {
        eprintln!("skipping: no usable font (text measures 0x0)");
        return;
    }

    let inner_id = doc.query_selector("#inner").unwrap().expect("#inner");
    let inner_center = node_center(&doc, inner_id);
    drag(&mut doc, OUTER_POS, inner_center);

    assert!(
        doc.has_text_selection(),
        "expected an active text selection"
    );
    let selected = doc.get_selected_text().expect("expected selected text");
    let (outer_part, inner_part) = selected
        .split_once(' ')
        .expect("expected selection to span both inline roots");
    assert!(
        !outer_part.is_empty() && "Outer".ends_with(outer_part),
        "expected the first part to be a suffix of \"Outer\", got {outer_part:?}"
    );
    assert!(
        !inner_part.is_empty() && "Inner".starts_with(inner_part),
        "expected the second part to be a prefix of \"Inner\", got {inner_part:?}"
    );
}

#[derive(Default)]
struct SelectionEvents {
    cancel_start: bool,
    starts: Vec<NodeId>,
    input_selections: Vec<BlitzSelectEvent>,
    drag_event_order: Vec<DomEventKind>,
}

impl EventHandler for &mut SelectionEvents {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        state: &mut EventState,
    ) {
        match &event.data {
            DomEventData::PointerMove(_) | DomEventData::PointerUp(_) => {
                self.drag_event_order.push(event.data.kind());
            }
            DomEventData::SelectStart if event.is_trusted() => {
                self.drag_event_order.push(event.data.kind());
                assert_eq!(event.name(), "selectstart");
                assert_eq!(event.data.kind(), DomEventKind::SelectStart);
                assert_eq!(event.source, EventDispatchSource::UserAgent);
                assert!(event.bubbles && event.cancelable);
                assert!(!doc.inner().has_text_selection());
                self.starts.push(event.target);
                if self.cancel_start {
                    state.prevent_default();
                }
            }
            DomEventData::Select(selection) => self.input_selections.push(selection.clone()),
            _ => {}
        }
    }
}

impl SelectionEvents {
    fn dispatch(&mut self, doc: &mut HtmlDocument, events: impl IntoIterator<Item = UiEventData>) {
        let mut driver = EventDriver::new(doc, self);
        for event in events {
            driver.handle_ui_event(UiEvent::untimed(event));
        }
    }
}

#[test]
fn selectstart_can_cancel_the_entire_drag_but_not_the_next_drag() {
    assert_eq!("selectstart".parse(), Ok(DomEventKind::SelectStart));
    assert_eq!("onselectstart".parse(), Ok(DomEventKind::SelectStart));
    let mut doc = make_doc();
    if !hit_is_text_in_anonymous_block(&doc) {
        return;
    }
    let body = doc.query_selector("body").unwrap().unwrap();
    let mut events = SelectionEvents {
        cancel_start: true,
        ..Default::default()
    };
    let (x, y) = OUTER_POS;
    let held = MouseEventButtons::from(MouseEventButton::Main);
    let down = || UiEventData::PointerDown(pointer_event(x, y, held));
    let moved = |x| UiEventData::PointerMove(pointer_event(x, y, held));
    let up = || UiEventData::PointerUp(pointer_event(35.0, y, MouseEventButtons::None));

    events.dispatch(&mut doc, [down(), moved(x + 2.0)]);
    assert!(events.starts.is_empty());
    assert!(!doc.has_text_selection());

    events.dispatch(&mut doc, [moved(20.0)]);
    assert_eq!(events.starts, [body]);
    assert!(!doc.has_text_selection());

    EventDriver::new(&mut doc, &mut events).handle_dom_event(DomEvent::new(
        body,
        DomEventData::SelectStart,
        EventDispatchSource::Script,
        Default::default(),
    ));
    events.dispatch(&mut doc, [moved(35.0), up()]);
    assert_eq!(events.starts, [body]);
    assert!(!doc.has_text_selection());

    events.cancel_start = false;
    events.dispatch(&mut doc, [down(), moved(20.0), moved(35.0), up()]);
    assert_eq!(events.starts, [body, body]);
    assert!(doc.has_text_selection());
}

#[test]
fn mouse_and_pen_can_cross_the_anchor_without_restarting_selection() {
    for id in [BlitzPointerId::MOUSE, BlitzPointerId::PEN] {
        let mut doc = make_doc();
        if !hit_is_text_in_anonymous_block(&doc) {
            return;
        }
        let body = doc.query_selector("body").unwrap().unwrap();
        let mut events = SelectionEvents::default();
        let (anchor, y) = (20.0, OUTER_POS.1);
        let held = MouseEventButtons::from(MouseEventButton::Main);
        let at = |x| BlitzPointerEvent {
            id,
            ..pointer_event(x, y, held)
        };
        let moved = |x| UiEventData::PointerMove(at(x));

        events.dispatch(
            &mut doc,
            [UiEventData::PointerDown(at(anchor)), moved(35.0)],
        );
        assert_eq!(events.starts, [body]);
        assert!(doc.has_text_selection());

        events.dispatch(&mut doc, [moved(anchor)]);
        assert!(!doc.has_text_selection());
        events.dispatch(&mut doc, [moved(OUTER_POS.0)]);
        assert!(doc.has_text_selection());
        assert_eq!(events.starts, [body]);
    }
}

#[test]
fn selectstart_dispatches_before_the_remaining_queued_pointer_events() {
    let mut doc = make_doc();
    if !hit_is_text_in_anonymous_block(&doc) {
        return;
    }
    let body = doc.query_selector("body").unwrap().unwrap();
    let inner = doc.query_selector("#inner").unwrap().unwrap();
    let (x, y) = OUTER_POS;
    let (end_x, end_y) = node_center(&doc, inner);
    let (focus_node, focus_offset) = doc.find_text_position(end_x, end_y).unwrap();
    let held = MouseEventButtons::from(MouseEventButton::Main);
    let mut events = SelectionEvents::default();
    events.dispatch(
        &mut doc,
        [UiEventData::PointerDown(pointer_event(x, y, held))],
    );

    let timestamp = doc.frame_time();
    for (target, data) in [
        (
            body,
            DomEventData::PointerMove(pointer_event(20.0, y, held)),
        ),
        (
            inner,
            DomEventData::PointerMove(pointer_event(end_x, end_y, held)),
        ),
        (
            inner,
            DomEventData::PointerUp(pointer_event(end_x, end_y, MouseEventButtons::None)),
        ),
    ] {
        doc.queue_event(DomEvent::new(
            target,
            data,
            EventDispatchSource::Input,
            timestamp,
        ));
    }
    EventDriver::new(&mut doc, &mut events).flush_pending_events();

    assert_eq!(
        events.drag_event_order,
        [
            DomEventKind::PointerMove,
            DomEventKind::SelectStart,
            DomEventKind::PointerMove,
            DomEventKind::PointerUp,
        ]
    );
    assert_eq!(events.starts, [body]);
    assert_eq!(
        doc.get_text_selection_ranges().last(),
        Some(&(focus_node, 0, focus_offset))
    );
    assert!(!doc.has_pending_events());
}

#[test]
fn native_text_input_drag_selects_without_document_selectstart() {
    for field in [
        r#"<input id="field" value="alpha">"#,
        r#"<textarea id="field">alpha</textarea>"#,
    ] {
        let mut doc = HtmlDocument::from_html(
            &format!(
                "<!DOCTYPE html><style>#field {{ width: 220px; font: 20px/24px monospace; padding: 0; border: 0 }}</style>{field}"
            ),
            DocumentConfig {
                viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
                ..Default::default()
            },
        );
        doc.resolve_at_time_origin();
        let field = doc.query_selector("#field").unwrap().unwrap();
        let rect = doc.get_client_bounding_rect(field).unwrap();
        let at = |x, buttons| pointer_event(rect.x as f32 + x, rect.y as f32 + 12.0, buttons);
        let held = MouseEventButtons::from(MouseEventButton::Main);
        let mut events = SelectionEvents::default();
        events.dispatch(
            &mut doc,
            [
                UiEventData::PointerDown(at(1.0, held)),
                UiEventData::PointerMove(at(190.0, held)),
                UiEventData::PointerUp(at(190.0, MouseEventButtons::None)),
            ],
        );
        assert!(events.starts.is_empty());
        assert!(!doc.has_text_selection());
        assert_eq!(events.input_selections.len(), 1);
        assert_eq!(events.input_selections[0].utf8_range, Range::from(0..5));
    }
}
