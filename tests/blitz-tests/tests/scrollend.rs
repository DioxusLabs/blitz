//! `scrollend` fires once a programmatic scroll has settled, after the final `scroll`
//! event, and only if the scroller moved. Viewport scrolls fire it at the document. User
//! gestures fire it once they end: on release, or after a delay for wheels that report no end.

use blitz_dom::{Document, EventDriver, EventHandler, NodeId, ScrollBehavior};
use blitz_test_harness::{Harness, touch_pointer_event};
use blitz_traits::events::{
    BlitzWheelDelta, BlitzWheelEvent, BlitzWheelPhase, BlitzWheelSource, DomEvent, EventState,
    MouseEventButtons, PointerCoords, UiEvent, UiEventData,
};
use blitz_traits::time::Timestamp;
use keyboard_types::Modifiers;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
struct RecordingHandler(Rc<RefCell<Vec<(NodeId, &'static str, bool)>>>);

impl EventHandler for RecordingHandler {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        self.0
            .borrow_mut()
            .push((event.target, event.name(), event.bubbles));
    }
}

const HTML: &str = r#"<html><body style="margin:0; height:3000px">
    <div id="scroller" style="width:100px; height:100px; overflow:scroll">
        <div style="height:1000px"></div>
    </div>
</body></html>"#;

/// Scroll `node` to (0, `y`), resolve, and return the events dispatched
fn scroll_and_record(
    harness: &mut Harness<blitz_html::HtmlDocument>,
    node: NodeId,
    y: f64,
) -> Vec<(NodeId, &'static str, bool)> {
    let mut doc = harness.base_mut();
    doc.scroll_to(node, 0.0, y, ScrollBehavior::Instant);
    doc.resolve_at_time_origin();
    let handler = RecordingHandler::default();
    EventDriver::new(&mut *doc, handler.clone()).flush_pending_events();
    handler.0.take()
}

#[test]
fn programmatic_scroll_fires_scrollend_after_scroll() {
    let mut harness = Harness::from_html(HTML);
    let scroller = harness.node("#scroller");
    let events = scroll_and_record(&mut harness, scroller, 50.0);
    assert_eq!(
        events,
        [(scroller, "scroll", false), (scroller, "scrollend", false)]
    );
}

#[test]
fn scroll_without_movement_fires_no_scrollend() {
    let mut harness = Harness::from_html(HTML);
    let scroller = harness.node("#scroller");
    assert_eq!(scroll_and_record(&mut harness, scroller, 0.0), []);
}

#[test]
fn viewport_scrollend_targets_the_document_and_bubbles() {
    let mut harness = Harness::from_html(HTML);
    let root = harness.node("html");
    let document = harness.base().root_node().id;
    let events = scroll_and_record(&mut harness, root, 100.0);
    assert_eq!(
        events,
        [(root, "scroll", false), (document, "scrollend", true)]
    );
}

fn wheel(
    x: f32,
    y: f32,
    delta_y: f64,
    phase: BlitzWheelPhase,
    source: BlitzWheelSource,
) -> UiEvent {
    UiEvent::untimed(UiEventData::Wheel(BlitzWheelEvent {
        delta: BlitzWheelDelta::Pixels(0.0, delta_y),
        phase,
        source,
        coords: PointerCoords {
            page_x: x,
            page_y: y,
            screen_x: x,
            screen_y: y,
            client_x: x,
            client_y: y,
        },
        buttons: MouseEventButtons::empty(),
        mods: Modifiers::default(),
        element: Default::default(),
    }))
}

/// The frame time `seconds` after the clock's origin
fn at(seconds: f64) -> Timestamp {
    Timestamp::from_duration(std::time::Duration::from_secs_f64(seconds))
}

/// Dispatch `events` (then flush the queue), returning the names of the events dispatched
fn dispatch(
    harness: &mut Harness<blitz_html::HtmlDocument>,
    events: impl IntoIterator<Item = UiEvent>,
) -> Vec<&'static str> {
    let handler = RecordingHandler::default();
    let mut doc = harness.base_mut();
    let mut driver = EventDriver::new(&mut *doc, handler.clone());
    for event in events {
        driver.handle_ui_event(event);
    }
    driver.flush_pending_events();
    handler
        .0
        .take()
        .into_iter()
        .map(|(_, name, _)| name)
        .collect()
}

