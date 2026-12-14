use blitz_test_harness::Harness;
use keyboard_types::{Key, Modifiers};

#[cfg(target_os = "macos")]
const ACTION: Modifiers = Modifiers::META;
#[cfg(not(target_os = "macos"))]
const ACTION: Modifiers = Modifiers::CONTROL;

#[test]
fn select_all_selects_every_inline_root() {
    let mut harness = Harness::from_html(
        r#"<html><body>
        <p>First</p>
        <div>Outer<div>Nested</div>After nested</div>
        <table><tr><td>Cell</td></tr></table>
        <pre>Last
line</pre>
        </body></html>"#,
    );
    harness.press_with(Key::Character("a".into()), ACTION);
    let text = harness.base().get_selected_text().unwrap();
    assert!(text.starts_with("First"), "{text:?}");
    for part in ["Outer", "Nested", "After nested", "Cell"] {
        assert!(text.contains(part), "{part:?} missing from {text:?}");
    }
    assert!(text.ends_with("Last\nline"), "{text:?}");
}

#[test]
fn select_all_without_text_selects_nothing() {
    let mut harness = Harness::from_html("<html><body><div></div></body></html>");
    assert!(!harness.base_mut().select_all_text());
    assert_eq!(harness.base().get_selected_text(), None);
}

#[test]
fn select_all_in_a_text_input_leaves_the_page_alone() {
    let mut harness =
        Harness::from_html(r#"<html><body><p>Page</p><input autofocus value="x"></body></html>"#);
    harness.press_with(Key::Character("a".into()), ACTION);
    assert_eq!(harness.base().get_selected_text(), None);
}
