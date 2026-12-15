//! IME default actions generate ordered composition events for HTML and Dioxus inputs.

use blitz_dom::{Document, EventDriver, EventHandler, NodeId};
use blitz_test_harness::{Harness, mouse_pointer_event};
use blitz_traits::events::{
    BlitzBeforeInputEvent, BlitzCompositionEvent, BlitzImeEvent, BlitzInputType, DomEvent,
    DomEventData, DomEventKind, EventDispatchSource, EventState, UiEvent, UiEventData,
};
use dioxus_core::prelude::*;
use std::str::FromStr;

fn input_harness() -> Harness {
    let mut harness = Harness::from_html(
        r#"<html><body style="margin:0">
            <input id="text" type="text" style="width:200px; height:20px;">
            <input id="other" type="text">
        </body></html>"#,
    );
    harness.click("#text");
    assert_eq!(harness.focused(), Some(harness.node("#text")));
    harness
}

fn preedit(text: &str) -> BlitzImeEvent {
    BlitzImeEvent::Preedit(text.into(), Some((text.len(), text.len())))
}

fn commit(text: &str) -> BlitzImeEvent {
    BlitzImeEvent::Commit(text.into())
}

fn record(harness: &mut Harness, events: impl IntoIterator<Item = BlitzImeEvent>) -> Vec<String> {
    harness
        .dispatch_recorded(
            events
                .into_iter()
                .map(|event| UiEvent::untimed(UiEventData::Ime(event))),
        )
        .into_iter()
        .filter(|name| {
            matches!(
                name.as_str(),
                "compositionstart"
                    | "compositionupdate"
                    | "compositionend"
                    | "beforeinput"
                    | "input"
            )
        })
        .collect()
}

fn assert_value<D: blitz_dom::Document>(harness: &Harness<D>, expected: &str) {
    let doc = harness.base();
    let element = doc
        .get_node(harness.node("#text"))
        .unwrap()
        .element_data()
        .unwrap();
    assert_eq!(element.text_input_data().unwrap().editor.text(), expected);
}

struct FocusEventLog<'a>(&'a mut Vec<String>);

impl EventHandler for FocusEventLog<'_> {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        match &event.data {
            DomEventData::CompositionEnd(data) => self.0.push(format!("end:{}", data.data)),
            DomEventData::Change(data) => self.0.push(format!("change:{}", data.value)),
            DomEventData::Blur(_) | DomEventData::FocusOut(_) => {
                self.0.push(event.name().to_owned());
            }
            _ => {}
        }
    }
}

#[test]
fn korean_preedit_and_commit_are_ordered() {
    let mut harness = input_harness();
    assert_eq!(
        record(
            &mut harness,
            [
                BlitzImeEvent::Enabled,
                preedit("ㅎ"),
                preedit("하"),
                preedit("한"),
                preedit(""),
                commit("한"),
            ],
        ),
        [
            "compositionstart",
            "compositionupdate",
            "compositionupdate",
            "compositionupdate",
            "beforeinput",
            "input",
            "compositionend",
        ]
    );
    assert_value(&harness, "한");
}

#[test]
fn commit_without_empty_preedit() {
    let mut harness = input_harness();
    assert_eq!(
        record(&mut harness, [preedit("가"), commit("가")]),
        [
            "compositionstart",
            "compositionupdate",
            "beforeinput",
            "input",
            "compositionend",
        ]
    );
    assert_value(&harness, "가");
}

#[test]
fn repeated_preedit_updates_the_cursor_without_an_event() {
    let mut harness = input_harness();
    let target = harness.node("#text");
    harness.ime(preedit("한"));
    harness.base_mut().with_text_input(target, |driver| {
        assert_eq!(driver.editor().selection_focus(), "한".len());
    });
    assert!(
        record(
            &mut harness,
            [BlitzImeEvent::Preedit("한".into(), Some((0, 0)))]
        )
        .is_empty()
    );
    harness.base_mut().with_text_input(target, |driver| {
        assert_eq!(driver.editor().selection_focus(), 0);
    });
    assert_eq!(
        record(&mut harness, [preedit(""), commit("韓")]),
        [
            "compositionupdate",
            "beforeinput",
            "input",
            "compositionend"
        ]
    );
    assert_value(&harness, "韓");
}

