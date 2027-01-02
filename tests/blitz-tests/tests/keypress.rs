use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{DomEvent, EventState, KeyState, UiEvent, UiEventData};
use blitz_traits::node_id::NodeId;
use keyboard_types::{Key, Modifiers, NamedKey};

fn key_down(key: Key) -> UiEvent {
    UiEvent::untimed(UiEventData::KeyDown(key_event(
        key,
        KeyState::Pressed,
        Modifiers::empty(),
    )))
}

fn value(harness: &Harness) -> String {
    let input = harness.focused().unwrap();
    harness
        .base()
        .get_node(input)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
        .editor
        .text()
        .to_string()
}

/// Records the events it sees and prevents the default action of the named one
struct PreventingHandler {
    prevented: &'static str,
    events: Vec<String>,
}

impl EventHandler for &mut PreventingHandler {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        event_state: &mut EventState,
    ) {
        self.events.push(event.name().to_string());
        if event.name() == self.prevented {
            event_state.prevent_default();
        }
    }
}

fn type_a_preventing(prevented: &'static str) -> (Vec<String>, String) {
    let mut harness = Harness::from_html("<html><body><input autofocus></body></html>");
    harness.dispatch_recorded([]);
    let mut handler = PreventingHandler {
        prevented,
        events: Vec::new(),
    };
    {
        let mut doc = harness.base_mut();
        EventDriver::new(&mut *doc, &mut handler)
            .handle_ui_event(key_down(Key::Character("a".into())));
    }
    (handler.events, value(&harness))
}

#[test]
fn keypress_fires_for_character_keys_only() {
    let mut harness = Harness::from_html("<html><body><input autofocus></body></html>");
    let events = harness.dispatch_recorded([key_down(Key::Character("a".into()))]);
    assert_eq!(
        events,
        [
            "keydown",
            "keypress",
            "beforeinput",
            "input",
            "selectionchange"
        ]
    );
    assert_eq!(value(&harness), "a");

    let events = harness.dispatch_recorded([key_down(Key::Named(NamedKey::ArrowLeft))]);
    #[cfg(target_os = "macos")]
    {
        assert_eq!(events, ["keydown"]);
        let events = harness.dispatch_recorded([UiEvent::untimed(
            UiEventData::AppleStandardKeybinding("moveLeft:".into()),
        )]);
        assert_eq!(events, ["selectionchange"]);
    }
    #[cfg(not(target_os = "macos"))]
    assert_eq!(events, ["keydown", "selectionchange"]);
}

#[test]
fn preventing_keydown_suppresses_keypress() {
    let (events, value) = type_a_preventing("keydown");
    assert_eq!(events, ["keydown"]);
    assert_eq!(value, "");
}

#[test]
fn preventing_keypress_blocks_insertion() {
    let (events, value) = type_a_preventing("keypress");
    assert_eq!(events, ["keydown", "keypress"]);
    assert_eq!(value, "");
}
