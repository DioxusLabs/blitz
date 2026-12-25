use anyrender::{Paint, Scene, recording::RenderCommand};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;
#[cfg(target_os = "macos")]
use blitz_traits::events::{UiEvent, UiEventData};
#[cfg(not(target_os = "macos"))]
use keyboard_types::Modifiers;
use keyboard_types::{Key, NamedKey};

fn assert_caret_paint(field: &str) {
    let mut harness = Harness::from_html(&format!(
        r#"<style>#field {{ caret-color: red; }}</style>{field}"#
    ));

    let paint = |harness: &mut Harness| {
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
    };

    assert_eq!(paint(&mut harness), (false, false), "unfocused");

    harness.click("#field");
    harness.press(Key::Named(NamedKey::End));
    assert_eq!(paint(&mut harness), (true, false), "collapsed selection");

    #[cfg(target_os = "macos")]
    {
        harness.dispatch(UiEvent::untimed(UiEventData::AppleStandardKeybinding(
            "moveLeftAndModifySelection:".into(),
        )));
        harness.pump();
    }
    #[cfg(not(target_os = "macos"))]
    harness.press_with(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
    assert_eq!(paint(&mut harness), (false, true), "range selection");
}

#[test]
fn input_caret_is_hidden_over_range_selection() {
    assert_caret_paint(r#"<input id="field" value="abc">"#);
}

#[test]
fn textarea_caret_is_hidden_over_range_selection() {
    assert_caret_paint(r#"<textarea id="field">abc</textarea>"#);
}
