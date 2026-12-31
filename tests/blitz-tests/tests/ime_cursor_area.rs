//! The IME cursor area reported to the shell for the focussed text input.

use blitz_dom::{BoundingRect, DocumentConfig};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, ImePurpose, ShellProvider, Viewport};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct RecordingShell {
    enabled: Mutex<Vec<(bool, Option<BoundingRect>)>>,
    areas: Mutex<Vec<BoundingRect>>,
    purposes: Mutex<Vec<ImePurpose>>,
}
impl RecordingShell {
    fn last_area(&self) -> BoundingRect {
        *self.areas.lock().unwrap().last().unwrap()
    }
}
impl ShellProvider for RecordingShell {
    fn set_ime_enabled(
        &self,
        is_enabled: bool,
        purpose: ImePurpose,
        cursor_area: Option<BoundingRect>,
    ) {
        self.enabled.lock().unwrap().push((is_enabled, cursor_area));
        if is_enabled {
            self.purposes.lock().unwrap().push(purpose);
        }
    }
    fn set_ime_cursor_area(&self, area: BoundingRect) {
        self.areas.lock().unwrap().push(area);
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
    assert_eq!(*shell.enabled.lock().unwrap(), [(true, None)]);
    let BoundingRect {
        x,
        y,
        width,
        height,
    } = shell.last_area();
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
    assert!(shell.last_area().x > x, "typing moves the caret right");

    doc.clear_focus();
    assert_eq!(
        *shell.enabled.lock().unwrap(),
        [(true, None), (false, None)]
    );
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
    let BoundingRect { x, y, height, .. } = shell.last_area();
    assert_eq!(x, 35.0);
    assert!((55.0..60.0).contains(&y), "caret y {y}");
    assert!(y + height <= 155.0);

    doc.scroll_viewport_by(0.0, -40.0);
    doc.resolve_at_time_origin();
    assert_eq!(doc.viewport_scroll().y, 40.0);
    assert_eq!(shell.last_area().y, y - 40.0);
}

#[test]
fn area_of_fixed_input_ignores_page_scroll() {
    let (mut doc, shell) = focus_before_layout(&format!(
        "<textarea id=t style='{TEXTAREA_STYLE}; position: fixed; top: 10px; left: 20px'></textarea>\
         <div style='height: 3000px'></div>"
    ));
    doc.resolve_at_time_origin();
    let before = shell.last_area();
    assert_eq!(before.x, 25.0);

    doc.scroll_viewport_by(0.0, -40.0);
    doc.resolve_at_time_origin();
    assert_eq!(doc.viewport_scroll().y, 40.0);
    assert_eq!(shell.last_area(), before);
}

#[test]
fn moving_focus_enables_the_ime_with_the_new_area() {
    let (mut doc, shell) = focus_before_layout(&format!(
        "<textarea id=t style='{TEXTAREA_STYLE}'></textarea>\
         <textarea id=u style='{TEXTAREA_STYLE}'></textarea>"
    ));
    doc.resolve_at_time_origin();
    let first = shell.last_area();

    let second = doc.query_selector("#u").unwrap().unwrap();
    doc.set_focus_to(second);
    let (is_enabled, area) = *shell.enabled.lock().unwrap().last().unwrap();
    assert!(is_enabled);
    assert!(area.unwrap().y > first.y);

    // The area was passed when enabling, so it isn't reported again.
    doc.resolve_at_time_origin();
    assert_eq!(shell.areas.lock().unwrap().len(), 1);
}

#[test]
fn ime_state_is_resent_to_a_new_shell_provider() {
    for laid_out in [false, true] {
        let (mut doc, _) = focus_before_layout("<input id=t>");
        if laid_out {
            doc.resolve_at_time_origin();
        }
        let shell = Arc::new(RecordingShell::default());
        doc.set_shell_provider(shell.clone());
        doc.resend_ime_state();
        doc.resolve_at_time_origin();

        let area = doc
            .get_node(doc.get_focussed_node_id().unwrap())
            .unwrap()
            .ime_cursor_area();
        let (enabled, areas) = if laid_out {
            ((true, area), vec![])
        } else {
            ((true, None), vec![area.unwrap()])
        };
        assert_eq!(*shell.enabled.lock().unwrap(), [enabled]);
        assert_eq!(*shell.areas.lock().unwrap(), areas);
    }
}

#[test]
fn ime_state_is_not_resent_for_a_focussed_button() {
    let (mut doc, _) = focus_before_layout("<button id=t>b</button>");
    doc.resolve_at_time_origin();
    let shell = Arc::new(RecordingShell::default());
    doc.set_shell_provider(shell.clone());
    doc.resend_ime_state();
    assert!(shell.enabled.lock().unwrap().is_empty());
}

#[test]
fn ime_purpose_follows_the_input_type() {
    for (html, purpose) in [
        ("<input id=t>", ImePurpose::Text),
        ("<textarea id=t></textarea>", ImePurpose::MultilineText),
        ("<input id=t type=password>", ImePurpose::Password),
        ("<input id=t type=number>", ImePurpose::Number),
        ("<input id=t type=tel>", ImePurpose::Phone),
        ("<input id=t type=url>", ImePurpose::Url),
        ("<input id=t type=email>", ImePurpose::Email),
    ] {
        // Enabled by layout, then by re-sending, then by focussing the laid-out input.
        let (mut doc, shell) = focus_before_layout(html);
        doc.resolve_at_time_origin();
        doc.resend_ime_state();
        let input = doc.query_selector("#t").unwrap().unwrap();
        doc.clear_focus();
        doc.set_focus_to(input);
        assert_eq!(*shell.purposes.lock().unwrap(), [purpose; 3], "{html}");
    }
}
