use blitz_dom::{Document, EventDriver, EventHandler};
use blitz_test_harness::{Harness, key_event, mouse_pointer_event};
use blitz_traits::events::{
    DomEvent, DomEventData, DomEventKind, EventDispatchSource, EventState, KeyState,
    MouseEventButtons, UiEvent, UiEventData,
};
use blitz_traits::node_id::NodeId;
use dioxus_core::prelude::*;
#[cfg(not(target_os = "macos"))]
use keyboard_types::NamedKey;
use keyboard_types::{Key, Modifiers};

#[derive(Default)]
struct SelectionChanges {
    targets: Vec<NodeId>,
    prevent_edits: bool,
}

impl EventHandler for &mut SelectionChanges {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        state: &mut EventState,
    ) {
        match event.data {
            DomEventData::SelectionChange => {
                assert_eq!(event.name(), "selectionchange");
                assert_eq!(event.data.kind(), DomEventKind::SelectionChange);
                assert_eq!(event.source, EventDispatchSource::UserAgent);
                assert_eq!(chain[0], event.target);
                let is_document = event.target == doc.inner().root_node().id;
                assert_eq!(event.bubbles, !is_document);
                assert_eq!(chain.len() == 1, is_document);
                assert!(!event.cancelable);
                self.targets.push(event.target);
            }
            DomEventData::BeforeInput(_) if self.prevent_edits => state.prevent_default(),
            _ => {}
        }
    }
}

impl SelectionChanges {
    fn dispatch(
        &mut self,
        doc: &mut dyn Document,
        events: impl IntoIterator<Item = UiEventData>,
    ) -> Vec<NodeId> {
        let timestamp = doc.inner().frame_time();
        let mut driver = EventDriver::new(doc, &mut *self);
        for event in events {
            driver.handle_ui_event(UiEvent::new(event, timestamp));
        }
        driver.flush_pending_events();
        std::mem::take(&mut self.targets)
    }
}

fn keydown(key: Key, modifiers: Modifiers) -> UiEventData {
    UiEventData::KeyDown(key_event(key, KeyState::Pressed, modifiers))
}

#[test]
fn document_selection_changes_only_when_endpoints_change() {
    assert_eq!("selectionchange".parse(), Ok(DomEventKind::SelectionChange));
    assert_eq!(
        "onselectionchange".parse(),
        Ok(DomEventKind::SelectionChange)
    );

    let mut harness = Harness::from_html(
        "<p id='text' style='font: 20px/24px monospace'>some selectable text</p>",
    );
    let rect = harness.layout_rect("#text");
    let start = mouse_pointer_event(rect.x + 2.0, rect.y + 10.0);
    let end = mouse_pointer_event(rect.x + 160.0, rect.y + 10.0);
    let mut doc = harness.base_mut();
    let root = doc.root_node().id;
    let mut changes = SelectionChanges::default();

    assert_eq!(
        changes.dispatch(&mut *doc, [UiEventData::PointerDown(start)]),
        [root]
    );
    assert_eq!(
        changes.dispatch(&mut *doc, [UiEventData::PointerMove(end.clone())]),
        [root]
    );
    assert!(doc.has_text_selection());
    assert!(
        changes
            .dispatch(&mut *doc, [UiEventData::PointerMove(end)])
            .is_empty()
    );

    doc.clear_text_selection();
    assert_eq!(changes.dispatch(&mut *doc, []), [root]);
    doc.clear_text_selection();
    assert!(changes.dispatch(&mut *doc, []).is_empty());
}

#[test]
fn draining_the_queue_clears_an_evicted_selectionchange() {
    let mut harness = Harness::from_html("<p id='text'>abc</p>");
    let text = harness.node("#text");
    let mut doc = harness.base_mut();
    let root = doc.root_node().id;
    let timestamp = doc.frame_time();
    let mut changes = SelectionChanges::default();

    doc.set_text_selection(text, 0, text, 1);
    for _ in 0..1024 {
        doc.queue_event(DomEvent::new(
            root,
            DomEventData::SelectStart,
            EventDispatchSource::Script,
            timestamp,
        ));
    }
    doc.clear_text_selection();
    assert!(changes.dispatch(&mut *doc, []).is_empty());
    assert!(!doc.has_pending_events());
    doc.set_text_selection(text, 0, text, 1);
    assert_eq!(changes.dispatch(&mut *doc, []), [root]);
}

