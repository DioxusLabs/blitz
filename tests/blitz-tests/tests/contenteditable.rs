//! Minimal `contenteditable` support for custom rich-text editors:
//! focusability, OS IME lifecycle + composition events, `set_ime_cursor_area`,
//! and `inline_cursor_rect`.

use blitz_dom::{
    BoundingRect, Document, DocumentConfig, EventDriver, EventHandler, NodeId, Point, QualName,
    local_name, ns,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::Harness;
use blitz_traits::{
    events::{BlitzImeEvent, DomEvent, DomEventData, EventState, UiEvent, UiEventData},
    shell::{ColorScheme, ImePurpose, ShellProvider, Viewport},
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct RecordingShell {
    ime_enabled: Mutex<Vec<bool>>,
    ime_areas: Mutex<Vec<BoundingRect>>,
}

impl ShellProvider for RecordingShell {
    fn set_ime_enabled(
        &self,
        is_enabled: bool,
        _purpose: ImePurpose,
        cursor_area: Option<BoundingRect>,
    ) {
        assert_eq!(cursor_area.is_some(), is_enabled);
        self.ime_enabled.lock().unwrap().push(is_enabled);
    }

    fn set_ime_cursor_area(&self, area: BoundingRect) {
        self.ime_areas.lock().unwrap().push(area);
    }
}

fn make_doc(html: &str, shell: Arc<RecordingShell>) -> HtmlDocument {
    make_scaled_doc(html, shell, 1.0)
}

fn make_scaled_doc(html: &str, shell: Arc<RecordingShell>, scale: f32) -> HtmlDocument {
    let size = (400.0 * scale, 300.0 * scale);
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(
                size.0 as u32,
                size.1 as u32,
                scale,
                ColorScheme::Light,
            )),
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

    let area = BoundingRect {
        x: 12.0,
        y: 34.0,
        width: 2.0,
        height: 18.0,
    };
    doc.set_ime_cursor_area(area);
    assert_eq!(shell.ime_areas.lock().unwrap().last(), Some(&area));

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

struct CompositionLog<'a>(&'a mut Vec<String>);

impl EventHandler for CompositionLog<'_> {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        match &event.data {
            DomEventData::CompositionStart(_) => self.0.push("start".into()),
            DomEventData::CompositionUpdate(e) => self.0.push(format!("update:{}", e.data)),
            DomEventData::CompositionEnd(e) => self.0.push(format!("end:{}", e.data)),
            DomEventData::BeforeInput(_) => self.0.push("beforeinput".into()),
            _ => {}
        }
    }
}

fn focused_editor() -> HtmlDocument {
    let mut doc = make_doc(
        r#"<div id="editor" contenteditable>a</div>"#,
        Arc::new(RecordingShell::default()),
    );
    let editor = node_id(&doc, "#editor");
    doc.set_focus_to(editor);
    doc
}

fn send_ime(doc: &mut HtmlDocument, events: &mut Vec<String>, event: BlitzImeEvent) {
    EventDriver::new(doc, CompositionLog(events))
        .handle_ui_event(UiEvent::untimed(UiEventData::Ime(event)));
}

#[test]
fn cancelled_composition_ends_without_input() {
    let mut doc = focused_editor();
    let mut events = Vec::new();
    send_ime(
        &mut doc,
        &mut events,
        BlitzImeEvent::Preedit("x".into(), None),
    );
    send_ime(
        &mut doc,
        &mut events,
        BlitzImeEvent::Preedit("".into(), None),
    );
    send_ime(&mut doc, &mut events, BlitzImeEvent::Disabled);
    assert_eq!(events, ["start", "update:x", "end:"]);
}

#[test]
fn blur_during_composition_ends_it_with_the_composed_text() {
    let mut doc = focused_editor();
    let mut events = Vec::new();
    send_ime(
        &mut doc,
        &mut events,
        BlitzImeEvent::Preedit("x".into(), None),
    );
    doc.clear_focus();
    EventDriver::new(&mut doc, CompositionLog(&mut events)).flush_pending_events();
    assert_eq!(events, ["start", "update:x", "end:x"]);
}

#[test]
fn inline_cursor_rect_accounts_for_page_scroll_and_scale() {
    for scale in [1.0, 2.0] {
        let mut doc = make_scaled_doc(
            r#"<body style="margin:0"><div style="height:200px"></div>
            <p id="p" style="margin:0; font-size:16px; line-height:20px;">Hello</p>
            <div style="height:1000px"></div>"#,
            Arc::new(RecordingShell::default()),
            scale,
        );
        doc.set_viewport_scroll(Point { x: 0.0, y: 150.0 });
        let rect = doc
            .inline_cursor_rect(node_id(&doc, "#p"), 0, blitz_dom::Affinity::Downstream, 2.0)
            .unwrap();
        assert!((rect.y - 50.0).abs() < 2.0, "{rect:?} at scale {scale}");
        assert!((rect.width - 2.0).abs() < 0.01, "{rect:?} at scale {scale}");
        assert!(
            (10.0..=22.0).contains(&rect.height),
            "{rect:?} at scale {scale}"
        );
    }
}

#[test]
fn contenteditable_is_inherited_and_clicks_focus_the_outermost_host() {
    let mut harness = Harness::from_html(
        r##"<html><body style="margin:0">
            <div id="editor" contenteditable>
                <p><a id="link" href="#">link</a></p>
                <div id="nested" contenteditable="true">nested</div>
                <div contenteditable="false">
                    <a id="island-link" href="#">link</a>
                    <div id="island-host" contenteditable>host</div>
                </div>
            </div>
        </body></html>"##,
    );
    let cases = [
        ("#link", true, "#editor"),
        ("#nested", true, "#editor"),
        ("#island-link", false, "#island-link"),
        ("#island-host", true, "#island-host"),
    ];
    for (selector, editable, focused) in cases {
        let node = harness.node(selector);
        let is_editable = harness.doc.get_node(node).unwrap().is_contenteditable();
        assert_eq!(is_editable, editable, "{selector}");
        harness.click(selector);
        assert_eq!(harness.focused(), Some(harness.node(focused)), "{selector}");
    }
}

#[test]
fn contenteditable_updates_descendants_on_attribute_change_and_insertion() {
    let shell = Arc::new(RecordingShell::default());
    let mut doc = make_doc(
        r##"<div id="editor"><p id="p" tabindex="0"><a id="link" href="#">link</a></p></div>
        <a id="outside" href="#">outside</a>"##,
        shell.clone(),
    );
    let [editor, p, link, outside] =
        ["#editor", "#p", "#link", "#outside"].map(|selector| node_id(&doc, selector));
    doc.set_focus_to(p);

    doc.mutate()
        .set_attribute(editor, contenteditable_attr(), "true");
    let node = |doc: &HtmlDocument, id| {
        let node = doc.get_node(id).unwrap();
        (node.is_contenteditable(), node.is_focussable())
    };
    assert_eq!(node(&doc, link), (true, false));
    assert_eq!(*shell.ime_enabled.lock().unwrap(), [true]);

    doc.mutate().append_children(p, &[outside]);
    assert_eq!(node(&doc, outside), (true, false));

    doc.mutate().clear_attribute(editor, contenteditable_attr());
    assert_eq!(node(&doc, link), (false, true));
    assert_eq!(node(&doc, outside), (false, true));
    assert_eq!(*shell.ime_enabled.lock().unwrap(), [true, false]);
}
