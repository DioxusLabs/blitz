use std::sync::{Arc, Mutex};

use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler, NodeId};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::{key_event, mouse_pointer_event};
use blitz_traits::events::{DomEvent, DomEventData, EventState, KeyState, UiEvent, UiEventData};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use dioxus_core::prelude::*;
use dioxus_native_dom::DioxusDocument;
use keyboard_types::{Key, Modifiers, NamedKey};

#[derive(Default)]
struct RecordingNav {
    navigations: Mutex<Vec<String>>,
}

impl RecordingNav {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.navigations.lock().unwrap())
    }
}

impl NavigationProvider for RecordingNav {
    fn navigate_to(&self, options: NavigationOptions) {
        self.navigations
            .lock()
            .unwrap()
            .push(options.url.to_string());
    }
}

struct SubmitRecorder {
    prevent: bool,
    seen: Vec<(NodeId, Option<NodeId>, bool, bool)>,
}

impl EventHandler for &mut SubmitRecorder {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        event_state: &mut EventState,
    ) {
        if let DomEventData::Submit(data) = &event.data {
            self.seen.push((
                event.target,
                data.submitter,
                event.bubbles,
                event.cancelable,
            ));
            if self.prevent {
                event_state.prevent_default();
            }
        }
    }
}

struct DoubleClicks(usize);

impl EventHandler for &mut DoubleClicks {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        if let DomEventData::DoubleClick(_) = &event.data {
            self.0 += 1;
        }
    }
}

fn html_doc(html: &str, nav: Arc<RecordingNav>) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            base_url: Some("https://example.com/".into()),
            viewport: Some(Viewport::new(400, 200, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            navigation_provider: Some(nav),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

fn click_at(driver: &mut EventDriver<'_, &mut SubmitRecorder>, x: f32, y: f32) {
    let ev = mouse_pointer_event(x, y);
    driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(ev.clone())));
    driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(ev)));
}

fn key_enter() -> UiEvent {
    UiEvent::untimed(UiEventData::KeyDown(key_event(
        Key::Named(NamedKey::Enter),
        KeyState::Pressed,
        Modifiers::empty(),
    )))
}

#[test]
fn submitter_overrides_reach_the_navigation_provider() {
    let nav = Arc::new(RecordingNav::default());
    let doc = html_doc(
        r#"<form id="f" action="/default" method="post">
            <input name="q" value="blitz">
            <button id="btn" formaction="/button" formmethod="get">Go</button>
            <input id="send" type="submit" name="pick" value="send" formaction="/input" formmethod="get">
            <input type="submit" name="pick" value="other">
        </form>"#,
        nav.clone(),
    );
    let form = doc.query_selector("#f").unwrap().unwrap();
    for selector in ["#btn", "#send"] {
        let submitter = doc.query_selector(selector).unwrap().unwrap();
        doc.submit_form(form, submitter);
    }
    assert_eq!(
        nav.take(),
        [
            "https://example.com/button?q=blitz",
            "https://example.com/input?q=blitz&pick=send",
        ]
    );
}

#[test]
fn only_submit_controls_submit_the_form_on_click() {
    let nav = Arc::new(RecordingNav::default());
    let mut doc = html_doc(
        r#"<form id="f" action="/default" method="post">
            <button type="button" style="position:fixed;left:0;top:0;width:80px;height:40px">Button</button>
            <input id="image" type="IMAGE" formaction="/image" formmethod="get"
                style="position:fixed;left:100px;top:0;width:80px;height:40px">
        </form>"#,
        nav.clone(),
    );
    let form = doc.query_selector("#f").unwrap().unwrap();
    let image = doc.query_selector("#image").unwrap().unwrap();
    let mut recorder = SubmitRecorder {
        prevent: false,
        seen: Vec::new(),
    };
    {
        let mut driver = EventDriver::new(&mut doc, &mut recorder);
        click_at(&mut driver, 20.0, 20.0);
    }
    assert!(recorder.seen.is_empty());
    assert!(nav.take().is_empty());

    {
        let mut driver = EventDriver::new(&mut doc, &mut recorder);
        click_at(&mut driver, 120.0, 20.0);
    }
    assert_eq!(recorder.seen, [(form, Some(image), true, true)]);
    assert_eq!(nav.take(), ["https://example.com/image?"]);
}

