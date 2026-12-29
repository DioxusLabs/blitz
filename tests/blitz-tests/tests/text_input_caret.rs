use std::time::Duration;

use anyrender::{Paint, Scene, recording::RenderCommand};
use blitz_dom::{DEFAULT_CARET_BLINK_INTERVAL, QualName, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;
use blitz_traits::events::{BlitzImeEvent, UiEvent, UiEventData};
use blitz_traits::time::Timestamp;
use keyboard_types::{Key, Modifiers, NamedKey};

fn paint_caret_and_selection(harness: &mut Harness) -> (bool, bool) {
    let mut scene = Scene::new();
    paint_scene(&mut scene, &mut harness.base_mut(), 1.0, 800, 600, 0, 0);
    let has_fill = |rgb| {
        scene.commands.iter().any(|command| {
            matches!(command, RenderCommand::Fill(fill)
                if matches!(fill.brush, Paint::Solid(color)
                    if color.to_rgba8().to_u8_array() == rgb))
        })
    };
    (has_fill([255, 0, 0, 255]), has_fill([180, 213, 255, 255]))
}

fn at_ms(ms: u64) -> Timestamp {
    Timestamp::from_duration(Duration::from_millis(ms))
}

fn assert_caret_paint(field: &str) {
    let mut harness = Harness::from_html(&format!(
        r#"<style>#field {{ caret-color: red; }}</style>{field}"#
    ));

    assert_eq!(
        paint_caret_and_selection(&mut harness),
        (false, false),
        "unfocused"
    );

    harness.click("#field");
    harness.press(Key::Named(NamedKey::End));
    assert_eq!(
        paint_caret_and_selection(&mut harness),
        (true, false),
        "collapsed selection"
    );

    harness.press_with(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
    assert_eq!(
        paint_caret_and_selection(&mut harness),
        (false, true),
        "range selection"
    );
}

#[test]
fn input_caret_is_hidden_over_range_selection() {
    assert_caret_paint(r#"<input id="field" value="abc">"#);
}

#[test]
fn textarea_caret_is_hidden_over_range_selection() {
    assert_caret_paint(r#"<textarea id="field">abc</textarea>"#);
}

#[test]
fn caret_blinks_deterministically_and_schedules_wakeup() {
    let mut harness = Harness::from_html(
        r#"<style>#field { caret-color: red; }</style><input id="field" value="abc">"#,
    );

    assert!(!harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), None);

    harness.click("#field");
    harness.base_mut().resolve_frame(Timestamp::ZERO);
    assert!(harness.base().is_caret_visible());
    assert!(!harness.base().is_animating());
    assert_eq!(
        harness.base().needs_wakeup_at(),
        Some(Timestamp::from_duration(DEFAULT_CARET_BLINK_INTERVAL))
    );
    assert_eq!(paint_caret_and_selection(&mut harness), (true, false));

    // Half-period toggle hides caret; repeating resolve at the same timestamp is idempotent.
    harness.base_mut().resolve_frame(at_ms(530));
    assert!(!harness.base().is_caret_visible());
    harness.base_mut().resolve_frame(at_ms(530));
    assert!(!harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), Some(at_ms(1060)));
    assert_eq!(paint_caret_and_selection(&mut harness), (false, false));

    // Full period restores caret visibility.
    harness.base_mut().resolve_frame(at_ms(1060));
    assert!(harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), Some(at_ms(1590)));
    assert_eq!(paint_caret_and_selection(&mut harness), (true, false));

    // Disabling blink keeps caret steadily visible with no wakeup.
    harness.base_mut().set_caret_blink_interval(None);
    harness.base_mut().resolve_frame(at_ms(1590));
    assert!(harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), None);

    harness
        .base_mut()
        .set_caret_blink_interval(Some(Duration::ZERO));
    harness.base_mut().resolve_frame(at_ms(2120));
    assert!(harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), None);
}