#[test]
fn ime_commit_replaces_preedit() {
    for committed in ["完成", ""] {
        for cursor in [Some((3, 3)), None] {
            let mut harness = input_harness();
            harness.ime(BlitzImeEvent::Preedit("仮".into(), cursor));
            harness.ime(commit(committed));
            assert_value(&harness, committed);
            harness.ime(BlitzImeEvent::Disabled);
            assert_value(&harness, committed);
        }
    }
}

#[test]
fn ime_commit_without_preedit() {
    let mut harness = input_harness();
    harness.ime(commit("text"));
    assert_value(&harness, "text");
}

#[test]
fn disabled_ends_composition() {
    let mut harness = input_harness();
    assert_eq!(
        record(&mut harness, [preedit("a"), BlitzImeEvent::Disabled]),
        ["compositionstart", "compositionupdate", "compositionend"]
    );
    assert_value(&harness, "");
    assert_eq!(
        record(&mut harness, [commit("x")]),
        ["beforeinput", "input"]
    );
    assert_value(&harness, "x");
}

#[test]
fn direct_commit_only_generates_input_events() {
    let mut harness = input_harness();
    assert_eq!(
        record(&mut harness, [commit("x")]),
        ["beforeinput", "input"]
    );
    assert_value(&harness, "x");
}

#[test]
fn separately_committed_syllables_have_separate_cycles() {
    let mut harness = input_harness();
    assert_eq!(
        record(
            &mut harness,
            [
                preedit("한"),
                preedit(""),
                commit("한"),
                preedit("글"),
                commit("글")
            ],
        ),
        [
            "compositionstart",
            "compositionupdate",
            "beforeinput",
            "input",
            "compositionend",
            "compositionstart",
            "compositionupdate",
            "beforeinput",
            "input",
            "compositionend",
        ]
    );
    assert_value(&harness, "한글");
}

#[test]
fn empty_preedit_defers_end_until_restart_or_disabled() {
    let mut harness = input_harness();
    assert_eq!(
        record(&mut harness, [preedit("a"), preedit(""), preedit("")]),
        ["compositionstart", "compositionupdate"]
    );
    assert_eq!(
        record(&mut harness, [preedit("b")]),
        ["compositionend", "compositionstart", "compositionupdate"]
    );
    assert_eq!(
        record(&mut harness, [preedit(""), BlitzImeEvent::Disabled]),
        ["compositionend"]
    );
    assert_value(&harness, "");
    assert!(record(&mut harness, [BlitzImeEvent::Disabled, preedit("")]).is_empty());
}

#[test]
fn enabled_and_delete_surrounding_do_not_end_composition() {
    let mut harness = input_harness();
    record(&mut harness, [preedit("a")]);
    assert!(
        record(
            &mut harness,
            [
                BlitzImeEvent::Enabled,
                BlitzImeEvent::DeleteSurrounding {
                    before_bytes: 0,
                    after_bytes: 0,
                },
            ],
        )
        .is_empty()
    );
    assert_eq!(
        record(&mut harness, [commit("a")]),
        ["beforeinput", "input", "compositionend"]
    );
    assert_value(&harness, "a");
}

#[test]
fn ime_deletes_on_both_sides_of_the_selection() {
    for (anchor, focus, expected) in [(3, 3, "abef"), (4, 2, "acdf")] {
        let mut harness = input_harness();
        harness.ime(commit("abcdef"));
        let target = harness.node("#text");
        harness.base_mut().with_text_input(target, |mut driver| {
            driver.select_byte_range(anchor, focus);
        });

        assert_eq!(
            record(
                &mut harness,
                [BlitzImeEvent::DeleteSurrounding {
                    before_bytes: 1,
                    after_bytes: 1,
                }],
            ),
            ["input"]
        );
        assert_value(&harness, expected);
        harness.base_mut().with_text_input(target, |driver| {
            assert_eq!(driver.editor().selection_anchor(), anchor - 1);
            assert_eq!(driver.editor().selection_focus(), focus - 1);
        });
    }
}

