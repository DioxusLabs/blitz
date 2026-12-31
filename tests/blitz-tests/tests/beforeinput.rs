use blitz_dom::{Document, EventDriver, EventHandler, NodeId};
use blitz_test_harness::Harness;
use blitz_traits::events::{
    BlitzBeforeInputEvent, BlitzImeEvent, BlitzInputType, BlitzKeyEvent, DomEvent, DomEventData,
    EventState, KeyState, UiEvent, UiEventData,
};
use dioxus_core::prelude::*;
use dioxus_html::InputType;
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};

fn key_down(key: Key, modifiers: Modifiers) -> UiEvent {
    let text = match &key {
        Key::Character(s) if modifiers.is_empty() || modifiers == Modifiers::SHIFT => {
            Some(s.as_str().into())
        }
        _ => None,
    };
    UiEvent::untimed(UiEventData::KeyDown(BlitzKeyEvent {
        key,
        code: Code::Unidentified,
        modifiers,
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: KeyState::Pressed,
        text,
    }))
}

fn value<D: Document>(harness: &Harness<D>) -> String {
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

struct RecordingHandler {
    prevent_beforeinput: bool,
    names: Vec<String>,
    before_inputs: Vec<BlitzBeforeInputEvent>,
}

impl RecordingHandler {
    fn new(prevent_beforeinput: bool) -> Self {
        Self {
            prevent_beforeinput,
            names: Vec::new(),
            before_inputs: Vec::new(),
        }
    }
}

impl EventHandler for &mut RecordingHandler {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        event_state: &mut EventState,
    ) {
        self.names.push(event.name().to_string());
        if let DomEventData::BeforeInput(data) = &event.data {
            self.before_inputs.push(data.clone());
            if self.prevent_beforeinput {
                event_state.prevent_default();
            }
        }
    }
}

fn dispatch(
    harness: &mut Harness,
    events: impl IntoIterator<Item = UiEvent>,
    prevent_beforeinput: bool,
) -> RecordingHandler {
    let mut handler = RecordingHandler::new(prevent_beforeinput);
    {
        let mut doc = harness.base_mut();
        let mut driver = EventDriver::new(&mut *doc, &mut handler);
        for event in events {
            driver.handle_ui_event(event);
        }
    }
    handler
}

