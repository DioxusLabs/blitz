//! A focused control is activated from the keyboard the way browsers do it: Enter on
//! keydown, Space on keyup. Activation is a click, so the click's default action runs too.

use blitz_dom::{
    Document, DocumentConfig, EventDriver, EventHandler, NodeId, QualName, local_name, ns,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::pointer_event;
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerId, DomEvent, DomEventData, EventState, KeyState, MouseEventButton,
    MouseEventButtons, UiEvent,
};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};
use std::sync::{Arc, Mutex};

/// Records the clicks it sees, and cancels key events when asked to.
#[derive(Default)]
struct Recorder {
    clicks: Vec<NodeId>,
    double_clicks: usize,
    cancel_keydown: bool,
    cancel_keyup: bool,
}

impl EventHandler for &mut Recorder {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        event_state: &mut EventState,
    ) {
        match event.data {
            DomEventData::Click(_) => self.clicks.push(event.target),
            DomEventData::DoubleClick(_) => self.double_clicks += 1,
            DomEventData::KeyDown(_) if self.cancel_keydown => event_state.prevent_default(),
            DomEventData::KeyUp(_) if self.cancel_keyup => event_state.prevent_default(),
            _ => {}
        }
    }
}

/// Records the URLs the document navigates to.
#[derive(Default)]
struct Navigations(Mutex<Vec<String>>);

impl NavigationProvider for Navigations {
    fn navigate_to(&self, options: NavigationOptions) {
        self.0.lock().unwrap().push(options.url.to_string());
    }
}

fn doc_with(navigations: Arc<Navigations>) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        r#"<html><body style="margin:0">
            <button id="button" style="display:block; width:100px; height:20px">Button</button>
            <input id="checkbox" type="checkbox">
            <div id="div" tabindex="0">Div</div>
            <form action="https://example.com/sent"><button id="submit">Send</button></form>
            <details id="details"><summary id="summary">Summary</summary>Content</details>
            <summary id="lone-summary" tabindex="0">Lone summary</summary>
        </body></html>"#,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            navigation_provider: Some(navigations as _),
            ..Default::default()
        },
    );
    doc.resolve(0.0);
    doc
}

fn doc() -> HtmlDocument {
    doc_with(Arc::default())
}

fn focus(doc: &mut HtmlDocument, selector: &str) -> NodeId {
    let id = doc.query_selector(selector).unwrap().expect(selector);
    assert!(doc.set_focus_to(id));
    id
}

fn key(key: Key, code: Code, state: KeyState) -> UiEvent {
    let event = BlitzKeyEvent {
        key,
        code,
        modifiers: Modifiers::empty(),
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state,
        text: None,
    };
    match state {
        KeyState::Pressed => UiEvent::KeyDown(event),
        KeyState::Released => UiEvent::KeyUp(event),
    }
}

fn enter(state: KeyState) -> UiEvent {
    key(Key::Named(NamedKey::Enter), Code::Enter, state)
}

fn space(state: KeyState) -> UiEvent {
    key(Key::Character(" ".into()), Code::Space, state)
}

fn send(doc: &mut HtmlDocument, recorder: &mut Recorder, events: Vec<UiEvent>) {
    let mut driver = EventDriver::new(doc, recorder);
    for event in events {
        driver.handle_ui_event(event);
    }
}

#[test]
fn enter_clicks_a_focused_button_on_keydown() {
    let mut doc = doc();
    let button = focus(&mut doc, "#button");
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![enter(KeyState::Pressed)]);
    assert_eq!(recorder.clicks, vec![button]);
}

#[test]
fn space_clicks_a_focused_button_on_keyup() {
    let mut doc = doc();
    let button = focus(&mut doc, "#button");
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![space(KeyState::Pressed)]);
    assert!(
        recorder.clicks.is_empty(),
        "no click until Space is released"
    );

    send(&mut doc, &mut recorder, vec![space(KeyState::Released)]);
    assert_eq!(recorder.clicks, vec![button]);
}

#[test]
fn space_released_after_the_focus_left_does_not_click() {
    let mut doc = doc();
    focus(&mut doc, "#button");
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![space(KeyState::Pressed)]);
    focus(&mut doc, "#checkbox");
    send(&mut doc, &mut recorder, vec![space(KeyState::Released)]);
    assert!(recorder.clicks.is_empty(), "the focus moved away");

    // Leaving cancels the press even if the focus comes back before the release
    focus(&mut doc, "#button");
    send(&mut doc, &mut recorder, vec![space(KeyState::Pressed)]);
    focus(&mut doc, "#checkbox");
    focus(&mut doc, "#button");
    send(&mut doc, &mut recorder, vec![space(KeyState::Released)]);
    assert!(recorder.clicks.is_empty(), "the focus left and came back");
}

