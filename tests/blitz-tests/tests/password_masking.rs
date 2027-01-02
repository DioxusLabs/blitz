use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{
    BlitzImeEvent, DomEvent, DomEventData, EventState, KeyState, UiEvent, UiEventData,
};
use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;
use keyboard_types::{Key, Modifiers, NamedKey};
use markup5ever::{LocalName, Namespace, QualName};
use std::range::Range;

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

fn named(key: NamedKey) -> UiEvent {
    key_down(Key::Named(key), Modifiers::empty())
}

fn move_left() -> UiEvent {
    #[cfg(target_os = "macos")]
    {
        UiEvent::untimed(UiEventData::AppleStandardKeybinding("moveLeft:".into()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        named(NamedKey::ArrowLeft)
    }
}

fn move_right() -> UiEvent {
    #[cfg(target_os = "macos")]
    {
        UiEvent::untimed(UiEventData::AppleStandardKeybinding("moveRight:".into()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        named(NamedKey::ArrowRight)
    }
}

fn select_left() -> UiEvent {
    #[cfg(target_os = "macos")]
    {
        UiEvent::untimed(UiEventData::AppleStandardKeybinding(
            "moveLeftAndModifySelection:".into(),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        key_down(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT)
    }
}

fn delete_forward() -> UiEvent {
    #[cfg(target_os = "macos")]
    {
        UiEvent::untimed(UiEventData::AppleStandardKeybinding(
            "deleteForward:".into(),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        named(NamedKey::Delete)
    }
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

fn password_input(value: &str) -> Harness {
    Harness::from_html(&format!(
        r#"<html><body><input type="password" autofocus value="{value}"></body></html>"#
    ))
}

/// The value of the focused input, the text it displays, and its selection in the value.
fn state(harness: &Harness) -> (String, String, Range<usize>) {
    let input = harness.focused().unwrap();
    let doc = harness.base();
    let editor = &doc
        .get_node(input)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
        .editor;
    (
        editor.text().into_owned(),
        editor.displayed_text().to_string(),
        editor.selection_range(),
    )
}

fn value_and_displayed(harness: &Harness) -> (String, String) {
    let (value, displayed, _) = state(harness);
    (value, displayed)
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
fn password_displays_bullets_and_keeps_its_value() {
    let mut harness = password_input("a🔑b");
    assert_eq!(value_and_displayed(&harness), ("a🔑b".into(), "•••".into()));

    // The `input` event reports the value, not the bullets.
    let mut recorder = InputValueRecorder(Vec::new());
    {
        let mut doc = harness.base_mut();
        let mut driver = EventDriver::new(&mut *doc, &mut recorder);
        driver.handle_ui_event(named(NamedKey::End));
        driver.handle_ui_event(key_down(Key::Character("!".into()), Modifiers::empty()));
    }
    assert_eq!(recorder.0, ["a🔑b!"]);
    assert_eq!(
        value_and_displayed(&harness),
        ("a🔑b!".into(), "••••".into())
    );

    // Between '🔑' and 'b': insert 'X', then forward-delete 'b'.
    harness.dispatch_recorded([
        move_left(),
        move_left(),
        key_down(Key::Character("X".into()), Modifiers::empty()),
        delete_forward(),
    ]);
    assert_eq!(
        value_and_displayed(&harness),
        ("a🔑X!".into(), "••••".into())
    );

    // Pasting replaces the selection.
    harness.dispatch_recorded([
        select_left(),
        UiEvent::untimed(UiEventData::Paste("é".into())),
    ]);
    assert_eq!(
        value_and_displayed(&harness),
        ("a🔑é!".into(), "••••".into())
    );
}

#[test]
fn password_ime_preedit_is_masked_and_kept_out_of_the_value() {
    let mut harness = password_input("ab");
    harness.dispatch_recorded([named(NamedKey::Home), move_right()]);

    let preedit = |text: &str, cursor| {
        UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Preedit(
            text.into(),
            Some(cursor),
        )))
    };

    harness.dispatch_recorded([preedit("仮名", (3, 6))]);
    assert_eq!(
        state(&harness),
        ("ab".into(), "••••".into(), Range::from(1..1))
    );

    // Cancelling leaves the value as it was.
    harness.dispatch_recorded([UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Disabled))]);
    assert_eq!(
        state(&harness),
        ("ab".into(), "••".into(), Range::from(1..1))
    );

    harness.dispatch_recorded([
        preedit("仮", (3, 3)),
        UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Commit("漢".into()))),
    ]);
    assert_eq!(
        state(&harness),
        ("a漢b".into(), "•••".into(), Range::from(4..4))
    );

    // Starting to compose replaces the selection, in the value too.
    harness.dispatch_recorded(shortcut("a"));
    harness.dispatch_recorded([preedit("仮", (3, 3))]);
    assert_eq!(state(&harness), ("".into(), "•".into(), Range::from(0..0)));
}

#[test]
fn password_has_one_bullet_per_grapheme_cluster() {
    // A family emoji is five characters, and a letter with a combining accent is two.
    let mut harness = password_input("👨‍👩‍👧xe\u{301}");
    assert_eq!(state(&harness).1, "•••");

    // The caret cannot stop inside a cluster, and deleting removes all of it.
    harness.dispatch_recorded([
        named(NamedKey::Home),
        move_right(),
        key_down(Key::Character("y".into()), Modifiers::empty()),
    ]);
    assert_eq!(state(&harness).0, "👨‍👩‍👧yxe\u{301}");

    harness.dispatch_recorded([named(NamedKey::Home), delete_forward()]);
    assert_eq!(
        value_and_displayed(&harness),
        ("yxe\u{301}".into(), "•••".into())
    );

    let input = harness.focused().unwrap();
    harness.base_mut().with_text_input(input, |mut driver| {
        driver.move_to_text_end();
        driver.backdelete();
    });
    assert_eq!(value_and_displayed(&harness), ("yx".into(), "••".into()));
}

#[test]
fn password_is_a_single_word() {
    let mut harness = password_input("abc def ghi");
    let input = harness.focused().unwrap();

    harness.base_mut().with_text_input(input, |mut driver| {
        driver.move_to_text_end();
        driver.move_left();
        driver.move_word_left();
    });
    assert_eq!(state(&harness).2, Range::from(0..0));

    harness.base_mut().with_text_input(input, |mut driver| {
        driver.move_right();
        driver.select_word_right();
    });
    assert_eq!(state(&harness).2, Range::from(1..11));

    harness.base_mut().with_text_input(input, |mut driver| {
        driver.move_to_text_end();
        driver.move_left();
        driver.backdelete_word();
    });
    assert_eq!(value_and_displayed(&harness), ("i".into(), "•".into()));
}

#[test]
fn password_edited_through_the_document_stays_masked() {
    let mut harness = password_input("secret");
    let input = harness.focused().unwrap();

    harness.base_mut().with_text_input(input, |mut driver| {
        driver.select_byte_range(1, 5);
        driver.insert_or_replace_selection("🔑");
    });
    assert_eq!(
        state(&harness),
        ("s🔑t".into(), "•••".into(), Range::from(5..5))
    );

    harness.dispatch_recorded([key_down(Key::Character("!".into()), Modifiers::empty())]);
    assert_eq!(
        value_and_displayed(&harness),
        ("s🔑!t".into(), "••••".into())
    );
}

#[test]
fn password_cannot_be_copied_or_cut() {
    let mut harness = password_input("secret");
    let input = harness.focused().unwrap();

    harness.dispatch_recorded(shortcut("a"));
    assert_eq!(state(&harness).2, Range::from(0..6));
    let mut selected_text = Some(String::new());
    harness.base_mut().with_text_input(input, |driver| {
        selected_text = driver.editor().selected_text().map(str::to_owned);
    });
    assert_eq!(selected_text, None);

    let events = harness.dispatch_recorded(shortcut("c"));
    assert!(!events.iter().any(|e| e == "input"));
    let events = harness.dispatch_recorded(shortcut("x"));
    assert!(!events.iter().any(|e| e == "input"));
    assert_eq!(
        value_and_displayed(&harness),
        ("secret".into(), "••••••".into())
    );
}

#[test]
fn changing_type_keeps_value_and_selection() {
    let mut harness = password_input("a🔑bc");
    let input = harness.focused().unwrap();
    let type_attr = QualName::new(None, Namespace::from(""), LocalName::from("type"));

    // Select "🔑b".
    harness
        .base_mut()
        .with_text_input(input, |mut driver| driver.select_byte_range(1, 6));
    assert_eq!(
        state(&harness),
        ("a🔑bc".into(), "••••".into(), Range::from(1..6))
    );

    {
        let mut doc = harness.base_mut();
        doc.mutate().set_attribute(input, type_attr.clone(), "text");
        doc.resolve_frame(Timestamp::ZERO);
    }
    assert_eq!(
        state(&harness),
        ("a🔑bc".into(), "a🔑bc".into(), Range::from(1..6))
    );

    {
        let mut doc = harness.base_mut();
        doc.mutate().set_attribute(input, type_attr, "password");
        doc.resolve_frame(Timestamp::ZERO);
    }
    assert_eq!(
        state(&harness),
        ("a🔑bc".into(), "••••".into(), Range::from(1..6))
    );
}
