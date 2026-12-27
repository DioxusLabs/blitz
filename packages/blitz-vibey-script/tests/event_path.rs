//! The path of an event from its target up to the window: which listeners run and when.

use blitz_dom::{Document, DocumentConfig};
use blitz_traits::events::{DomEvent, DomEventData, EventDispatchSource};
use blitz_vibey_script::ScriptDocument;
use keyboard_types::Modifiers;

/// Run `script` in a page with `<div id="parent"><p id="child">`, dispatch a click or an
/// event with `data` at the paragraph, and return what the script pushed to `log`.
fn log_after(script: &str, data: Option<DomEventData>) -> String {
    let mut doc = ScriptDocument::from_html(
        r#"<html><body><div id="parent"><p id="child"></p></div></body></html>"#,
        DocumentConfig::default(),
    );
    doc.eval(&format!(
        r#"
        const log = [];
        const parent_ = document.getElementById("parent");
        const child = document.getElementById("child");
        {script}
        "#
    ));

    let target = doc.inner().query_selector("#child").unwrap().unwrap();
    let data = data.unwrap_or_else(|| {
        let inner = doc.inner();
        let node = inner.get_node(target).unwrap();
        node.synthetic_click_event(Modifiers::empty())
    });
    let source = EventDispatchSource::UserAgent;
    let now = doc.clock_now();
    doc.dispatch_dom_event(DomEvent::new(target, data, source, now));

    doc.eval("__blitz_send_message(log.map(String).join())");
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    doc.take_messages().concat()
}

const LISTEN_EVERYWHERE: &str = r#"
    const names = [[window, "window"], [document, "document"], [parent_, "parent"], [child, "child"]];
    for (const type of ["click", "load"]) {
        for (const [target, name] of names) {
            target.addEventListener(type, (event) => log.push(name + event.eventPhase));
            target.addEventListener(type, (event) => log.push(name + "-c" + event.eventPhase), true);
        }
    }
"#;

#[test]
fn listeners_run_down_to_the_target_and_up_again() {
    assert_eq!(
        log_after(LISTEN_EVERYWHERE, None),
        "window-c1,document-c1,parent-c1,child-c2,child2,parent3,document3,window3"
    );
}

#[test]
fn load_is_captured_but_does_not_bubble_or_reach_the_window() {
    assert_eq!(
        log_after(LISTEN_EVERYWHERE, Some(DomEventData::Load)),
        "document-c1,parent-c1,child-c2,child2"
    );
}

#[test]
fn propagation_can_be_stopped_in_both_phases() {
    let stop = |capture: bool| {
        let script = format!(
            "{LISTEN_EVERYWHERE} parent_.addEventListener('click', (e) => e.stopPropagation(), {capture});"
        );
        log_after(&script, None)
    };
    assert_eq!(stop(true), "window-c1,document-c1,parent-c1");
    assert_eq!(
        stop(false),
        "window-c1,document-c1,parent-c1,child-c2,child2,parent3"
    );
}

#[test]
fn handler_properties_run_once_each() {
    let log = log_after(
        r#"
        for (const [target, name] of [[child, "child"], [document, "document"], [window, "window"]]) {
            target.onclick = (event) => log.push(name, event.currentTarget === target);
        }
        "#,
        None,
    );
    assert_eq!(log, "child,true,document,true,window,true");
}

#[test]
fn handler_of_the_window_does_not_run_at_the_body() {
    let log = log_after(
        r#"
        document.body.onload = () => log.push("window");
        document.body.addEventListener("load", () => log.push("body"), true);
        "#,
        Some(DomEventData::Load),
    );
    assert_eq!(log, "body");
}

#[test]
fn window_listeners_honour_their_options() {
    let log = log_after(
        r#"
        const capturing = () => log.push("capturing");
        window.addEventListener("click", capturing, true);
        window.addEventListener("click", capturing);
        window.removeEventListener("click", capturing);
        window.addEventListener("click", () => log.push("once"), { once: true });
        "#,
        None,
    );
    assert_eq!(log, "capturing,once");
}

#[test]
fn composed_path_lists_the_targets_during_the_dispatch() {
    let log = log_after(
        r#"
        const expected = [child, parent_, document.body, document.documentElement, document, window];
        let seen;
        parent_.addEventListener("click", (event) => {
            seen = event;
            const path = event.composedPath();
            log.push(path.length, expected.every((target, index) => path[index] === target));
        });
        window.addEventListener("click", () => Promise.resolve().then(() => log.push(seen.composedPath().length)));
        "#,
        None,
    );
    assert_eq!(log, "6,true,0");
}