#[test]
fn space_released_after_the_button_was_disabled_does_not_click() {
    let mut doc = doc();
    let button = focus(&mut doc, "#button");
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![space(KeyState::Pressed)]);
    let disabled = QualName::new(None, ns!(), local_name!("disabled"));
    doc.mutate().set_attribute(button, disabled, "");
    send(&mut doc, &mut recorder, vec![space(KeyState::Released)]);
    assert!(recorder.clicks.is_empty());
}

#[test]
fn a_cancelled_space_keyup_ends_the_press_without_clicking() {
    let mut doc = doc();
    focus(&mut doc, "#button");
    let mut recorder = Recorder {
        cancel_keyup: true,
        ..Default::default()
    };

    send(
        &mut doc,
        &mut recorder,
        vec![space(KeyState::Pressed), space(KeyState::Released)],
    );
    assert!(recorder.clicks.is_empty(), "the keyup was cancelled");

    // A later keyup without its own keydown doesn't click either
    recorder.cancel_keyup = false;
    send(&mut doc, &mut recorder, vec![space(KeyState::Released)]);
    assert!(recorder.clicks.is_empty());
}

#[test]
fn a_cancelled_keydown_does_not_click() {
    let mut doc = doc();
    focus(&mut doc, "#button");
    let mut recorder = Recorder {
        cancel_keydown: true,
        ..Default::default()
    };

    send(
        &mut doc,
        &mut recorder,
        vec![
            enter(KeyState::Pressed),
            space(KeyState::Pressed),
            space(KeyState::Released),
        ],
    );
    assert!(recorder.clicks.is_empty());
}

#[test]
fn space_toggles_a_checkbox_but_enter_does_not() {
    let mut doc = doc();
    let checkbox = focus(&mut doc, "#checkbox");
    let checked = |doc: &HtmlDocument| {
        doc.get_node(checkbox)
            .unwrap()
            .element_data()
            .unwrap()
            .checkbox_input_checked()
            .unwrap()
    };
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![enter(KeyState::Pressed)]);
    assert!(!checked(&doc), "Enter leaves a checkbox alone");

    send(
        &mut doc,
        &mut recorder,
        vec![space(KeyState::Pressed), space(KeyState::Released)],
    );
    assert!(checked(&doc), "Space toggles it through the click");
}

#[test]
fn enter_submits_a_form_through_its_button() {
    let navigations = Arc::new(Navigations::default());
    let mut doc = doc_with(navigations.clone());
    focus(&mut doc, "#submit");
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![enter(KeyState::Pressed)]);
    let urls = navigations.0.lock().unwrap();
    assert_eq!(urls.len(), 1);
    assert!(
        urls[0].starts_with("https://example.com/sent"),
        "{}",
        urls[0]
    );
}

#[test]
fn only_the_summary_of_a_details_is_activated() {
    let mut doc = doc();
    let details = doc.query_selector("#details").unwrap().unwrap();
    let summary = focus(&mut doc, "#summary");
    let mut recorder = Recorder::default();

    send(&mut doc, &mut recorder, vec![enter(KeyState::Pressed)]);
    assert_eq!(recorder.clicks, vec![summary]);
    let details_open = doc
        .get_node(details)
        .unwrap()
        .data
        .has_attr(local_name!("open"));
    assert!(details_open);

    focus(&mut doc, "#lone-summary");
    send(
        &mut doc,
        &mut recorder,
        vec![
            enter(KeyState::Pressed),
            space(KeyState::Pressed),
            space(KeyState::Released),
        ],
    );
    assert_eq!(
        recorder.clicks,
        vec![summary],
        "a summary outside <details>"
    );
}

#[test]
fn keys_do_not_click_an_element_without_activation_behavior() {
    let mut doc = doc();
    focus(&mut doc, "#div");
    let mut recorder = Recorder::default();

    send(
        &mut doc,
        &mut recorder,
        vec![
            enter(KeyState::Pressed),
            space(KeyState::Pressed),
            space(KeyState::Released),
        ],
    );
    assert!(recorder.clicks.is_empty());
}

#[test]
fn enter_after_a_double_click_is_not_a_double_click() {
    let mut doc = doc();
    let button = focus(&mut doc, "#button");
    let mut recorder = Recorder::default();

    let press = |held: bool| {
        let buttons = if held {
            MouseEventButtons::Primary
        } else {
            MouseEventButtons::None
        };
        pointer_event(
            BlitzPointerId::MOUSE,
            50.0,
            10.0,
            MouseEventButton::Main,
            buttons,
            Modifiers::empty(),
        )
    };
    let mouse_click = || {
        [
            UiEvent::PointerDown(press(true)),
            UiEvent::PointerUp(press(false)),
        ]
    };

    let mut events = Vec::new();
    events.extend(mouse_click());
    events.extend(mouse_click());
    send(&mut doc, &mut recorder, events);
    assert_eq!(recorder.double_clicks, 1, "the mouse double-clicked");

    send(&mut doc, &mut recorder, vec![enter(KeyState::Pressed)]);
    assert_eq!(recorder.clicks, vec![button, button, button]);
    assert_eq!(
        recorder.double_clicks, 1,
        "Enter adds a click, not a double click"
    );
}
