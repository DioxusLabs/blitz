use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{KeyState, UiEvent, UiEventData};
use keyboard_types::{Key, Modifiers, NamedKey};

// There are no pickers yet, so the date and time types show their value in a text field.

fn input(kind: &str, value: &str) -> Harness {
    Harness::from_html(&format!(
        r#"<html><body><input type="{kind}" autofocus value="{value}"></body></html>"#
    ))
}

fn value(harness: &Harness) -> String {
    let input = harness.focused().unwrap();
    let doc = harness.base();
    let data = doc.get_node(input).unwrap().element_data().unwrap();
    data.text_input_data().unwrap().editor.text().to_string()
}

fn key_down(key: Key) -> UiEvent {
    UiEvent::untimed(UiEventData::KeyDown(key_event(
        key,
        KeyState::Pressed,
        Modifiers::empty(),
    )))
}

#[test]
fn date_and_time_inputs_show_their_value() {
    for (kind, initial) in [
        ("date", "2027-01-01"),
        ("time", "13:45"),
        ("month", "2027-01"),
        ("week", "2026-W53"),
        ("datetime-local", "2027-01-01T13:45"),
    ] {
        let harness = input(kind, initial);
        assert_eq!(value(&harness), initial, "{kind}");

        let node = harness.focused().unwrap();
        let width = harness
            .base()
            .get_node(node)
            .unwrap()
            .final_layout()
            .size
            .width;
        assert!(width > 100.0, "{kind}: {width}");
    }
}

#[test]
fn date_input_can_be_edited_from_the_keyboard() {
    let mut harness = input("date", "2027-01-01");
    let events = harness.dispatch_recorded([
        key_down(Key::Named(NamedKey::End)),
        key_down(Key::Named(NamedKey::ArrowLeft)),
        key_down(Key::Named(NamedKey::Delete)),
        key_down(Key::Character("2".into())),
    ]);
    assert_eq!(value(&harness), "2027-01-02");
    assert!(events.iter().any(|e| e == "input"));
}
