use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{
    BlitzImeEvent, DomEvent, DomEventData, EventState, KeyState, UiEvent, UiEventData,
};
use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;
use keyboard_types::{Key, Modifiers, NamedKey};
use markup5ever::{LocalName, Namespace, QualName};

#[cfg(target_os = "macos")]
const ACTION: Modifiers = Modifiers::META;
#[cfg(not(target_os = "macos"))]
const ACTION: Modifiers = Modifiers::CONTROL;

fn key_down(key: Key, mods: Modifiers) -> UiEvent {
    UiEvent::untimed(UiEventData::KeyDown(key_event(
        key,
        KeyState::Pressed,
        mods,
    )))
}

fn shortcut(key: &str) -> [UiEvent; 2] {
    [
        UiEvent::untimed(UiEventData::KeyDown(key_event(
            Key::Character(key.into()),
            KeyState::Pressed,
            ACTION,
        ))),
        UiEvent::untimed(UiEventData::KeyUp(key_event(
            Key::Character(key.into()),
            KeyState::Released,
            ACTION,
        ))),
    ]
}

fn real_and_displayed(harness: &Harness) -> (String, String) {
    let input = harness.focused().unwrap();
    let doc = harness.base();
    let data = doc
        .get_node(input)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap();
    (data.text().into_owned(), data.editor.raw_text().to_string())
}

struct InputValueRecorder(Vec<String>);

impl EventHandler for &mut InputValueRecorder {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        if let DomEventData::Input(input) = &event.data {
            self.0.push(input.value.clone());
        }
    }
}

#[test]
fn password_masks_display_and_preserves_real_value() {
    let mut harness = Harness::from_html(
        r#"<html><body><input type="password" autofocus value="a🔑b"></body></html>"#,
    );
    assert_eq!(real_and_displayed(&harness), ("a🔑b".into(), "•••".into()));

    // Move to end and type a character; verify `input` event reports the real value.
    let mut recorder = InputValueRecorder(Vec::new());
    {
        let mut doc = harness.base_mut();
        let mut driver = EventDriver::new(&mut *doc, &mut recorder);
        driver.handle_ui_event(key_down(Key::Named(NamedKey::End), Modifiers::empty()));
        driver.handle_ui_event(key_down(Key::Character("!".into()), Modifiers::empty()));
    }
    assert_eq!(recorder.0, ["a🔑b!"]);
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑b!".into(), "••••".into())
    );

    // Move left twice (between '🔑' and 'b'), insert 'X', then forward-delete 'b'.
    harness.dispatch_recorded([
        key_down(Key::Named(NamedKey::ArrowLeft), Modifiers::empty()),
        key_down(Key::Named(NamedKey::ArrowLeft), Modifiers::empty()),
        key_down(Key::Character("X".into()), Modifiers::empty()),
        key_down(Key::Named(NamedKey::Delete), Modifiers::empty()),
    ]);
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑X!".into(), "••••".into())
    );

    // Paste replaces the current selection.
    harness.dispatch_recorded([
        key_down(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT),
        UiEvent::untimed(UiEventData::Paste("é".into())),
    ]);
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑é!".into(), "••••".into())
    );

    // IME preedit masks during composition, leaves real text unchanged if canceled, and commits cleanly.
    harness.dispatch_recorded([UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Preedit(
        "仮名".into(),
        Some((3, 6)),
    )))]);
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑é!".into(), "••••••".into())
    );
    harness.dispatch_recorded([UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Disabled))]);
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑é!".into(), "••••".into())
    );

    harness.dispatch_recorded([
        UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Preedit(
            "仮".into(),
            Some((3, 3)),
        ))),
        UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Commit("漢".into()))),
    ]);
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑é漢!".into(), "•••••".into())
    );
}

#[test]
fn password_blocks_copy_and_cut() {
    let mut harness = Harness::from_html(
        r#"<html><body><input type="password" autofocus value="secret"></body></html>"#,
    );

    harness.dispatch_recorded(shortcut("a"));
    let copy_events = harness.dispatch_recorded(shortcut("c"));
    assert!(!copy_events.iter().any(|e| e == "input"));

    let cut_events = harness.dispatch_recorded(shortcut("x"));
    assert!(!cut_events.iter().any(|e| e == "input"));
    assert_eq!(
        real_and_displayed(&harness),
        ("secret".into(), "••••••".into())
    );
}

#[test]
fn password_toggle_type_preserves_value_and_selection() {
    let mut harness = Harness::from_html(
        r#"<html><body><input type="password" autofocus value="a🔑bc"></body></html>"#,
    );
    let input = harness.focused().unwrap();

    // Select "🔑b" (byte range 1..6 in "a🔑bc").
    harness
        .base_mut()
        .set_text_input_selection_byte_range(input, 1, 6);
    assert_eq!(
        harness
            .base()
            .get_node(input)
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .selection_byte_range(),
        1..6
    );

    let type_attr = QualName::new(None, Namespace::from(""), LocalName::from("type"));

    // Toggle password -> text.
    {
        let mut doc = harness.base_mut();
        doc.mutate().set_attribute(input, type_attr.clone(), "text");
        doc.resolve_frame(Timestamp::ZERO);
    }
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑bc".into(), "a🔑bc".into())
    );
    assert_eq!(
        harness
            .base()
            .get_node(input)
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .selection_byte_range(),
        1..6
    );

    // Toggle text -> password.
    {
        let mut doc = harness.base_mut();
        doc.mutate().set_attribute(input, type_attr, "password");
        doc.resolve_frame(Timestamp::ZERO);
    }
    assert_eq!(
        real_and_displayed(&harness),
        ("a🔑bc".into(), "••••".into())
    );
    assert_eq!(
        harness
            .base()
            .get_node(input)
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .selection_byte_range(),
        1..6
    );
}