fn wheel_harness() -> (Harness<blitz_html::HtmlDocument>, f32, f32) {
    let mut harness = Harness::from_html(HTML);
    let (x, y) = harness.center_of("#scroller");
    harness.move_mouse_to(x, y);
    (harness, x, y)
}

#[test]
fn trackpad_scrollend_waits_for_momentum_to_start() {
    use BlitzWheelPhase::*;
    use BlitzWheelSource::*;
    let (mut harness, x, y) = wheel_harness();

    let events = dispatch(
        &mut harness,
        [
            wheel(x, y, -10.0, Started, Finger),
            wheel(x, y, -10.0, Moved, Finger),
        ],
    );
    assert!(events.contains(&"scroll") && !events.contains(&"scrollend"));

    // Momentum may follow the fingers lifting
    let events = dispatch(&mut harness, [wheel(x, y, 0.0, Ended, Finger)]);
    assert!(!events.contains(&"scrollend"));
    assert!(harness.base().needs_wakeup_at().is_some());

    let events = dispatch(
        &mut harness,
        [
            wheel(x, y, -10.0, Started, Momentum),
            wheel(x, y, 0.0, Ended, Momentum),
        ],
    );
    assert_eq!(events.last(), Some(&"scrollend"));
}

#[test]
fn combined_touchpad_scroll_ends_without_waiting_for_separate_momentum() {
    use BlitzWheelPhase::*;
    let (mut harness, x, y) = wheel_harness();
    let events = dispatch(
        &mut harness,
        [
            wheel(x, y, -10.0, Started, BlitzWheelSource::Touchpad),
            wheel(x, y, 0.0, Ended, BlitzWheelSource::Touchpad),
        ],
    );
    assert_eq!(events.last(), Some(&"scrollend"));
}

#[test]
fn trackpad_scrollend_fires_after_lift_without_momentum() {
    use BlitzWheelPhase::*;
    use BlitzWheelSource::*;
    let (mut harness, x, y) = wheel_harness();

    dispatch(
        &mut harness,
        [
            wheel(x, y, -10.0, Started, Finger),
            wheel(x, y, 0.0, Ended, Finger),
        ],
    );
    assert!(harness.base().needs_wakeup_at().is_some());
    harness.base_mut().resolve_frame(at(0.0));
    harness.base_mut().resolve_frame(at(0.05));
    assert!(dispatch(&mut harness, []).is_empty());
    harness.base_mut().resolve_frame(at(0.1));
    assert_eq!(dispatch(&mut harness, []), ["scrollend"]);
}

#[test]
fn unphased_wheel_scrollend_fires_after_a_delay() {
    let (mut harness, x, y) = wheel_harness();

    let events = dispatch(
        &mut harness,
        [wheel(
            x,
            y,
            -10.0,
            BlitzWheelPhase::Moved,
            BlitzWheelSource::Unknown,
        )],
    );
    assert!(events.contains(&"scroll") && !events.contains(&"scrollend"));

    harness.base_mut().resolve_frame(at(0.0));
    assert_eq!(harness.base().needs_wakeup_at(), Some(at(0.5)));
    harness.base_mut().resolve_frame(at(0.4));
    assert!(dispatch(&mut harness, []).is_empty());
    harness.base_mut().resolve_frame(at(0.5));
    assert_eq!(dispatch(&mut harness, []), ["scrollend"]);
}

#[test]
fn touch_pan_scrollend_waits_for_the_finger_to_lift() {
    let mut harness = Harness::from_html(HTML);
    let (x, y) = harness.center_of("#scroller");
    let events = dispatch(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(touch_pointer_event(0, x, y))),
            UiEvent::untimed(UiEventData::PointerMove(touch_pointer_event(
                0,
                x,
                y - 20.0,
            ))),
            UiEvent::untimed(UiEventData::PointerMove(touch_pointer_event(
                0,
                x,
                y - 40.0,
            ))),
        ],
    );
    assert!(events.contains(&"scroll") && !events.contains(&"scrollend"));
}
