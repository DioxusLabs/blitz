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
}
impl ShellProvider for RecordingShell {
    fn set_ime_enabled(&self, is_enabled: bool) {
        self.enabled.lock().unwrap().push(is_enabled);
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
        "<input id=t style='display: block; width: 100px; height: 20px; padding: 0; border: 0'>",
    );
    assert!(shell.areas.lock().unwrap().is_empty());

    doc.resolve_at_time_origin();
    assert_eq!(*shell.enabled.lock().unwrap(), [true]);
    assert_eq!(*shell.areas.lock().unwrap(), [(0.0, 0.0, 100.0, 20.0)]);

    doc.resolve_at_time_origin();
    assert_eq!(shell.areas.lock().unwrap().len(), 1);

    doc.clear_focus();
    assert_eq!(*shell.enabled.lock().unwrap(), [true, false]);
}
