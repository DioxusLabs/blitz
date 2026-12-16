use std::sync::{Arc, Mutex};

use blitz_dom::Document;
use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{KeyState, UiEvent, UiEventData};
use blitz_traits::shell::{ClipboardError, ShellProvider};
use dioxus_core::prelude::*;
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

fn value(harness: &Harness<impl Document>) -> String {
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
fn paste_dispatches_on_all_targets_but_only_edits_a_focused_text_input() {
    let mut harness = Harness::from_html("<html><body><input autofocus></body></html>");
    let input = harness.focused().unwrap();
    let events = harness.dispatch_recorded([UiEvent::untimed(UiEventData::Paste(
        "from clipboard".into(),
    ))]);
    assert_eq!(events, ["paste", "beforeinput", "input", "selectionchange"]);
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
    assert_eq!(
        harness.dispatch_recorded([UiEvent::untimed(UiEventData::Paste("ignored".into()))]),
        ["paste"]
    );
    let mut harness =
        Harness::from_html("<html><body><button autofocus>Button</button></body></html>");
    assert_eq!(harness.focused(), Some(harness.node("button")));
    assert_eq!(
        harness.dispatch_recorded([UiEvent::untimed(UiEventData::Paste("ignored".into()))]),
        ["paste"]
    );
}

#[derive(Default)]
struct RecordingClipboard {
    writes: Mutex<Vec<String>>,
}

impl ShellProvider for RecordingClipboard {
    fn set_clipboard_text(&self, text: String) -> Result<(), ClipboardError> {
        self.writes.lock().unwrap().push(text);
        Ok(())
    }
}

#[test]
fn copy_dispatches_no_input_and_cut_only_when_it_removes_text() {
    let mut harness =
        Harness::from_html(r#"<html><body><input autofocus value="hello"></body></html>"#);
    let shell = Arc::new(RecordingClipboard::default());
    harness.base_mut().set_shell_provider(shell.clone());

    // Nothing selected: copy and cut leave the value alone.
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("c"))), 0);
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("x"))), 0);
    assert_eq!(value(&harness), "hello");
    assert!(shell.writes.lock().unwrap().is_empty());

    // Everything selected: copy still isn't an edit, cut is one.
    harness.dispatch_recorded(shortcut("a"));
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("c"))), 0);
    assert_eq!(value(&harness), "hello");
    assert_eq!(inputs(&harness.dispatch_recorded(shortcut("x"))), 1);
    assert_eq!(value(&harness), "");
    assert_eq!(*shell.writes.lock().unwrap(), ["hello", "hello"]);
}

#[test]
fn copy_defaults_to_the_document_selection_without_a_focused_input() {
    let mut harness = Harness::from_html(r#"<p id="text">Document text</p>"#);
    let shell = Arc::new(RecordingClipboard::default());
    harness.base_mut().set_shell_provider(shell.clone());
    let text = harness.node("#text");
    harness.base_mut().set_text_selection(text, 0, text, 8);
    let events = harness.dispatch_recorded(shortcut("c"));
    assert!(events.iter().any(|event| event == "copy"));
    assert_eq!(*shell.writes.lock().unwrap(), ["Document"]);
}

#[test]
fn dioxus_clipboard_listeners_can_override_copy_and_cut_and_cancel_paste() {
    fn app() -> Element {
        let mut seen = use_signal(String::new);
        rsx! {
            div {
                oncopy: |event| {
                    event.data().data_transfer().set_data("text/plain", "custom copy").unwrap();
                    event.prevent_default();
                },
                oncut: |event| {
                    event.data().data_transfer().set_data("text/plain", "custom cut").unwrap();
                    event.prevent_default();
                },
                onpaste: move |event| {
                    let transfer = event.data().data_transfer();
                    assert!(transfer.set_data("text/plain", "ignored").is_err());
                    seen.set(transfer.get_as_text().unwrap());
                    event.prevent_default();
                },
                input { autofocus: true, value: "hello" }
            }
            div { id: "seen", "{seen}" }
        }
    }

    let mut harness = Harness::from_component(app);
    let shell = Arc::new(RecordingClipboard::default());
    harness.base_mut().set_shell_provider(shell.clone());
    for event in shortcut("a")
        .into_iter()
        .chain(shortcut("c"))
        .chain(shortcut("x"))
    {
        harness.dispatch(event);
    }
    assert_eq!(value(&harness), "hello");
    assert_eq!(*shell.writes.lock().unwrap(), ["custom copy", "custom cut"]);

    harness.dispatch(UiEvent::untimed(UiEventData::Paste("pasted text".into())));
    harness.pump();
    assert_eq!(harness.text_content("#seen"), "pasted text");
    assert_eq!(value(&harness), "hello");
}

#[test]
fn cancelling_beforeinput_for_cut_only_prevents_deletion() {
    fn app() -> Element {
        rsx! {
            input {
                autofocus: true,
                value: "hello",
                onbeforeinput: |event| event.prevent_default(),
            }
        }
    }

    let mut harness = Harness::from_component(app);
    let shell = Arc::new(RecordingClipboard::default());
    harness.base_mut().set_shell_provider(shell.clone());
    for event in shortcut("a").into_iter().chain(shortcut("x")) {
        harness.dispatch(event);
    }
    assert_eq!(value(&harness), "hello");
    assert_eq!(*shell.writes.lock().unwrap(), ["hello"]);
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