#[test]
fn typing_dispatches_cancelable_beforeinput() {
    let mut harness =
        Harness::from_html(r#"<html><body><input autofocus value="hi"></body></html>"#);
    harness.dispatch_recorded([]);

    let allowed = dispatch(
        &mut harness,
        [key_down(Key::Character("!".into()), Modifiers::empty())],
        false,
    );
    assert_eq!(
        allowed.names,
        [
            "keydown",
            "keypress",
            "beforeinput",
            "input",
            "selectionchange"
        ]
    );
    assert_eq!(
        allowed.before_inputs,
        [BlitzBeforeInputEvent {
            input_type: BlitzInputType::InsertText,
            data: Some("!".into()),
            is_composing: false,
        }]
    );
    assert_eq!(value(&harness), "!hi");

    let prevented = dispatch(
        &mut harness,
        [key_down(Key::Character("?".into()), Modifiers::empty())],
        true,
    );
    assert_eq!(prevented.names, ["keydown", "keypress", "beforeinput"]);
    assert_eq!(value(&harness), "!hi");
}

#[test]
fn textarea_enter_dispatches_insert_line_break() {
    let mut harness =
        Harness::from_html(r#"<html><body><textarea autofocus>a</textarea></body></html>"#);
    harness.dispatch_recorded([]);

    let prevented = dispatch(
        &mut harness,
        [key_down(Key::Named(NamedKey::Enter), Modifiers::empty())],
        true,
    );
    assert_eq!(prevented.before_inputs.len(), 1);
    assert_eq!(
        prevented.before_inputs[0].input_type,
        BlitzInputType::InsertLineBreak
    );
    assert_eq!(prevented.before_inputs[0].data, None);
    assert_eq!(value(&harness), "a");

    let allowed = dispatch(
        &mut harness,
        [key_down(Key::Named(NamedKey::Enter), Modifiers::empty())],
        false,
    );
    assert_eq!(
        allowed.before_inputs[0].input_type,
        BlitzInputType::InsertLineBreak
    );
    assert_eq!(value(&harness), "\na");
}

#[test]
fn delete_paste_and_cut_dispatch_beforeinput() {
    let mut harness =
        Harness::from_html(r#"<html><body><input autofocus value="abc"></body></html>"#);
    harness.dispatch_recorded([key_down(Key::Named(NamedKey::End), Modifiers::empty())]);

    let backspace = || {
        if cfg!(target_os = "macos") {
            UiEvent::untimed(UiEventData::AppleStandardKeybinding(
                "deleteBackward:".into(),
            ))
        } else {
            key_down(Key::Named(NamedKey::Backspace), Modifiers::empty())
        }
    };

    let prevented_bs = dispatch(&mut harness, [backspace()], true);
    assert_eq!(
        prevented_bs.before_inputs[0].input_type,
        BlitzInputType::DeleteContentBackward
    );
    assert_eq!(value(&harness), "abc");

    let allowed_bs = dispatch(&mut harness, [backspace()], false);
    assert_eq!(
        allowed_bs.before_inputs[0].input_type,
        BlitzInputType::DeleteContentBackward
    );
    assert_eq!(value(&harness), "ab");

    let prevented_paste = dispatch(
        &mut harness,
        [UiEvent::untimed(UiEventData::Paste("XY".into()))],
        true,
    );
    assert_eq!(prevented_paste.names, ["paste", "beforeinput"]);
    assert_eq!(
        prevented_paste.before_inputs[0],
        BlitzBeforeInputEvent {
            input_type: BlitzInputType::InsertFromPaste,
            data: Some("XY".into()),
            is_composing: false,
        }
    );
    assert_eq!(value(&harness), "ab");

    let allowed_paste = dispatch(
        &mut harness,
        [UiEvent::untimed(UiEventData::Paste("XY".into()))],
        false,
    );
    assert_eq!(
        allowed_paste.names,
        ["paste", "beforeinput", "input", "selectionchange"]
    );
    assert_eq!(value(&harness), "abXY");

    let select_all = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    dispatch(
        &mut harness,
        [key_down(Key::Character("a".into()), select_all)],
        false,
    );
    let prevented_cut = dispatch(
        &mut harness,
        [key_down(Key::Character("x".into()), select_all)],
        true,
    );
    assert_eq!(
        prevented_cut.before_inputs[0].input_type,
        BlitzInputType::DeleteByCut
    );
    assert_eq!(value(&harness), "abXY");
}

#[test]
fn ime_commit_beforeinput_is_not_cancelable() {
    let mut harness = Harness::from_html("<html><body><input autofocus></body></html>");
    harness.dispatch_recorded([]);

    let handler = dispatch(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Preedit(
                "に".into(),
                Some((0, 3)),
            ))),
            UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Commit("日".into()))),
        ],
        true,
    );
    assert_eq!(handler.before_inputs.len(), 1);
    assert_eq!(
        handler.before_inputs[0],
        BlitzBeforeInputEvent {
            input_type: BlitzInputType::InsertCompositionText,
            data: Some("日".into()),
            is_composing: true,
        }
    );
    assert_eq!(value(&harness), "日");
}

#[test]
fn dioxus_onbeforeinput_receives_data_and_can_prevent_default() {
    fn app() -> Element {
        let mut seen = use_signal(String::new);
        rsx! {
            input {
                autofocus: true,
                value: "hi",
                onbeforeinput: move |event| {
                    let data = event.data();
                    seen.set(format!(
                        "{:?}|{:?}|{}|{}",
                        data.input_type(),
                        data.data(),
                        data.is_composing(),
                        data.value()
                    ));
                    if data.data().as_deref() == Some("x") {
                        event.prevent_default();
                    }
                },
            }
            div { id: "seen", "{seen}" }
        }
    }

    let mut harness = Harness::from_component(app);
    harness.dispatch(key_down(Key::Character("x".into()), Modifiers::empty()));
    harness.pump();
    assert_eq!(
        harness.text_content("#seen"),
        format!("{:?}|Some(\"x\")|false|hi", InputType::InsertText)
    );
    assert_eq!(value(&harness), "hi");

    harness.dispatch(key_down(Key::Character("!".into()), Modifiers::empty()));
    harness.pump();
    assert_eq!(value(&harness), "!hi");
}
