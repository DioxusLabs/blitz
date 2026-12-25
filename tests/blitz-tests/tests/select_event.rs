use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event, mouse_pointer_event};
use blitz_traits::events::{
    BlitzSelectEvent, BlitzSelectionDirection, DomEvent, DomEventData, DomEventKind,
    EventDispatchSource, EventState, KeyState, UiEvent, UiEventData,
};
use blitz_traits::node_id::NodeId;
use dioxus_core::prelude::*;
use keyboard_types::{Key, Modifiers, NamedKey};
use std::range::Range;

#[cfg(target_os = "macos")]
const SELECT_ALL_MODIFIER: Modifiers = Modifiers::META;
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_MODIFIER: Modifiers = Modifiers::CONTROL;

struct SelectionRecorder {
    target: NodeId,
    parent: NodeId,
    selections: Vec<BlitzSelectEvent>,
}

impl EventHandler for &mut SelectionRecorder {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        state: &mut EventState,
    ) {
        match &event.data {
            DomEventData::KeyDown(key) if key.modifiers.contains(Modifiers::ALT) => {
                state.prevent_default();
            }
            DomEventData::Select(selection) => {
                assert_eq!(event.name(), "select");
                assert_eq!(event.data.kind(), DomEventKind::Select);
                assert_eq!(event.target, self.target);
                assert!(chain.contains(&self.parent));
                assert_eq!(event.source, EventDispatchSource::UserAgent);
                assert!(event.bubbles);
                assert!(!event.cancelable);
                self.selections.push(selection.clone());
            }
            _ => {}
        }
    }
}

impl SelectionRecorder {
    fn new(harness: &Harness) -> Self {
        Self {
            target: harness.node("#field"),
            parent: harness.node("#parent"),
            selections: Vec::new(),
        }
    }

    fn dispatch(
        &mut self,
        harness: &mut Harness,
        events: impl IntoIterator<Item = UiEventData>,
    ) -> Vec<BlitzSelectEvent> {
        let mut doc = harness.base_mut();
        let timestamp = doc.frame_time();
        let mut driver = EventDriver::new(&mut *doc, &mut *self);
        for event in events {
            driver.handle_ui_event(UiEvent::new(event, timestamp));
        }
        std::mem::take(&mut self.selections)
    }
}

fn keydown(key: Key, modifiers: Modifiers) -> UiEventData {
    UiEventData::KeyDown(key_event(key, KeyState::Pressed, modifiers))
}

#[test]
fn keyboard_select_reports_utf16_offsets_and_direction_only_when_changed() {
    assert_eq!("select".parse(), Ok(DomEventKind::Select));
    assert_eq!("onselect".parse(), Ok(DomEventKind::Select));
    for field in [
        r#"<input id="field" value="a💜b">"#,
        r#"<textarea id="field">a💜b</textarea>"#,
    ] {
        let mut harness = Harness::from_html(&format!("<div id='parent'>{field}</div>"));
        let mut recorder = SelectionRecorder::new(&harness);
        harness.click("#field");
        let select_all = || keydown(Key::Character("a".into()), SELECT_ALL_MODIFIER);
        #[cfg(target_os = "macos")]
        let events = [
            keydown(Key::Named(NamedKey::Home), Modifiers::empty()),
            UiEventData::AppleStandardKeybinding("moveRight:".into()),
            UiEventData::AppleStandardKeybinding("moveRightAndModifySelection:".into()),
            UiEventData::AppleStandardKeybinding("moveLeft:".into()),
            UiEventData::AppleStandardKeybinding("moveForward:".into()),
            UiEventData::AppleStandardKeybinding("moveBackwardAndModifySelection:".into()),
            select_all(),
            select_all(),
        ];
        #[cfg(not(target_os = "macos"))]
        let events = [
            keydown(Key::Named(NamedKey::Home), Modifiers::empty()),
            keydown(Key::Named(NamedKey::ArrowRight), Modifiers::empty()),
            keydown(
                Key::Named(NamedKey::ArrowRight),
                Modifiers::SHIFT | Modifiers::ALT,
            ),
            keydown(Key::Named(NamedKey::ArrowRight), Modifiers::SHIFT),
            keydown(Key::Named(NamedKey::ArrowLeft), Modifiers::empty()),
            UiEventData::AppleStandardKeybinding("moveForward:".into()),
            UiEventData::AppleStandardKeybinding("moveBackwardAndModifySelection:".into()),
            select_all(),
            select_all(),
        ];
        let selections = recorder.dispatch(&mut harness, events);
        assert_eq!(
            selections,
            [
                BlitzSelectEvent {
                    utf8_range: Range::from(1..5),
                    utf16_range: Range::from(1..3),
                    direction: BlitzSelectionDirection::Forward
                },
                BlitzSelectEvent {
                    utf8_range: Range::from(1..5),
                    utf16_range: Range::from(1..3),
                    direction: BlitzSelectionDirection::Backward
                },
                BlitzSelectEvent {
                    utf8_range: Range::from(0..6),
                    utf16_range: Range::from(0..4),
                    direction: BlitzSelectionDirection::Forward
                },
            ]
        );
    }
}

