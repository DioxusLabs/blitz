use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event, mouse_pointer_event};
use blitz_traits::events::{
    DomEvent, DomEventData, DomEventKind, EventState, KeyState, UiEvent, UiEventData,
};
use blitz_traits::node_id::NodeId;
use keyboard_types::{Key, Modifiers, NamedKey};
use markup5ever::{QualName, local_name, ns};
use std::cell::RefCell;
use std::rc::Rc;
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq, Eq)]
struct RecordedFormEvent {
    name: &'static str,
    target: NodeId,
    bubbles: bool,
    cancelable: bool,
    value: String,
    bubbled_to: Vec<NodeId>,
}

fn dispatch_form_events(
    harness: &mut Harness,
    events: impl IntoIterator<Item = UiEvent>,
) -> Vec<RecordedFormEvent> {
    #[derive(Clone, Default)]
    struct Handler(Rc<RefCell<Vec<RecordedFormEvent>>>);

    impl EventHandler for Handler {
        fn handle_event(
            &mut self,
            chain: &[NodeId],
            event: &mut DomEvent,
            _doc: &mut dyn Document,
            _event_state: &mut EventState,
        ) {
            if let DomEventData::Input(data) | DomEventData::Change(data) = &event.data {
                self.0.borrow_mut().push(RecordedFormEvent {
                    name: event.name(),
                    target: event.target,
                    bubbles: event.bubbles,
                    cancelable: event.cancelable,
                    value: data.value.clone(),
                    bubbled_to: chain.to_vec(),
                });
            }
        }
    }

    let out = Rc::new(RefCell::new(Vec::new()));
    {
        let mut doc = harness.base_mut();
        let mut driver = EventDriver::new(&mut *doc, Handler(Rc::clone(&out)));
        for event in events {
            driver.handle_ui_event(event);
        }
    }
    harness.pump();
    Rc::try_unwrap(out).unwrap().into_inner()
}

fn click_form_events(harness: &mut Harness, selector: &str) -> Vec<RecordedFormEvent> {
    let (x, y) = harness.center_of(selector);
    let ptr = mouse_pointer_event(x, y);
    dispatch_form_events(
        harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(ptr.clone())),
            UiEvent::untimed(UiEventData::PointerUp(ptr)),
        ],
    )
}

#[test]
fn checkbox_toggle_dispatches_input_then_change() {
    assert_eq!(DomEventKind::from_str("change"), Ok(DomEventKind::Change));
    assert_eq!(DomEventKind::from_str("onchange"), Ok(DomEventKind::Change));

    let mut harness = Harness::from_html(
        r#"<html><body><div id="wrap"><input id="cb" type="checkbox" style="width:20px;height:20px"></div></body></html>"#,
    );
    let wrap = harness.node("#wrap");
    let cb = harness.node("#cb");

    let first = click_form_events(&mut harness, "#cb");
    assert_eq!(first.len(), 2);
    assert_eq!(
        (&first[0].name, first[0].target, &first[0].value[..]),
        (&"input", cb, "true")
    );
    assert_eq!(
        (
            &first[1].name,
            first[1].target,
            first[1].bubbles,
            first[1].cancelable,
            &first[1].value[..]
        ),
        (&"change", cb, true, false, "true")
    );
    assert!(first[1].bubbled_to.contains(&wrap));

    let second = click_form_events(&mut harness, "#cb");
    assert_eq!(
        second
            .iter()
            .map(|e| (e.name, e.value.as_str()))
            .collect::<Vec<_>>(),
        [("input", "false"), ("change", "false")]
    );
}

#[test]
fn radio_click_dispatches_input_and_change_only_when_newly_checked() {
    let mut harness = Harness::from_html(
        r#"<html><body>
            <input id="r1" type="radio" name="g" style="width:20px;height:20px">
            <input id="r2" type="radio" name="g" style="width:20px;height:20px">
        </body></html>"#,
    );
    let r1 = harness.node("#r1");
    let r2 = harness.node("#r2");

    let first = click_form_events(&mut harness, "#r1");
    assert_eq!(
        first
            .iter()
            .map(|e| (e.name, e.target, e.value.as_str()))
            .collect::<Vec<_>>(),
        [("input", r1, "true"), ("change", r1, "true")]
    );

    assert!(click_form_events(&mut harness, "#r1").is_empty());

    let switch = click_form_events(&mut harness, "#r2");
    assert_eq!(
        switch
            .iter()
            .map(|e| (e.name, e.target, e.value.as_str()))
            .collect::<Vec<_>>(),
        [("input", r2, "true"), ("change", r2, "true")]
    );
}

fn key_char(ch: &str) -> UiEvent {
    UiEvent::untimed(UiEventData::KeyDown(key_event(
        Key::Character(ch.to_string()),
        KeyState::Pressed,
        Modifiers::empty(),
    )))
}

