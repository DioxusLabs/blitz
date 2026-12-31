use blitz_dom::{Document, EventDriver, EventHandler, NodeId, ScrollBehavior};
use blitz_test_harness::{Harness, mouse_pointer_event};
use blitz_traits::events::{
    BlitzImeEvent, DomEvent, DomEventData, DomEventKind, EventDispatchSource, EventState, UiEvent,
    UiEventData,
};
use blitz_traits::time::Timestamp;
use dioxus_core::prelude::VNode;
use std::time::Duration;

const EVENT_TIME: Timestamp = Timestamp::from_duration(Duration::from_secs(1));

struct WindowEventLog<'a>(&'a mut Vec<DomEventKind>);

impl EventHandler for WindowEventLog<'_> {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        let (focused, kind, name) = match event.data {
            DomEventData::WindowFocus => (true, DomEventKind::WindowFocus, "windowfocus"),
            DomEventData::WindowBlur => (false, DomEventKind::WindowBlur, "windowblur"),
            _ => return,
        };
        let doc = doc.inner();
        assert_eq!(doc.has_focus(), focused);
        assert_eq!(chain, [doc.root_node().id]);
        assert_eq!(event.target, doc.root_node().id);
        assert_eq!(event.source, EventDispatchSource::UserAgent);
        assert_eq!(event.timestamp, EVENT_TIME);
        assert_eq!(event.name(), name);
        assert_eq!(name.parse(), Ok(kind));
        assert_eq!(event.data.kind(), kind);
        assert_eq!(event.data.discriminant(), kind.discriminant());
        assert!(!event.bubbles);
        assert!(!event.cancelable);
        self.0.push(kind);
    }
}

#[test]
fn window_focus_events_report_only_transitions() {
    let mut harness = Harness::from_html("<html><body></body></html>");
    let mut events = Vec::new();
    assert!(harness.base().has_focus());

    for (event, focused, expected) in [
        (UiEventData::WindowFocus, true, None),
        (
            UiEventData::WindowBlur,
            false,
            Some(DomEventKind::WindowBlur),
        ),
        (UiEventData::WindowBlur, false, None),
        (
            UiEventData::WindowFocus,
            true,
            Some(DomEventKind::WindowFocus),
        ),
        (UiEventData::WindowFocus, true, None),
    ] {
        EventDriver::new(&mut harness.doc, WindowEventLog(&mut events))
            .handle_ui_event(UiEvent::new(event, EVENT_TIME));
        assert_eq!(harness.base().has_focus(), focused);
        assert!(events.drain(..).eq(expected));
    }
}

#[test]
fn window_blur_ends_scrollbar_drag_and_clears_active_state() {
    let mut harness = Harness::from_html(
        r#"<html><body style="margin:0">
            <div id="scroller" style="width:100px; height:100px; overflow-y:auto;">
                <div style="height:1000px;"></div>
            </div>
        </body></html>"#,
    );
    let scroller = harness.node("#scroller");
    harness
        .base_mut()
        .scroll_by(scroller, 0.0, 450.0, ScrollBehavior::Instant);
    harness.dispatch(UiEvent::untimed(UiEventData::PointerDown(
        mouse_pointer_event(97.0, 50.0),
    )));
    assert!(harness.base().get_node(scroller).unwrap().is_active());
    assert!(harness.base().get_mousedown_node_id().is_some());
    assert!(harness.base().scrollbar_drag_target().is_some());

    harness.dispatch(UiEvent::untimed(UiEventData::WindowBlur));
    assert!(!harness.base().get_node(scroller).unwrap().is_active());
    assert_eq!(harness.base().get_mousedown_node_id(), None);
    assert_eq!(harness.base().scrollbar_drag_target(), None);
}

#[test]
fn window_blur_cancels_composition_without_blurring_the_input() {
    let mut harness = Harness::from_html(r#"<input id="text" type="text">"#);
    let input = harness.node("#text");
    harness.click("#text");
    assert_eq!(harness.focused(), Some(input));
    assert!(
        harness
            .dispatch_recorded([UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Preedit(
                "x".into(),
                Some((1, 1)),
            )))])
            .iter()
            .any(|name| name == "compositionstart")
    );

    assert_eq!(
        harness.dispatch_recorded([UiEvent::untimed(UiEventData::WindowBlur)]),
        ["selectionchange", "compositionend", "windowblur"]
    );
    assert_eq!(harness.focused(), Some(input));
    assert_eq!(
        harness.dispatch_recorded([UiEvent::untimed(UiEventData::WindowFocus)]),
        ["windowfocus"]
    );
    assert_eq!(harness.focused(), Some(input));
}

#[test]
fn dioxus_documents_handle_window_focus_transitions() {
    let mut harness = Harness::from_component(VNode::empty);
    harness.dispatch(UiEvent::untimed(UiEventData::WindowBlur));
    assert!(!harness.base().has_focus());
    harness.dispatch(UiEvent::untimed(UiEventData::WindowFocus));
    assert!(harness.base().has_focus());
}
