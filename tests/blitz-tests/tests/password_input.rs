//! `<input type="password">` lays out and paints a mask per character of its value, while its
//! value, `input` events and caret work as in any text input.

use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{DomEvent, DomEventData, EventState, KeyState, UiEvent, UiEventData};
use blitz_traits::node_id::NodeId;
use keyboard_types::{Key, Modifiers, NamedKey};
use markup5ever::{QualName, local_name, ns};
use std::cell::RefCell;
use std::rc::Rc;

const PAGE: &str = r#"<html><body style="margin:0">
    <input id="pw" type="password" value="ab" style="width:200px; height:20px;">
</body></html>"#;

/// The input's value, and the text its editor lays out and paints.
fn value_and_shown(harness: &Harness, selector: &str) -> (Option<String>, String) {
    let node_id = harness.node(selector);
    let doc = harness.base();
    let input = doc
        .get_node(node_id)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap();
    (
        input.masked_value().map(str::to_owned),
        input.editor.raw_text().to_owned(),
    )
}

/// The values the `input` events carry while `keys` are pressed.
fn input_event_values(harness: &mut Harness, keys: impl IntoIterator<Item = Key>) -> Vec<String> {
    #[derive(Clone, Default)]
    struct Handler(Rc<RefCell<Vec<String>>>);

    impl EventHandler for Handler {
        fn handle_event(
            &mut self,
            _chain: &[NodeId],
            event: &mut DomEvent,
            _doc: &mut dyn Document,
            _event_state: &mut EventState,
        ) {
            if let DomEventData::Input(data) = &event.data {
                self.0.borrow_mut().push(data.value.clone());
            }
        }
    }

    let values = Rc::new(RefCell::new(Vec::new()));
    {
        let mut doc = harness.base_mut();
        let mut driver = EventDriver::new(&mut *doc, Handler(Rc::clone(&values)));
        for key in keys {
            for state in [KeyState::Pressed, KeyState::Released] {
                let event = key_event(key.clone(), state, Modifiers::empty());
                let data = if state.is_pressed() {
                    UiEventData::KeyDown(event)
                } else {
                    UiEventData::KeyUp(event)
                };
                driver.handle_ui_event(UiEvent::untimed(data));
            }
        }
    }
    harness.pump();
    Rc::try_unwrap(values).unwrap().into_inner()
}

#[test]
fn masks_its_initial_value() {
    let harness = Harness::from_html(PAGE);
    assert_eq!(
        value_and_shown(&harness, "#pw"),
        (Some("ab".into()), "\u{2022}\u{2022}".into())
    );
}

#[test]
fn input_events_carry_the_typed_value() {
    let mut harness = Harness::from_html(PAGE);
    harness.click("#pw");
    harness.press(Key::Named(NamedKey::End));

    let values = input_event_values(
        &mut harness,
        [
            Key::Character("c".into()),
            Key::Character("d".into()),
            Key::Named(NamedKey::Backspace),
        ],
    );
    assert_eq!(values, ["abc", "abcd", "abc"]);
    assert_eq!(
        value_and_shown(&harness, "#pw"),
        (Some("abc".into()), "\u{2022}\u{2022}\u{2022}".into())
    );
}

#[test]
fn shows_its_value_once_it_is_a_text_input() {
    let mut harness = Harness::from_html(PAGE);
    let node_id = harness.node("#pw");
    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        mutator.set_attribute(
            node_id,
            QualName::new(None, ns!(), local_name!("type")),
            "text",
        );
    }
    harness.pump();
    assert_eq!(value_and_shown(&harness, "#pw"), (None, "ab".into()));

    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        mutator.set_attribute(
            node_id,
            QualName::new(None, ns!(), local_name!("type")),
            "password",
        );
    }
    harness.pump();
    assert_eq!(
        value_and_shown(&harness, "#pw"),
        (Some("ab".into()), "\u{2022}\u{2022}".into())
    );
}