fn key_named(key: NamedKey) -> UiEvent {
    UiEvent::untimed(UiEventData::KeyDown(key_event(
        Key::Named(key),
        KeyState::Pressed,
        Modifiers::empty(),
    )))
}

fn key_backspace() -> UiEvent {
    #[cfg(target_os = "macos")]
    {
        UiEvent::untimed(UiEventData::AppleStandardKeybinding(
            "deleteBackward:".into(),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        key_named(NamedKey::Backspace)
    }
}

fn dispatch_event_log(
    harness: &mut Harness,
    events: impl IntoIterator<Item = UiEvent>,
) -> Vec<(&'static str, NodeId, Option<String>)> {
    #[derive(Clone, Default)]
    struct Handler(Rc<RefCell<Vec<(&'static str, NodeId, Option<String>)>>>);

    impl EventHandler for Handler {
        fn handle_event(
            &mut self,
            _chain: &[NodeId],
            event: &mut DomEvent,
            _doc: &mut dyn Document,
            _event_state: &mut EventState,
        ) {
            let value = match &event.data {
                DomEventData::Input(d) | DomEventData::Change(d) => Some(d.value.clone()),
                DomEventData::Blur(_)
                | DomEventData::FocusOut(_)
                | DomEventData::Focus(_)
                | DomEventData::FocusIn(_)
                | DomEventData::Submit(_) => None,
                _ => return,
            };
            self.0
                .borrow_mut()
                .push((event.name(), event.target, value));
        }
    }

    let out = Rc::new(RefCell::new(Vec::new()));
    {
        let mut doc = harness.base_mut();
        let mut driver = EventDriver::new(&mut *doc, Handler(Rc::clone(&out)));
        for event in events {
            driver.handle_ui_event(event);
        }
    }
    harness.pump();
    Rc::try_unwrap(out).unwrap().into_inner()
}

#[test]
fn text_input_change_on_blur_only_when_value_changed() {
    let mut harness = Harness::from_html(
        r#"<html><body>
            <div id="wrap">
                <input id="txt" type="text" value="hi" style="width:100px;height:24px">
                <button id="other" style="width:60px;height:24px">Other</button>
            </div>
        </body></html>"#,
    );
    let txt = harness.node("#txt");
    let other = harness.node("#other");
    let (tx, ty) = harness.center_of("#txt");
    let (ox, oy) = harness.center_of("#other");
    let click_txt = [
        UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(tx, ty))),
        UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(tx, ty))),
    ];
    let click_other = [
        UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(ox, oy))),
        UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(ox, oy))),
    ];

    // Focus and blur without editing -> no change event.
    let log = dispatch_event_log(
        &mut harness,
        click_txt.clone().into_iter().chain(click_other.clone()),
    );
    assert!(!log.iter().any(|(name, _, _)| *name == "change"));

    // Focus, edit, and blur -> change fires before blur and focusout.
    let log = dispatch_event_log(
        &mut harness,
        click_txt
            .clone()
            .into_iter()
            .chain([key_char("!")])
            .chain(click_other.clone()),
    );
    let change_idx = log
        .iter()
        .position(|(name, target, val)| {
            *name == "change" && *target == txt && val.as_deref() == Some("hi!")
        })
        .expect("change event should fire on blur");
    let blur_idx = log
        .iter()
        .position(|(name, target, _)| *name == "blur" && *target == txt)
        .expect("blur event should fire");
    let focus_other_idx = log
        .iter()
        .position(|(name, target, _)| *name == "focus" && *target == other)
        .expect("focus event should fire on other");
    assert!(change_idx < blur_idx && blur_idx < focus_other_idx);

    // Edit and revert back to committed value before blur -> no change event.
    let log = dispatch_event_log(
        &mut harness,
        click_txt
            .into_iter()
            .chain([key_char("x"), key_backspace()])
            .chain(click_other),
    );
    assert!(!log.iter().any(|(name, _, _)| *name == "change"));
}

#[test]
fn text_input_enter_commits_change_once_and_before_submit() {
    let mut harness = Harness::from_html(
        r#"<html><body>
            <form id="f">
                <input id="txt" type="text" style="width:100px;height:24px">
                <button id="other" type="button" style="width:60px;height:24px">Other</button>
            </form>
        </body></html>"#,
    );
    let form = harness.node("#f");
    let txt = harness.node("#txt");
    let (tx, ty) = harness.center_of("#txt");
    let (ox, oy) = harness.center_of("#other");

    // Focus, type "a", press Enter -> change fires before submit.
    let log = dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(tx, ty))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(tx, ty))),
            key_char("a"),
            key_named(NamedKey::Enter),
        ],
    );
    let change_idx = log
        .iter()
        .position(|(name, target, val)| {
            *name == "change" && *target == txt && val.as_deref() == Some("a")
        })
        .expect("change event should fire on Enter");
    let submit_idx = log
        .iter()
        .position(|(name, target, _)| *name == "submit" && *target == form)
        .expect("submit event should fire on Enter");
    assert!(change_idx < submit_idx);

    // Pressing Enter again and then blurring without further edits -> no duplicate change.
    let log = dispatch_event_log(
        &mut harness,
        [
            key_named(NamedKey::Enter),
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(ox, oy))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(ox, oy))),
        ],
    );
    assert!(!log.iter().any(|(name, _, _)| *name == "change"));
}