#[test]
fn submit_button_click_dispatches_cancelable_submit_event() {
    let html = r#"<html><body style="margin:0">
        <form id="f" action="/search">
            <input name="q" value="hello">
            <button id="btn" type="submit" style="position:fixed;left:0;top:0;width:80px;height:40px">Go</button>
        </form>
    </body></html>"#;

    let nav = Arc::new(RecordingNav::default());
    let mut doc = html_doc(html, nav.clone());
    let form_id = doc.query_selector("#f").unwrap().unwrap();
    let btn_id = doc.query_selector("#btn").unwrap().unwrap();

    // Prevented: event fires with submitter, navigation is suppressed.
    let mut recorder = SubmitRecorder {
        prevent: true,
        seen: Vec::new(),
    };
    {
        let mut driver = EventDriver::new(&mut doc, &mut recorder);
        click_at(&mut driver, 20.0, 20.0);
    }
    assert_eq!(recorder.seen, vec![(form_id, Some(btn_id), true, true)]);
    assert!(nav.take().is_empty());

    // Allowed: event fires and default action navigates.
    recorder.prevent = false;
    recorder.seen.clear();
    {
        let mut driver = EventDriver::new(&mut doc, &mut recorder);
        click_at(&mut driver, 20.0, 20.0);
    }
    assert_eq!(recorder.seen, vec![(form_id, Some(btn_id), true, true)]);
    assert_eq!(nav.take(), vec!["https://example.com/search?q=hello"]);
}

#[test]
fn mailto_get_navigates_with_replaced_headers_and_encoded_spaces() {
    let nav = Arc::new(RecordingNav::default());
    let doc = html_doc(
        r#"<form id="f" action="mailto:team@example.com?subject=old">
            <input name="subject" value="A + B">
        </form>"#,
        nav.clone(),
    );
    let form = doc.query_selector("#f").unwrap().unwrap();
    doc.submit_form(form, form);
    assert_eq!(nav.take(), ["mailto:team@example.com?subject=A%20%2B%20B"]);
}

#[test]
fn enter_in_text_input_dispatches_cancelable_submit_event() {
    let html = r#"<html><body style="margin:0">
        <form id="f" action="/search">
            <input id="q" name="q" value="blitz" autofocus>
        </form>
    </body></html>"#;

    let nav = Arc::new(RecordingNav::default());
    let mut doc = html_doc(html, nav.clone());
    let form_id = doc.query_selector("#f").unwrap().unwrap();

    let mut recorder = SubmitRecorder {
        prevent: true,
        seen: Vec::new(),
    };
    {
        let mut driver = EventDriver::new(&mut doc, &mut recorder);
        driver.handle_ui_event(key_enter());
    }
    assert_eq!(recorder.seen, vec![(form_id, None, true, true)]);
    assert!(nav.take().is_empty());

    recorder.prevent = false;
    recorder.seen.clear();
    {
        let mut driver = EventDriver::new(&mut doc, &mut recorder);
        driver.handle_ui_event(key_enter());
    }
    assert_eq!(recorder.seen, vec![(form_id, None, true, true)]);
    assert_eq!(nav.take(), vec!["https://example.com/search?q=blitz"]);
}

/// Presses Enter in the focused field and returns the submitters and the navigations.
fn enter_in_field(form: &str) -> (Vec<Option<String>>, Vec<String>) {
    let nav = Arc::new(RecordingNav::default());
    let mut doc = html_doc(form, nav.clone());
    let mut recorder = SubmitRecorder {
        prevent: false,
        seen: Vec::new(),
    };
    EventDriver::new(&mut doc, &mut recorder).handle_ui_event(key_enter());
    let submitters = recorder.seen.iter().map(|(_, submitter, ..)| {
        let element = doc.get_node((*submitter)?)?.element_data()?;
        element.id.as_ref().map(|id| id.to_string())
    });
    (submitters.collect(), nav.take())
}

#[test]
fn enter_clicks_the_first_submit_button() {
    // The button may stand outside of its form, and other buttons do not count.
    let (submitters, navigations) = enter_in_field(
        r#"<button id="first" form="f" name="pick" value="first">Go</button>
        <form id="f" action="/login">
            <input type="text" name="user" value="alice" autofocus>
            <input type="password" name="key" value="secret">
            <button type="button">Show</button>
            <button id="second" name="pick" value="second">Other</button>
        </form>"#,
    );
    assert_eq!(submitters, [Some("first".to_string())]);
    assert_eq!(
        navigations,
        ["https://example.com/login?pick=first&user=alice&key=secret"]
    );
}

