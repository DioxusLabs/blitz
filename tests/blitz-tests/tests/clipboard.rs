use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{KeyState, UiEvent, UiEventData};
use keyboard_types::{Key, Modifiers};

#[cfg(target_os = "macos")]
const ACTION: Modifiers = Modifiers::META;
#[cfg(not(target_os = "macos"))]
const ACTION: Modifiers = Modifiers::CONTROL;

/// A shortcut's key down and key up.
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

fn inputs(events: &[String]) -> usize {
    events.iter().filter(|name| *name == "input").count()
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

#[test]
fn paste_dispatches_input_only_with_focused_text_input() {
    let mut harness = Harness::from_html("<html><body><input autofocus></body></html>");
    let input = harness.focused().unwrap();
    let events = harness.dispatch_recorded([UiEvent::untimed(UiEventData::Paste(
        "from clipboard".into(),
    ))]);
    assert_eq!(events, ["beforeinput", "input"]);
    assert_eq!(
        harness
            .base()
            .get_node(input)
            .unwrap()
            .element_data()
            .unwrap()
            .text_input_data()
            .unwrap()
            .editor
            .text(),
        "from clipboard"
    );
    let mut harness = Harness::from_html("<html><body><input></body></html>");
    assert!(
        harness
            .dispatch_recorded([UiEvent::untimed(UiEventData::Paste("ignored".into()))])
            .is_empty()
    );
    let mut harness =
        Harness::from_html("<html><body><button autofocus>Button</button></body></html>");
    assert_eq!(harness.focused(), Some(harness.node("button")));
    assert!(
        harness
            .dispatch_recorded([UiEvent::untimed(UiEventData::Paste("ignored".into()))])
            .is_empty()
    );
}

#[test]
fn copy_dispatches_no_input_and_cut_only_when_it_removes_text() {
    let mut harness =
        Harness::from_html(r#"<html><body><input autofocus value="hello"></body></html>"#);

    // Nothing selected: copy and cut leave the value alone.
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("c"))), 0);
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("x"))), 0);
    assert_eq!(value(&harness), "hello");

    // Everything selected: copy still isn't an edit, cut is one.
    harness.dispatch_recorded(shortcut("a"));
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("c"))), 0);
    assert_eq!(value(&harness), "hello");
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("x"))), 1);
    assert_eq!(value(&harness), "");
}

#[test]
fn paste_reaches_text_input_focused_in_sub_document() {
    let mut child = Harness::from_html(
        r#"<html><body style="margin:0"><textarea style="width:200px;height:50px"></textarea></body></html>"#,
    );
    child.pump();
    let textarea = child.node("textarea");
    let mut harness = Harness::from_html(
        r#"<html><body style="margin:0"><div id="host" style="width:300px;height:100px"></div></body></html>"#,
    );
    let host = harness.node("#host");
    harness
        .base_mut()
        .set_sub_document(host, Box::new(child.into_inner()));
    harness.pump();

    harness.click_at(10.0, 10.0);
    assert_eq!(harness.focused(), Some(host));
    harness.dispatch(UiEvent::untimed(UiEventData::Paste(
        "from clipboard".into(),
    )));

    let base = harness.base();
    let child = base.subdoc(host).unwrap().inner();
    assert_eq!(child.get_focussed_node_id(), Some(textarea));
    let text = child
        .get_node(textarea)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
        .editor
        .text()
        .to_string();
    assert_eq!(text, "from clipboard");
}