#[test]
fn password_input_change_compares_and_dispatches_unmasked_value() {
    let mut harness = Harness::from_html(
        r#"<html><body>
            <input id="password" type="password" value="a" style="width:100px;height:24px">
            <button id="other" style="width:60px;height:24px">Other</button>
        </body></html>"#,
    );
    let password = harness.node("#password");
    click_form_events(&mut harness, "#password");
    assert!(dispatch_form_events(&mut harness, [key_named(NamedKey::Enter)]).is_empty());

    let events = dispatch_form_events(
        &mut harness,
        [key_backspace(), key_char("b"), key_named(NamedKey::Enter)],
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.name == "change")
            .map(|event| (event.target, event.value.as_str()))
            .collect::<Vec<_>>(),
        [(password, "b")]
    );
    assert!(dispatch_form_events(&mut harness, [key_named(NamedKey::Enter)]).is_empty());

    dispatch_form_events(&mut harness, [key_backspace()]);
    let events = click_form_events(&mut harness, "#other");
    assert_eq!(
        events
            .iter()
            .filter(|event| event.name == "change")
            .map(|event| (event.target, event.value.as_str()))
            .collect::<Vec<_>>(),
        [(password, "")]
    );
}

#[test]
fn textarea_enter_does_not_commit_but_blur_does() {
    let mut harness = Harness::from_html(
        r#"<html><body>
            <textarea id="ta" style="width:120px;height:60px"></textarea>
            <button id="other" style="width:60px;height:24px">Other</button>
        </body></html>"#,
    );
    let ta = harness.node("#ta");
    let (tx, ty) = harness.center_of("#ta");
    let (ox, oy) = harness.center_of("#other");

    let during_edit = dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(tx, ty))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(tx, ty))),
            key_char("a"),
            key_named(NamedKey::Enter),
            key_char("b"),
        ],
    );
    assert!(!during_edit.iter().any(|(name, _, _)| *name == "change"));

    let on_blur = dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(ox, oy))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(ox, oy))),
        ],
    );
    let change_idx = on_blur
        .iter()
        .position(|(name, target, val)| {
            *name == "change" && *target == ta && val.as_deref() == Some("a\nb")
        })
        .expect("textarea should fire change on blur");
    let blur_idx = on_blur
        .iter()
        .position(|(name, target, _)| *name == "blur" && *target == ta)
        .expect("blur should fire");
    assert!(change_idx < blur_idx);
}

#[test]
fn programmatic_value_update_resets_committed_baseline_unless_unchanged() {
    let mut harness = Harness::from_html(
        r#"<html><body>
            <input id="txt" type="text" value="init" style="width:100px;height:24px">
            <button id="other" style="width:60px;height:24px">Other</button>
        </body></html>"#,
    );
    let txt = harness.node("#txt");
    let (tx, ty) = harness.center_of("#txt");
    let (ox, oy) = harness.center_of("#other");
    let value_attr = QualName::new(None, ns!(), local_name!("value"));

    // Focus input, change value programmatically, then blur -> no change event.
    dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(tx, ty))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(tx, ty))),
        ],
    );
    {
        let mut doc = harness.base_mut();
        doc.mutate().set_attribute(txt, value_attr.clone(), "prog");
    }
    let log = dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(ox, oy))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(ox, oy))),
        ],
    );
    assert!(!log.iter().any(|(name, _, _)| *name == "change"));

    // Controlled input: user types "!", framework echoes value="prog!" -> blur still fires change.
    dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(tx, ty))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(tx, ty))),
            key_char("!"),
        ],
    );
    {
        let mut doc = harness.base_mut();
        doc.mutate().set_attribute(txt, value_attr, "prog!");
    }
    let log = dispatch_event_log(
        &mut harness,
        [
            UiEvent::untimed(UiEventData::PointerDown(mouse_pointer_event(ox, oy))),
            UiEvent::untimed(UiEventData::PointerUp(mouse_pointer_event(ox, oy))),
        ],
    );
    assert!(log.iter().any(|(name, target, val)| {
        *name == "change" && *target == txt && val.as_deref() == Some("prog!")
    }));
}
