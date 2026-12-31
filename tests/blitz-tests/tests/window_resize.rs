use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler, NodeId};
use blitz_html::HtmlDocument;
use blitz_traits::events::{
    BlitzWindowResizeEvent, DomEvent, DomEventData, DomEventKind, EventDispatchSource, EventState,
};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
struct WindowResizeRecorder(Rc<RefCell<Vec<BlitzWindowResizeEvent>>>);

impl EventHandler for WindowResizeRecorder {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        if let DomEventData::WindowResize(size) = event.data {
            let root = doc.inner().root_node().id;
            assert_eq!(chain, [root]);
            assert_eq!(event.target, root);
            assert_eq!(event.source, EventDispatchSource::UserAgent);
            assert_eq!(event.name(), "windowresize");
            assert_eq!(event.name().parse(), Ok(DomEventKind::WindowResize));
            assert_eq!(event.data.kind(), DomEventKind::WindowResize);
            assert_eq!(event.data.discriminant(), event.data.kind().discriminant());
            assert!(!event.bubbles);
            assert!(!event.cancelable);
            self.0.borrow_mut().push(size);
        }
    }
}

fn make_doc(viewport: Viewport) -> HtmlDocument {
    HtmlDocument::from_html(
        "<!doctype html><html><body></body></html>",
        DocumentConfig {
            viewport: Some(viewport),
            ..Default::default()
        },
    )
}

fn drain_window_resizes(doc: &mut HtmlDocument) -> Vec<BlitzWindowResizeEvent> {
    let recorder = WindowResizeRecorder::default();
    EventDriver::new(doc, recorder.clone()).flush_pending_events();
    recorder.0.take()
}

#[test]
fn window_resize_reports_inner_size_in_css_pixels() {
    let mut doc = make_doc(Viewport::new(800, 600, 1.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert!(drain_window_resizes(&mut doc).is_empty());

    doc.set_viewport(Viewport::new(900, 700, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(
        drain_window_resizes(&mut doc),
        [BlitzWindowResizeEvent {
            width: 450.0,
            height: 350.0,
        }]
    );

    doc.viewport_mut().set_zoom(2.0);
    doc.resolve_at_time_origin();
    assert_eq!(
        drain_window_resizes(&mut doc),
        [BlitzWindowResizeEvent {
            width: 225.0,
            height: 175.0,
        }]
    );
}

#[test]
fn initial_viewport_size_does_not_queue_window_resize() {
    let mut doc = make_doc(Viewport::default());
    doc.set_viewport(Viewport::new(800, 600, 1.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert!(drain_window_resizes(&mut doc).is_empty());

    doc.set_viewport(Viewport::default());
    doc.resolve_at_time_origin();
    assert_eq!(
        drain_window_resizes(&mut doc),
        [BlitzWindowResizeEvent {
            width: 0.0,
            height: 0.0,
        }]
    );

    doc.set_viewport(Viewport::new(900, 700, 1.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(
        drain_window_resizes(&mut doc),
        [BlitzWindowResizeEvent {
            width: 900.0,
            height: 700.0,
        }]
    );
}

#[test]
fn unchanged_css_size_does_not_queue_window_resize() {
    let mut doc = make_doc(Viewport::new(800, 600, 1.0, ColorScheme::Light));
    doc.resolve_at_time_origin();

    doc.set_viewport(Viewport::new(1600, 1200, 2.0, ColorScheme::Dark));
    doc.resolve_at_time_origin();
    assert!(drain_window_resizes(&mut doc).is_empty());

    doc.viewport_mut().window_size = (1400, 1000);
    doc.viewport_mut().window_size = (1600, 1200);
    doc.resolve_at_time_origin();
    assert!(drain_window_resizes(&mut doc).is_empty());
}

#[test]
fn queued_window_resizes_coalesce_to_latest_size() {
    let mut doc = make_doc(Viewport::new(800, 600, 1.0, ColorScheme::Light));
    doc.resolve_at_time_origin();

    doc.viewport_mut().window_size = (900, 700);
    doc.resolve_at_time_origin();
    doc.viewport_mut().window_size = (1000, 800);
    doc.resolve_at_time_origin();
    assert_eq!(
        drain_window_resizes(&mut doc),
        [BlitzWindowResizeEvent {
            width: 1000.0,
            height: 800.0,
        }]
    );
}
