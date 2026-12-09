//! `scrollend` fires once a programmatic scroll has settled, after the final `scroll`
//! event, and only if the scroller moved. Viewport scrolls fire it at the document.

use blitz_dom::{Document, EventDriver, EventHandler, NodeId, ScrollBehavior};
use blitz_test_harness::Harness;
use blitz_traits::events::{DomEvent, EventState};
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
