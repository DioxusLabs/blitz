//! A script that cancels `pointerdown` stops its effects, such as selecting text, but the
//! document still sees the press: it counts towards a double click.

use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler, NodeId};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::mouse_pointer_event;
use blitz_traits::events::{DomEvent, DomEventData, EventState, UiEvent, UiEventData};
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;

use std::sync::Arc;
use std::time::Duration;

/// Cancels every `pointerdown` and records the names of the events it sees.
#[derive(Default)]
struct CancelPointerDown {
    events: Vec<String>,
}

impl EventHandler for &mut CancelPointerDown {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        event_state: &mut EventState,
    ) {
        self.events.push(event.name().to_string());
        if matches!(event.data, DomEventData::PointerDown(_)) {
            event_state.prevent_default();
        }
    }
}

#[test]
fn a_cancelled_pointerdown_counts_towards_a_double_click_without_selecting() {
    let mut doc = HtmlDocument::from_html(
        r#"<html><body style="margin:0"><div style="font-size:40px">Some text</div></body></html>"#,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 100, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let mut handler = CancelPointerDown::default();
    let mut driver = EventDriver::new(&mut doc, &mut handler);
    let event = mouse_pointer_event(50.0, 20.0);
    // All clicks land in the same frame, but input time separates them into two pairs.
    for time in [0, 100, 700, 800] {
        let timestamp = Timestamp::from_duration(Duration::from_millis(time));
        driver.handle_ui_event(UiEvent::new(
            UiEventData::PointerDown(event.clone()),
            timestamp,
        ));
        driver.handle_ui_event(UiEvent::new(
            UiEventData::PointerUp(event.clone()),
            timestamp,
        ));
    }

    assert_eq!(
        handler
            .events
            .iter()
            .filter(|name| name.as_str() == "dblclick")
            .count(),
        2
    );
    assert!(!doc.has_text_selection());
}