#[test]
fn ime_clamps_delete_surrounding_and_does_not_split_characters() {
    let mut harness = input_harness();
    harness.ime(commit("é한x"));
    let target = harness.node("#text");
    harness.base_mut().with_text_input(target, |mut driver| {
        driver.select_byte_range(2, 2);
    });

    let delete = |before_bytes, after_bytes| BlitzImeEvent::DeleteSurrounding {
        before_bytes,
        after_bytes,
    };
    assert!(record(&mut harness, [delete(1, 1)]).is_empty());
    assert_value(&harness, "é한x");
    assert_eq!(record(&mut harness, [delete(usize::MAX, 1)]), ["input"]);
    assert_value(&harness, "한x");
    assert!(record(&mut harness, [delete(1, 0)]).is_empty());
    assert_eq!(record(&mut harness, [delete(0, usize::MAX)]), ["input"]);
    assert_value(&harness, "");
}

#[test]
fn blur_clears_preedit_before_change_and_focus_events() {
    for switch_focus in [false, true] {
        for committed in ["", "x"] {
            let mut harness = input_harness();
            let target = harness.node("#text");
            let other = harness.node("#other");
            harness.type_text(committed);
            harness.ime(preedit("한"));
            let mut events = Vec::new();
            {
                let mut doc = harness.base_mut();
                doc.with_text_input(target, |driver| {
                    assert_eq!(driver.editor().raw_text(), format!("{committed}한"));
                });
                if switch_focus {
                    assert!(doc.set_focus_to(other));
                } else {
                    doc.clear_focus();
                }
                doc.with_text_input(target, |driver| {
                    assert_eq!(driver.editor().raw_text(), committed);
                });
                EventDriver::new(&mut *doc, FocusEventLog(&mut events)).flush_pending_events();
            }
            if committed.is_empty() {
                assert_eq!(events, ["end:", "blur", "focusout"]);
            } else {
                assert_eq!(events, ["end:", "change:x", "blur", "focusout"]);
            }
        }
    }
}

#[test]
fn removing_composing_input_resets_state_without_dispatching_end() {
    let mut harness = input_harness();
    let target = harness.node("#text");
    harness.ime(preedit("한"));
    {
        let mut doc = harness.base_mut();
        let parent = doc.get_node(target).unwrap().parent_node().unwrap().id;
        let mut events = Vec::new();
        doc.mutate().remove_node(target);
        EventDriver::new(&mut *doc, FocusEventLog(&mut events)).flush_pending_events();
        assert!(events.is_empty());
        doc.mutate().append_children(parent, &[target]);
        assert!(doc.set_focus_to(target));
    }
    assert_eq!(
        record(&mut harness, [commit("x")]),
        ["beforeinput", "input"]
    );
    assert_value(&harness, "x");
}

#[test]
fn finishing_commit_does_not_end_composition_on_another_input() {
    let mut harness = input_harness();
    let other = harness.node("#other");
    harness.ime(preedit("한"));
    {
        let mut doc = harness.base_mut();
        let mut events = Vec::new();
        EventDriver::new(&mut *doc, FocusEventLog(&mut events)).handle_dom_event(DomEvent::new(
            other,
            DomEventData::BeforeInput(BlitzBeforeInputEvent {
                input_type: BlitzInputType::InsertCompositionText,
                data: Some("x".into()),
                is_composing: true,
            }),
            EventDispatchSource::UserAgent,
            Default::default(),
        ));
        assert!(events.is_empty());
    }
    assert_eq!(
        record(&mut harness, [commit("한")]),
        ["beforeinput", "input", "compositionend"]
    );
    assert_value(&harness, "한");
}

#[test]
fn pointerdown_on_focused_input_ends_pending_composition() {
    let mut harness = input_harness();
    let (x, y) = harness.center_of("#text");
    harness.ime(preedit("한"));
    harness.ime(preedit(""));
    let events = harness.dispatch_recorded([UiEvent::untimed(UiEventData::PointerDown(
        mouse_pointer_event(x, y),
    ))]);
    assert!(events.starts_with(&["compositionend".into(), "pointerdown".into()]));
    assert_eq!(
        record(&mut harness, [commit("x")]),
        ["beforeinput", "input"]
    );
    assert_value(&harness, "x");
}