#[test]
fn caret_blink_resets_on_input_navigation_and_value_mutation() {
    let mut harness = Harness::from_html(
        r#"<style>#field { caret-color: red; }</style><input id="field" value="abc">"#,
    );
    let input = harness.node("#field");

    harness.click("#field");
    harness.tick(0.53);
    assert!(!harness.base().is_caret_visible());

    // Cursor movement resets caret immediately to visible and re-anchors on next resolve.
    harness.press(Key::Named(NamedKey::ArrowLeft));
    assert!(harness.base().is_caret_visible());
    harness.tick(0.53);
    assert!(!harness.base().is_caret_visible());

    // Programmatic value attribute mutation resets caret to visible.
    {
        let mut base = harness.base_mut();
        let mut mutator = base.mutate();
        mutator.set_attribute(
            input,
            QualName::new(None, ns!(), local_name!("value")),
            "xyz",
        );
    }
    assert!(harness.base().is_caret_visible());
    harness.pump();
    assert!(harness.base().is_caret_visible());
    harness.tick(0.54);
    assert!(!harness.base().is_caret_visible());

    // Clicking inside the already-focused input resets caret to visible.
    harness.click("#field");
    assert!(harness.base().is_caret_visible());
    assert_eq!(paint_caret_and_selection(&mut harness), (true, false));
}

#[test]
fn caret_blink_pauses_on_window_blur_without_blurring_dom_focus() {
    let mut harness = Harness::from_html(
        r#"<style>#field { caret-color: red; }</style><input id="field" value="abc">"#,
    );
    let input = harness.node("#field");

    harness.click("#field");
    harness.base_mut().resolve_frame(Timestamp::ZERO);
    assert!(harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), Some(at_ms(530)));

    harness.dispatch(UiEvent::new(UiEventData::WindowBlur, at_ms(200)));
    assert_eq!(harness.focused(), Some(input));
    assert!(!harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), None);
    assert_eq!(paint_caret_and_selection(&mut harness), (false, false));

    harness.dispatch(UiEvent::new(UiEventData::WindowFocus, at_ms(800)));
    assert_eq!(harness.focused(), Some(input));
    assert!(harness.base().is_caret_visible());
    assert!(harness.base().needs_wakeup_at().is_some());
    assert_eq!(paint_caret_and_selection(&mut harness), (true, false));
}

#[test]
fn caret_blink_holds_steady_during_ime_preedit_and_propagates_to_subdocuments() {
    let mut harness = Harness::from_html(
        r#"<style>#field { caret-color: red; }</style><input id="field" value="abc">"#,
    );
    harness.click("#field");
    harness.base_mut().resolve_frame(Timestamp::ZERO);

    // Active IME preedit holds caret steadily visible without scheduling wakeups.
    harness.dispatch(UiEvent::new(
        UiEventData::Ime(BlitzImeEvent::Preedit("ab".into(), Some((2, 2)))),
        at_ms(100),
    ));
    harness.base_mut().resolve_frame(at_ms(630));
    assert!(harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), None);

    // Committing IME composition resumes blinking.
    harness.dispatch(UiEvent::new(
        UiEventData::Ime(BlitzImeEvent::Commit("ab".into())),
        at_ms(700),
    ));
    harness.base_mut().resolve_frame(at_ms(700));
    assert!(harness.base().is_caret_visible());
    assert_eq!(harness.base().needs_wakeup_at(), Some(at_ms(1230)));

    // Sub-document wakeup and window-focus / interval propagation.
    let mut parent =
        Harness::from_html(r#"<iframe id="frame" style="width: 300px; height: 200px;"></iframe>"#);
    let mut child = Harness::from_html(r#"<input id="inner" value="hello">"#);
    child.click("#inner");
    let frame_id = parent.node("#frame");
    parent
        .base_mut()
        .set_sub_document(frame_id, Box::new(child.into_inner()));
    parent.base_mut().resolve_frame(at_ms(300));
    assert_eq!(parent.base().needs_wakeup_at(), Some(at_ms(530)));

    parent.dispatch(UiEvent::new(UiEventData::WindowBlur, at_ms(400)));
    assert_eq!(parent.base().needs_wakeup_at(), None);
    assert!(
        !parent
            .base()
            .get_node(frame_id)
            .unwrap()
            .subdoc()
            .unwrap()
            .inner()
            .is_caret_visible()
    );

    parent.dispatch(UiEvent::new(UiEventData::WindowFocus, at_ms(500)));
    assert!(
        parent
            .base()
            .get_node(frame_id)
            .unwrap()
            .subdoc()
            .unwrap()
            .inner()
            .is_caret_visible()
    );
    parent.base_mut().set_caret_blink_interval(None);
    assert_eq!(parent.base().needs_wakeup_at(), None);
}
