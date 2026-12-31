use std::sync::{Arc, Mutex};

use blitz_dom::{BaseDocument, Document, EventDriver, EventHandler, NodeId};
use blitz_test_harness::{Harness, mouse_pointer_event};
use blitz_traits::events::{
    DomEvent, DomEventData, DomEventKind, EventState, UiEvent, UiEventData,
};
use dioxus_core::prelude::*;

#[derive(Default)]
struct ResetRecorder {
    prevent: bool,
    targets: Vec<NodeId>,
}

impl EventHandler for &mut ResetRecorder {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        state: &mut EventState,
    ) {
        if let DomEventData::Reset(_) = event.data {
            assert_eq!(event.name(), "reset");
            assert_eq!(event.data.kind(), DomEventKind::Reset);
            assert_eq!(
                event.data.discriminant(),
                DomEventKind::Reset.discriminant()
            );
            assert!(event.bubbles && event.cancelable && event.is_trusted());
            assert_eq!(chain.first(), Some(&event.target));
            assert!(chain.len() > 1);
            self.targets.push(event.target);
            if self.prevent {
                state.prevent_default();
            }
        }
    }
}

fn click(harness: &mut Harness, recorder: &mut ResetRecorder, x: f32) {
    let mut doc = harness.base_mut();
    let mut driver = EventDriver::new(&mut *doc, recorder);
    let ev = mouse_pointer_event(x, 20.0);
    driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(ev.clone())));
    driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(ev)));
}

fn node_id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

fn set_text(doc: &mut BaseDocument, selector: &str, text: &str) {
    let id = node_id(doc, selector);
    doc.get_node_mut(id)
        .unwrap()
        .element_data_mut()
        .unwrap()
        .text_input_data_mut()
        .unwrap()
        .editor
        .set_text(text);
}

fn text<'a>(doc: &'a BaseDocument, selector: &str) -> &'a str {
    doc.get_node(node_id(doc, selector))
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
        .editor
        .raw_text()
}

fn checked(doc: &BaseDocument, selector: &str) -> bool {
    doc.get_node(node_id(doc, selector))
        .unwrap()
        .element_data()
        .unwrap()
        .checkbox_input_checked()
        .unwrap()
}

#[test]
fn reset_button_and_input_dispatch_on_the_form_before_default_action() {
    let mut harness = Harness::from_html(
        r#"<form id="f">
            <input id="text" value="default">
            <input id="blank">
            <textarea id="area" value="ignored">original</textarea>
            <input id="check" type="checkbox" checked>
            <input id="first" type="radio" name="choice" checked>
            <input id="second" type="radio" name="choice">
            <button type="ReSeT" style="position:fixed;left:0;top:0;width:80px;height:40px">Reset</button>
        </form>
        <input id="external" form="f" value="external default">
        <input id="unowned" value="unowned default">
        <input type="RESET" form="f" value="Reset"
            style="position:fixed;left:100px;top:0;width:80px;height:40px">"#,
    );
    let form = node_id(&harness.base(), "#f");
    for selector in ["#text", "#blank", "#area", "#external", "#unowned"] {
        set_text(&mut harness.base_mut(), selector, "edited");
    }
    harness.click("#check");
    harness.click("#second");
    assert!(!checked(&harness.base(), "#check"));
    assert!(!checked(&harness.base(), "#first"));
    assert!(checked(&harness.base(), "#second"));

    let mut recorder = ResetRecorder {
        prevent: true,
        ..Default::default()
    };
    click(&mut harness, &mut recorder, 20.0);
    assert_eq!(recorder.targets, [form]);
    assert_eq!(text(&harness.base(), "#text"), "edited");
    assert!(!checked(&harness.base(), "#check"));

    recorder.prevent = false;
    click(&mut harness, &mut recorder, 120.0);
    assert_eq!(recorder.targets, [form, form]);
    let doc = harness.base();
    assert_eq!(text(&doc, "#text"), "default");
    assert_eq!(text(&doc, "#blank"), "");
    assert_eq!(text(&doc, "#area"), "original");
    assert_eq!(text(&doc, "#external"), "external default");
    assert_eq!(text(&doc, "#unowned"), "edited");
    assert!(checked(&doc, "#check"));
    assert!(checked(&doc, "#first"));
    assert!(!checked(&doc, "#second"));
}

#[test]
fn reset_skips_dropped_and_detached_controls() {
    let mut harness = Harness::from_html(
        r#"<form id="f">
            <input id="dropped">
            <input id="detached" type="checkbox" checked>
        </form>"#,
    );
    let mut doc = harness.base_mut();
    let form = node_id(&doc, "#f");
    let dropped = node_id(&doc, "#dropped");
    let detached = node_id(&doc, "#detached");
    doc.get_node_mut(detached)
        .unwrap()
        .element_data_mut()
        .unwrap()
        .set_checkbox_input_checked(false);
    {
        let mut mutator = doc.mutate();
        mutator.remove_and_drop_node(dropped);
        mutator.remove_node(detached);
    }

    doc.reset_form(form);

    let checkbox = doc.get_node(detached).unwrap().element_data().unwrap();
    assert_eq!(checkbox.checkbox_input_checked(), Some(false));
}

#[test]
fn reset_requires_an_enabled_control_with_a_form_owner() {
    let mut harness = Harness::from_html(
        r#"<form id="f">
            <button type="reset" disabled style="position:fixed;left:0;top:0;width:80px;height:40px">Disabled</button>
            <button type="reset" style="position:fixed;left:100px;top:0;width:80px;height:40px">Reset</button>
        </form>
        <button type="reset" style="position:fixed;left:200px;top:0;width:80px;height:40px">No owner</button>"#,
    );
    let mut recorder = ResetRecorder::default();
    click(&mut harness, &mut recorder, 20.0);
    click(&mut harness, &mut recorder, 220.0);
    assert!(recorder.targets.is_empty());

    click(&mut harness, &mut recorder, 120.0);
    assert_eq!(recorder.targets, [node_id(&harness.base(), "#f")]);
}

#[test]
fn dioxus_onreset_receives_form_data_and_can_cancel_the_reset() {
    fn app(values: Arc<Mutex<Vec<FormValue>>>) -> Element {
        rsx! {
            form {
                onreset: move |event| {
                    event.prevent_default();
                    values.lock().unwrap().extend(event.values().into_iter().map(|(_, value)| value));
                },
                input { id: "text", name: "text", value: "default" }
                input { id: "reset", name: "reset", r#type: "reset", value: "Reset" }
            }
        }
    }

    let values = Arc::new(Mutex::new(Vec::new()));
    let vdom = VirtualDom::new_with_props(app, values.clone());
    let mut harness = Harness::from_vdom(vdom, Default::default());
    set_text(&mut harness.base_mut(), "#text", "edited");
    harness.click("#reset");

    assert_eq!(*values.lock().unwrap(), [FormValue::Text("edited".into())]);
    assert_eq!(text(&harness.base(), "#text"), "edited");
}