#[test]
fn pointer_select_fires_for_drag_double_click_and_shift_click_but_not_plain_click() {
    let mut harness = Harness::from_html(
        r#"<div id="parent"><input id="field" value="alpha"
            style="width: 220px; height: 40px; font: 20px monospace; padding: 0; border: 0"></div>"#,
    );
    let mut recorder = SelectionRecorder::new(&harness);
    let field = harness.layout_rect("#field");
    let at = |x: f32| mouse_pointer_event(field.x + x, field.y + field.height / 2.0);
    let start = at(1.0);
    let end = at(200.0);
    let first_word = at(15.0);

    let click = |event: blitz_traits::events::BlitzPointerEvent| {
        [
            UiEventData::PointerDown(event.clone()),
            UiEventData::PointerUp(event),
        ]
    };
    assert!(
        recorder
            .dispatch(&mut harness, click(end.clone()))
            .is_empty()
    );

    let mut shift_start = start.clone();
    shift_start.mods = Modifiers::SHIFT;
    let selections = recorder.dispatch(&mut harness, click(shift_start));
    assert_eq!(
        selections,
        [BlitzSelectEvent {
            utf8_range: Range::from(0..5),
            utf16_range: Range::from(0..5),
            direction: BlitzSelectionDirection::Backward
        },]
    );

    let selections = recorder.dispatch(
        &mut harness,
        [
            UiEventData::PointerDown(end.clone()),
            UiEventData::PointerMove(start.clone()),
            UiEventData::PointerMove(start.clone()),
            UiEventData::PointerUp(start),
        ],
    );
    assert_eq!(
        selections,
        [BlitzSelectEvent {
            utf8_range: Range::from(0..5),
            utf16_range: Range::from(0..5),
            direction: BlitzSelectionDirection::Backward
        },]
    );

    let selections = recorder.dispatch(
        &mut harness,
        click(first_word.clone())
            .into_iter()
            .chain(click(first_word)),
    );
    assert_eq!(
        selections,
        [BlitzSelectEvent {
            utf8_range: Range::from(0..5),
            utf16_range: Range::from(0..5),
            direction: BlitzSelectionDirection::Forward
        },]
    );
}

#[test]
fn dioxus_native_onselect_receives_text_selection() {
    fn app() -> Element {
        let mut seen = use_signal(String::new);
        rsx! {
            div {
                onselect: move |event| {
                    let selection = event.data().selection().unwrap();
                    seen.set(format!("{:?} {:?}", selection.range(), selection.direction()));
                },
                input { id: "field", value: "a💜b" }
            }
            output { id: "seen", "{seen}" }
        }
    }

    let mut harness = Harness::from_component(app);
    harness.click("#field");
    assert_eq!(harness.text_content("#seen"), "");
    harness.press_with(Key::Character("a".into()), SELECT_ALL_MODIFIER);
    assert_eq!(harness.text_content("#seen"), "0..4 Forward");
}