#[test]
fn composition_event_metadata() {
    let data = BlitzCompositionEvent { data: "한".into() };
    for (event, name, cancelable) in [
        (
            DomEventData::CompositionStart(data.clone()),
            "compositionstart",
            true,
        ),
        (
            DomEventData::CompositionUpdate(data.clone()),
            "compositionupdate",
            false,
        ),
        (DomEventData::CompositionEnd(data), "compositionend", false),
    ] {
        assert_eq!(event.name(), name);
        assert_eq!(event.kind(), DomEventKind::from_str(name).unwrap());
        assert_eq!(
            event.kind(),
            DomEventKind::from_str(&format!("on{name}")).unwrap()
        );
        assert_eq!(event.discriminant(), event.kind().discriminant());
        assert_eq!(event.cancelable(), cancelable);
        assert!(event.bubbles());
    }
    assert_eq!(
        DomEventData::Ime(BlitzImeEvent::Enabled).name(),
        "composition"
    );
    assert_eq!(DomEventKind::from_str("composition"), Ok(DomEventKind::Ime));
}

fn composition_app() -> Element {
    let mut log = use_signal(Vec::<String>::new);
    rsx! {
        // Ancestor listeners also exercise bubbling and listener-count registration.
        div {
            oncompositionstart: move |evt| {
                evt.prevent_default();
                log.write().push(format!("start:{}", evt.data().data()));
            },
            oncompositionupdate: move |evt| log.write().push(format!("update:{}", evt.data().data())),
            oncompositionend: move |evt| log.write().push(format!("end:{}", evt.data().data())),
            oninput: move |evt| log.write().push(format!("input:{}", evt.value())),
            input { id: "text", r#type: "text", style: "width:200px; height:20px;" }
        }
        div { id: "log", "{log.read().join(\"|\")}" }
    }
}

#[test]
fn dioxus_receives_data_in_order_despite_cancelled_start() {
    let mut harness = Harness::from_component(composition_app);
    harness.click("#text");
    for event in [
        BlitzImeEvent::Enabled,
        preedit("ㅎ"),
        preedit("하"),
        preedit("한"),
        preedit(""),
        commit("한"),
        preedit("글"),
        commit("글"),
    ] {
        harness.ime(event);
    }
    assert_eq!(
        harness.text_content("#log"),
        "start:|update:ㅎ|update:하|update:한|input:한|end:한|start:|update:글|input:한글|end:글"
    );
    assert_value(&harness, "한글");
}

#[test]
fn dioxus_cancel_and_restart_have_empty_end_data() {
    let mut harness = Harness::from_component(composition_app);
    harness.click("#text");
    for event in [
        preedit("a"),
        preedit(""),
        preedit("b"),
        BlitzImeEvent::Disabled,
    ] {
        harness.ime(event);
    }
    assert_eq!(
        harness.text_content("#log"),
        "start:|update:a|end:|start:|update:b|end:"
    );
    assert_value(&harness, "");
}

#[test]
fn ime_deletes_around_preedit_without_changing_its_cursor_or_ending_composition() {
    for cursor in [Some((3, 6)), None] {
        let mut harness = Harness::from_component(composition_app);
        harness.click("#text");
        harness.ime(commit("abcd"));
        let target = harness.node("#text");
        harness.base_mut().with_text_input(target, |mut driver| {
            driver.select_byte_range(2, 2);
        });
        harness.ime(BlitzImeEvent::Preedit("仮名".into(), cursor));

        harness.ime(BlitzImeEvent::DeleteSurrounding {
            before_bytes: 1,
            after_bytes: 1,
        });
        assert_value(&harness, "ad");
        assert_eq!(
            harness.text_content("#log"),
            "input:abcd|start:|update:仮名|input:ad"
        );
        harness.base_mut().with_text_input(target, |driver| {
            let editor = driver.editor();
            let (anchor, focus) = cursor.unwrap_or((0, 0));
            assert_eq!(editor.raw_text(), "a仮名d");
            assert_eq!(editor.selection_anchor(), 1 + anchor);
            assert_eq!(editor.selection_focus(), 1 + focus);
            assert_eq!(editor.cursor_geometry(1.0).is_some(), cursor.is_some());
        });

        harness.ime(commit("漢"));
        assert_value(&harness, "a漢d");
        assert_eq!(
            harness.text_content("#log"),
            "input:abcd|start:|update:仮名|input:ad|update:漢|input:a漢d|end:漢"
        );
    }
}

fn keydown_app() -> Element {
    let mut log = use_signal(Vec::<String>::new);
    rsx! {
        input {
            id: "text",
            r#type: "text",
            style: "width:200px; height:20px;",
            oncompositionend: move |evt| log.write().push(format!("end:{}", evt.data().data())),
            onkeydown: move |evt| log.write().push(format!("keydown:{}", evt.is_composing())),
            onkeyup: move |evt| log.write().push(format!("keyup:{}", evt.is_composing())),
        }
        div { id: "log", "{log.read().join(\"|\")}" }
    }
}

#[test]
fn key_events_report_is_composing_during_composition() {
    use blitz_test_harness::key_event;
    use blitz_traits::events::KeyState;
    use keyboard_types::{Key, Modifiers, NamedKey};

    let down = || {
        UiEvent::untimed(UiEventData::KeyDown(key_event(
            Key::Named(NamedKey::Shift),
            KeyState::Pressed,
            Modifiers::empty(),
        )))
    };
    let up = || {
        UiEvent::untimed(UiEventData::KeyUp(key_event(
            Key::Named(NamedKey::Shift),
            KeyState::Released,
            Modifiers::empty(),
        )))
    };

    let mut harness = Harness::from_component(keydown_app);
    harness.click("#text");
    harness.dispatch(down());
    harness.ime(preedit("ㅎ"));
    harness.dispatch(up());
    harness.dispatch(down());
    harness.ime(preedit(""));
    harness.dispatch(up());
    harness.ime(commit("ㅎ"));
    harness.dispatch(up());
    harness.pump();
    assert_eq!(
        harness.text_content("#log"),
        "keydown:false|keyup:true|keydown:true|keyup:true|end:ㅎ|keyup:false"
    );

    // A value already set by the shell is kept
    let mut composing_down = key_event(
        Key::Named(NamedKey::Shift),
        KeyState::Pressed,
        Modifiers::empty(),
    );
    composing_down.is_composing = true;
    harness.dispatch(UiEvent::untimed(UiEventData::KeyDown(composing_down)));
    harness.pump();
    assert!(harness.text_content("#log").ends_with("|keydown:true"));
}

#[test]
fn keydown_ends_pending_composition_and_inserts_text() {
    use blitz_test_harness::key_event;
    use blitz_traits::events::KeyState;
    use keyboard_types::{Key, Modifiers, NamedKey};

    let mut harness = Harness::from_component(keydown_app);
    harness.click("#text");
    harness.ime(preedit("ㅁ"));
    harness.ime(preedit(""));
    harness.dispatch(UiEvent::untimed(UiEventData::KeyUp(key_event(
        Key::Named(NamedKey::Backspace),
        KeyState::Released,
        Modifiers::empty(),
    ))));
    harness.pump();
    assert_eq!(harness.text_content("#log"), "keyup:true");
    assert_value(&harness, "");

    harness.press(Key::Character("y".into()));
    assert_eq!(
        harness.text_content("#log"),
        "keyup:true|end:|keydown:false|keyup:false"
    );
    assert_value(&harness, "y");
}

#[test]
fn keydown_does_not_edit_text_or_selection_while_composing() {
    use keyboard_types::{Key, Modifiers, NamedKey};

    let mut harness = input_harness();
    harness.type_text("abc");
    harness.press(Key::Named(NamedKey::ArrowLeft));
    harness.ime(preedit("ㅎ"));
    harness.press(Key::Named(NamedKey::Delete));
    harness.press_with(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
    harness.press(Key::Named(NamedKey::Delete));
    harness.ime(preedit(""));
    assert_value(&harness, "abc");

    harness.ime(commit("한"));
    assert_value(&harness, "ab한c");
    harness.press(Key::Named(NamedKey::Delete));
    assert_value(&harness, "ab한");
}
