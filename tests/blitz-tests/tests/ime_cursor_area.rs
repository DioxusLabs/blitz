//! The IME cursor area reported to the shell for the focussed text input.

use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, ShellProvider, Viewport};
use std::sync::{Arc, Mutex};

type Area = (f32, f32, f32, f32);

#[derive(Default)]
struct RecordingShell {
    enabled: Mutex<Vec<bool>>,
    areas: Mutex<Vec<Area>>,
    /// The most recent area at the time the IME was last enabled.
    area_when_enabled: Mutex<Option<Area>>,
}
impl RecordingShell {
    fn last_area(&self) -> Area {
        *self.areas.lock().unwrap().last().unwrap()
    }
}
impl ShellProvider for RecordingShell {
    fn set_ime_enabled(&self, is_enabled: bool) {
        self.enabled.lock().unwrap().push(is_enabled);
        if is_enabled {
            *self.area_when_enabled.lock().unwrap() = self.areas.lock().unwrap().last().copied();
        }
    }
    fn set_ime_cursor_area(&self, x: f32, y: f32, width: f32, height: f32) {
        self.areas.lock().unwrap().push((x, y, width, height));
    }
}

/// Parse `body` and focus `#t` before the first layout.
fn focus_before_layout(body: &str) -> (HtmlDocument, Arc<RecordingShell>) {
    let shell = Arc::new(RecordingShell::default());
    let mut doc = HtmlDocument::from_html(
        &format!("<!DOCTYPE html><style>body {{ margin: 0 }}</style>{body}"),
        DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            shell_provider: Some(shell.clone()),
            ..Default::default()
        },
    );
    let input = doc.query_selector("#t").unwrap().unwrap();
    doc.set_focus_to(input);
    (doc, shell)
}

#[test]
fn area_is_reported_after_first_layout_and_only_when_it_changes() {
    let (mut doc, shell) = focus_before_layout(
        "<input id=t style='display: block; width: 100px; height: 60px; padding: 0; border: 0'>",
    );
    assert!(shell.areas.lock().unwrap().is_empty());

    doc.resolve_at_time_origin();
    assert_eq!(*shell.enabled.lock().unwrap(), [true]);
    let (x, y, width, height) = shell.last_area();
    assert_eq!(x, 0.0);
    assert!(width > 0.0 && width < 5.0, "caret width {width}");
    assert!(
        height > 0.0 && y >= 0.0 && y + height <= 60.0,
        "caret y {y} height {height}"
    );
    assert_eq!(shell.areas.lock().unwrap().len(), 1);

    doc.resolve_at_time_origin();
    assert_eq!(shell.areas.lock().unwrap().len(), 1);

    let input = doc.get_focussed_node_id().unwrap();
    doc.with_text_input(input, |mut driver| {
        driver.insert_or_replace_selection("abc")
    });
    doc.resolve_at_time_origin();
    assert_eq!(shell.areas.lock().unwrap().len(), 2);
    assert!(shell.last_area().0 > x, "typing moves the caret right");

    doc.clear_focus();
    assert_eq!(*shell.enabled.lock().unwrap(), [true, false]);
}

const TEXTAREA_STYLE: &str = "display: block; margin: 0; width: 200px; height: 100px; \
                              border: 2px solid; padding: 3px";

#[test]
fn area_counts_offset_once_and_follows_page_scroll() {
    let (mut doc, shell) = focus_before_layout(&format!(
        "<div style='height: 50px'></div>\
         <textarea id=t style='{TEXTAREA_STYLE}; margin-left: 30px'></textarea>\
         <div style='height: 3000px'></div>"
    ));
    doc.resolve_at_time_origin();
    let (x, y, _, height) = shell.last_area();
    assert_eq!(x, 35.0);
    assert!((55.0..60.0).contains(&y), "caret y {y}");
    assert!(y + height <= 155.0);

    doc.scroll_viewport_by(0.0, -40.0);
    doc.resolve_at_time_origin();
    assert_eq!(doc.viewport_scroll().y, 40.0);
    assert_eq!(shell.last_area().1, y - 40.0);
}

#[test]
fn area_of_fixed_input_ignores_page_scroll() {
    let (mut doc, shell) = focus_before_layout(&format!(
        "<textarea id=t style='{TEXTAREA_STYLE}; position: fixed; top: 10px; left: 20px'></textarea>\
         <div style='height: 3000px'></div>"
    ));
    doc.resolve_at_time_origin();
    let before = shell.last_area();
    assert_eq!(before.0, 25.0);

    doc.scroll_viewport_by(0.0, -40.0);
    doc.resolve_at_time_origin();
    assert_eq!(doc.viewport_scroll().y, 40.0);
    assert_eq!(shell.last_area(), before);
}

#[test]
fn moving_focus_reports_the_new_area_before_enabling_the_ime() {
    let (mut doc, shell) = focus_before_layout(&format!(
        "<textarea id=t style='{TEXTAREA_STYLE}'></textarea>\
         <textarea id=u style='{TEXTAREA_STYLE}'></textarea>"
    ));
    doc.resolve_at_time_origin();
    let first = shell.last_area();

    let second = doc.query_selector("#u").unwrap().unwrap();
    doc.set_focus_to(second);
    let area = shell.last_area();
    assert!(area.1 > first.1);
    assert_eq!(*shell.area_when_enabled.lock().unwrap(), Some(area));

    doc.resolve_at_time_origin();
    assert_eq!(shell.areas.lock().unwrap().len(), 2);
}