#[test]
fn enter_does_nothing_if_the_first_submit_button_is_disabled() {
    let (submitters, navigations) = enter_in_field(
        r#"<form action="/search">
            <input type="text" name="q" value="blitz" autofocus>
            <button disabled>Go</button>
            <button>Other</button>
        </form>"#,
    );
    assert!(submitters.is_empty());
    assert!(navigations.is_empty());
}

#[test]
fn enter_after_a_removed_submit_button_still_submits() {
    let nav = Arc::new(RecordingNav::default());
    let mut doc = html_doc(
        r#"<form action="/search">
            <input type="text" name="q" value="blitz" autofocus>
            <button id="btn">Go</button>
        </form>"#,
        nav.clone(),
    );
    let button = doc.query_selector("#btn").unwrap().unwrap();
    doc.mutate().remove_and_drop_node(button);
    let mut recorder = SubmitRecorder {
        prevent: false,
        seen: Vec::new(),
    };
    EventDriver::new(&mut doc, &mut recorder).handle_ui_event(key_enter());
    assert_eq!(nav.take(), ["https://example.com/search?q=blitz"]);
}

#[test]
fn enter_after_a_double_click_does_not_double_click_the_button() {
    let mut doc = html_doc(
        r#"<form action="/search">
            <input type="text" name="q" value="blitz"
                style="position:fixed;left:0;top:0;width:80px;height:40px">
            <button>Go</button>
        </form>"#,
        Arc::default(),
    );
    let mut double_clicks = DoubleClicks(0);
    let mut driver = EventDriver::new(&mut doc, &mut double_clicks);
    for _ in 0..2 {
        let ev = mouse_pointer_event(20.0, 20.0);
        driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(ev.clone())));
        driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(ev)));
    }
    driver.handle_ui_event(key_enter());
    assert_eq!(double_clicks.0, 1);
}

#[test]
fn dioxus_onsubmit_receives_values_and_can_cancel_navigation() {
    let submissions: Arc<Mutex<Vec<Vec<(String, String)>>>> = Arc::new(Mutex::new(Vec::new()));
    let submissions_prop = submissions.clone();

    fn app(submissions: Arc<Mutex<Vec<Vec<(String, String)>>>>) -> Element {
        rsx! {
            form {
                action: "/submit",
                onsubmit: move |evt| {
                    evt.prevent_default();
                    let pairs = evt
                        .values()
                        .into_iter()
                        .map(|(k, v)| match v {
                            FormValue::Text(s) => (k, s),
                            other => panic!("unexpected form value: {other:?}"),
                        })
                        .collect();
                    submissions.lock().unwrap().push(pairs);
                },
                input { r#type: "text", name: "username", value: "alice", autofocus: true }
                input { r#type: "hidden", name: "mode", value: "native" }
                button {
                    r#type: "submit",
                    style: "position:fixed;left:0;top:0;width:80px;height:40px",
                    "Submit"
                }
            }
        }
    }

    let nav = Arc::new(RecordingNav::default());
    let vdom = VirtualDom::new_with_props(app, submissions_prop);
    let mut doc = DioxusDocument::new(
        vdom,
        DocumentConfig {
            base_url: Some("https://example.com/".into()),
            viewport: Some(Viewport::new(400, 200, 1.0, ColorScheme::Light)),
            navigation_provider: Some(nav.clone()),
            ..Default::default()
        },
    );
    doc.initial_build();
    doc.inner_mut().resolve_at_time_origin();

    // Submit via Enter in the focused text input.
    doc.handle_ui_event(key_enter());
    doc.poll(None);

    // Submit via clicking the submit button.
    let ev = mouse_pointer_event(20.0, 20.0);
    doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(ev.clone())));
    doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(ev)));
    doc.poll(None);

    let expected = vec![
        ("username".to_string(), "alice".to_string()),
        ("mode".to_string(), "native".to_string()),
    ];
    assert_eq!(
        *submissions.lock().unwrap(),
        vec![expected.clone(), expected]
    );
    assert!(nav.take().is_empty());
}