#[test]
fn native_text_control_caret_selection_and_edit_events() {
    #[cfg(target_os = "macos")]
    let select_modifier = Modifiers::META;
    #[cfg(not(target_os = "macos"))]
    let select_modifier = Modifiers::CONTROL;

    for html in [
        "<input id='field' value='alpha'>",
        "<textarea id='field'>alpha</textarea>",
    ] {
        let mut harness = Harness::from_html(&format!(
            "<style>#field {{ width:220px; height:40px; font:20px/24px monospace; padding:0; border:0 }}</style>{html}"
        ));
        let field = harness.node("#field");
        let rect = harness.layout_rect("#field");
        let at = |x| mouse_pointer_event(rect.x + x, rect.y + 12.0);
        let start = at(1.0);
        let end = at(190.0);
        let mut released = start.clone();
        released.buttons = MouseEventButtons::None;
        let mut doc = harness.base_mut();
        let mut changes = SelectionChanges::default();

        assert_eq!(
            changes.dispatch(&mut *doc, [UiEventData::PointerDown(end)]),
            [field]
        );
        assert_eq!(
            changes.dispatch(&mut *doc, [UiEventData::PointerMove(start.clone())]),
            [field]
        );
        assert!(
            changes
                .dispatch(
                    &mut *doc,
                    [
                        UiEventData::PointerMove(start),
                        UiEventData::PointerUp(released)
                    ]
                )
                .is_empty()
        );

        let select_all = || keydown(Key::Character("a".into()), select_modifier);
        #[cfg(target_os = "macos")]
        let right = || UiEventData::AppleStandardKeybinding("moveRight:".into());
        #[cfg(not(target_os = "macos"))]
        let right = || keydown(Key::Named(NamedKey::ArrowRight), Modifiers::empty());
        #[cfg(target_os = "macos")]
        let left = || UiEventData::AppleStandardKeybinding("moveLeftAndModifySelection:".into());
        #[cfg(not(target_os = "macos"))]
        let left = || keydown(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
        assert_eq!(changes.dispatch(&mut *doc, [select_all()]), [field]);
        assert!(changes.dispatch(&mut *doc, [select_all()]).is_empty());
        assert_eq!(changes.dispatch(&mut *doc, [right()]), [field]);
        assert!(changes.dispatch(&mut *doc, [right()]).is_empty());
        assert_eq!(
            changes.dispatch(&mut *doc, [left(), right()]),
            [field, field]
        );

        let type_text = || keydown(Key::Character("z".into()), Modifiers::empty());
        changes.prevent_edits = true;
        assert!(changes.dispatch(&mut *doc, [type_text()]).is_empty());
        changes.prevent_edits = false;
        assert_eq!(changes.dispatch(&mut *doc, [type_text()]), [field]);
        #[cfg(target_os = "macos")]
        let delete = UiEventData::AppleStandardKeybinding("deleteBackward:".into());
        #[cfg(not(target_os = "macos"))]
        let delete = keydown(Key::Named(NamedKey::Backspace), Modifiers::empty());
        assert_eq!(changes.dispatch(&mut *doc, [delete]), [field]);
    }
}

#[test]
fn dioxus_selectionchange_reports_the_native_caret() {
    fn app() -> Element {
        let mut seen = use_signal(String::new);
        rsx! {
            input {
                id: "field",
                value: "a💜b",
                onselectionchange: move |event| {
                    let selection = event.data().selection().unwrap();
                    seen.set(format!("{:?}", selection.range()));
                }
            }
            output { id: "seen", "{seen}" }
        }
    }

    let mut harness = Harness::from_component(app);
    let field = harness.node("#field");
    harness
        .base_mut()
        .with_text_input(field, |mut driver| driver.select_byte_range(5, 5));
    harness.pump();
    assert_eq!(harness.text_content("#seen"), "3..3");
}
