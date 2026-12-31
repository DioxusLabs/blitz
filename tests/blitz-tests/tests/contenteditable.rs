//! Minimal `contenteditable` support for custom rich-text editors:
//! focusability, OS IME lifecycle + composition events, `set_ime_cursor_area`,
//! and `inline_cursor_rect`.

use blitz_dom::{DocumentConfig, NodeId, QualName, local_name, ns};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::Harness;
use blitz_traits::{
    events::{BlitzImeEvent, UiEvent, UiEventData},
    shell::{ColorScheme, ShellProvider, Viewport},
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct RecordingShell {
    ime_enabled: Mutex<Vec<bool>>,
    ime_areas: Mutex<Vec<(f32, f32, f32, f32)>>,
}

impl ShellProvider for RecordingShell {
    fn set_ime_enabled(&self, is_enabled: bool) {
        self.ime_enabled.lock().unwrap().push(is_enabled);
    }

    fn set_ime_cursor_area(&self, x: f32, y: f32, width: f32, height: f32) {
        self.ime_areas.lock().unwrap().push((x, y, width, height));
    }
}

fn make_doc(html: &str, shell: Arc<RecordingShell>) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            shell_provider: Some(shell as _),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

fn node_id(doc: &HtmlDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().expect(selector)
}

fn contenteditable_attr() -> QualName {
    QualName::new(None, ns!(), local_name!("contenteditable"))
}

#[test]
fn contenteditable_focusability_and_ime_lifecycle() {
    let shell = Arc::new(RecordingShell::default());
    let mut doc = make_doc(
        r#"<html><body>
            <div id="a" contenteditable>a</div>
            <div id="b" contenteditable="true">b</div>
            <div id="c" contenteditable="plaintext-only">c</div>
            <div id="d" contenteditable="false">d</div>
            <div id="e">e</div>
        </body></html>"#,
        shell.clone(),
    );

    assert!(doc.get_node(node_id(&doc, "#a")).unwrap().is_focussable());
    assert!(doc.get_node(node_id(&doc, "#b")).unwrap().is_focussable());
    assert!(doc.get_node(node_id(&doc, "#c")).unwrap().is_focussable());
    assert!(!doc.get_node(node_id(&doc, "#d")).unwrap().is_focussable());
    assert!(!doc.get_node(node_id(&doc, "#e")).unwrap().is_focussable());

    let b = node_id(&doc, "#b");
    assert!(doc.set_focus_to(b));
    assert_eq!(*shell.ime_enabled.lock().unwrap(), vec![true]);

    doc.set_ime_cursor_area(12.0, 34.0, 2.0, 18.0);
    assert_eq!(
        *shell.ime_areas.lock().unwrap().last().unwrap(),
        (12.0, 34.0, 2.0, 18.0)
    );

    // Turning off contenteditable while focused disables IME and focusability.
    doc.mutate()
        .set_attribute(b, contenteditable_attr(), "false");
    assert!(!doc.get_node(b).unwrap().is_focussable());
    assert_eq!(*shell.ime_enabled.lock().unwrap(), vec![true, false]);

    // Turning it back on re-enables both.
    doc.mutate().set_attribute(b, contenteditable_attr(), "");
    assert!(doc.get_node(b).unwrap().is_focussable());
    assert_eq!(*shell.ime_enabled.lock().unwrap(), vec![true, false, true]);

    // Blurring disables IME.
    doc.clear_focus();
    assert_eq!(
        *shell.ime_enabled.lock().unwrap(),
        vec![true, false, true, false]
    );
}

#[test]
fn clicking_child_inside_contenteditable_focuses_host_and_routes_ime() {
    let mut harness = Harness::from_html(
        r#"<html><body style="margin:0">
            <div id="editor" contenteditable="true" style="width:200px; height:80px;">
                <p id="p" style="margin:0">Hello world</p>
            </div>
        </body></html>"#,
    );

    harness.click("#p");
    assert_eq!(harness.focused(), Some(harness.node("#editor")));

    let preedit = |text: &str| {
        UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Preedit(
            text.into(),
            Some((text.len(), text.len())),
        )))
    };
    let commit =
        |text: &str| UiEvent::untimed(UiEventData::Ime(BlitzImeEvent::Commit(text.into())));

    let events: Vec<String> = harness
        .dispatch_recorded([preedit("ㅎ"), preedit("한"), commit("한")])
        .into_iter()
        .filter(|name| {
            matches!(
                name.as_str(),
                "compositionstart" | "compositionupdate" | "compositionend" | "beforeinput"
            )
        })
        .collect();

    assert_eq!(
        events,
        vec![
            "compositionstart",
            "compositionupdate",
            "compositionupdate",
            "beforeinput",
            "compositionend",
        ]
    );
}

#[test]
fn inline_cursor_rect_tracks_offsets_in_viewport_coords() {
    let shell = Arc::new(RecordingShell::default());
    let doc = make_doc(
        r#"<html><body style="margin:0">
            <div style="padding: 10px 0 0 20px;">
                <p id="p" style="margin:0; font-size:16px; line-height:20px;">Hello world</p>
            </div>
        </body></html>"#,
        shell,
    );

    let p = node_id(&doc, "#p");
    let start = doc
        .inline_cursor_rect(p, 0, blitz_dom::Affinity::Downstream, 2.0)
        .expect("cursor rect at offset 0");
    let mid = doc
        .inline_cursor_rect(p, 5, blitz_dom::Affinity::Downstream, 2.0)
        .expect("cursor rect at offset 5");

    assert!((start.x - 20.0).abs() < 1.0, "start.x={}", start.x);
    assert!((start.y - 10.0).abs() < 2.0, "start.y={}", start.y);
    assert!(
        (start.width - 2.0).abs() < 0.01,
        "start.width={}",
        start.width
    );
    assert!(start.height > 10.0, "start.height={}", start.height);
    assert!(
        mid.x > start.x,
        "mid.x={} should be > start.x={}",
        mid.x,
        start.x
    );
    assert!((mid.y - start.y).abs() < 0.01);
}
