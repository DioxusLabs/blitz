//! `element.click()` and the default action of a `click` from script

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use blitz_dom::{Document, DocumentConfig};
use blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, DomEvent, EventDispatchSource, MouseEventButton,
    MouseEventButtons, PointerCoords, PointerDetails, UiEvent, UiEventData,
};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{FileDialogFilter, ShellProvider};
use blitz_vibey_script::ScriptDocument;
use keyboard_types::Modifiers;

/// Collects the URLs navigated to
#[derive(Default)]
struct Navigation(Mutex<Vec<String>>);

/// Counts the file dialogs opened
#[derive(Default)]
struct Dialogs(AtomicUsize);

impl ShellProvider for Dialogs {
    fn open_file_dialog(&self, _: bool, _: Option<FileDialogFilter>) -> Vec<PathBuf> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Vec::new()
    }
}

impl NavigationProvider for Navigation {
    fn navigate_to(&self, options: NavigationOptions) {
        self.0.lock().unwrap().push(options.url.to_string());
    }
}

/// Run `script` in a page with `body` as its content, then the events that it caused.
/// Returns `log`, joined by commas, and the URLs navigated to.
fn run(body: &str, script: &str) -> (String, Vec<String>) {
    let navigation = Arc::new(Navigation::default());
    let mut doc = ScriptDocument::from_html(
        &format!("<html><body>{body}</body></html>"),
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            navigation_provider: Some(navigation.clone()),
            ..Default::default()
        },
    );
    doc.inner_mut().resolve_at_time_origin();
    doc.eval(&format!(
        r#"
        const log = [];
        const at = document.getElementById("at");
        {script}
        "#
    ));
    doc.poll(None);
    doc.eval("__blitz_send_message(log.map(String).join())");
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    let urls = navigation.0.lock().unwrap().clone();
    (doc.take_messages().concat(), urls)
}

fn click_by_user(doc: &mut ScriptDocument) {
    let event = {
        let inner = doc.inner();
        let node_id = inner.query_selector("#at").unwrap().unwrap();
        let node = inner.get_node(node_id).unwrap();
        let data = node.synthetic_click_event(Modifiers::empty());
        DomEvent::new(
            node_id,
            data,
            EventDispatchSource::UserAgent,
            inner.frame_time(),
        )
    };
    doc.dispatch_dom_event(event);
}

#[test]
fn listeners_run_before_click_returns() {
    let (log, _) = run(
        r#"<p><b id="at"></b></p>"#,
        r#"
        document.body.addEventListener("click", (event) => {
            log.push(event.target === at, event.bubbles, event.cancelable, event.isTrusted);
        });
        at.click();
        log.push("after");
        "#,
    );
    assert_eq!(log, "true,true,true,false,after");
}

#[test]
fn links_are_followed_unless_prevented() {
    let link = r#"<a href="/next"><b id="at"></b></a>"#;
    let next = ["https://example.test/next"];
    assert_eq!(run(link, "at.click();").1, next);
    let dispatch = r#"at.dispatchEvent(new MouseEvent("click", { bubbles: true }));"#;
    assert_eq!(run(link, dispatch).1, next);

    let prevented = "at.parentNode.onclick = (event) => event.preventDefault(); at.click();";
    assert!(run(link, prevented).1.is_empty());
    // Only a `MouseEvent` has a default action
    let plain = r#"at.dispatchEvent(new Event("click", { bubbles: true }));"#;
    assert!(run(link, plain).1.is_empty());
}

#[test]
fn checkbox_toggles_and_reports_the_change() {
    let (log, _) = run(
        r#"<label id="at"><input type="checkbox" id="box"></label>"#,
        r#"
        const box = document.getElementById("box");
        box.onchange = () => log.push("change");
        box.click();
        log.push(box.checked);
        at.click();
        log.push(box.checked);
        "#,
    );
    assert_eq!(log, "change,true,change,false");
}

#[test]
fn button_submits_its_form() {
    let (log, _) = run(
        r#"<form id="form"><button id="at">Send</button></form>"#,
        r#"
        document.getElementById("form").onsubmit = (event) => {
            log.push("submit");
            event.preventDefault();
        };
        at.click();
        "#,
    );
    assert_eq!(log, "submit");
}

#[test]
fn disabled_and_running_clicks_do_nothing() {
    let (log, _) = run(
        r#"<button id="at"></button>"#,
        r#"
        at.onclick = () => { log.push("click"); at.click(); };
        at.click();
        at.disabled = true;
        at.click();
        "#,
    );
    assert_eq!(log, "click");
}

#[test]
fn label_activates_its_control_once() {
    for control in ["<input id=control type=submit>", "<input id=control>"] {
        let (log, _) = run(
            &format!(r#"<form id="form"><label id="at">{control}</label></form>"#),
            r#"
            document.getElementById("form").onsubmit = (event) => {
                log.push("submit");
                event.preventDefault();
            };
            at.click();
            document.getElementById("control").click();
            "#,
        );
        let expected = if control.contains("submit") {
            "submit,submit"
        } else {
            ""
        };
        assert_eq!(log, expected, "{control}");
    }
}

#[test]
fn click_that_does_not_bubble_only_activates_its_target() {
    let click = r#"at.dispatchEvent(new MouseEvent("click"));"#;
    assert!(
        run(r#"<a href="/next"><b id="at"></b></a>"#, click)
            .1
            .is_empty()
    );
    let urls = run(r#"<a href="/next" id="at"></a>"#, click).1;
    assert_eq!(urls, ["https://example.test/next"]);
}

#[test]
fn click_on_text_activates_its_ancestors() {
    let link = r#"<a href="/next" id="at">text<!-- comment --></a>"#;
    let next = ["https://example.test/next"];
    for child in ["firstChild", "lastChild"] {
        let click = |init| format!(r#"at.{child}.dispatchEvent(new MouseEvent("click", {init}));"#);
        assert_eq!(run(link, &click("{ bubbles: true }")).1, next);
        assert!(run(link, &click("{}")).1.is_empty());
    }
    let outside = r#"
        for (const node of [document, document.createTextNode("")]) {
            node.dispatchEvent(new MouseEvent("click", { bubbles: true }));
        }
        "#;
    assert!(run(link, outside).1.is_empty());
}

// Not valid HTML, but common
#[test]
fn button_in_a_link_follows_it() {
    let link = r#"<a href="/next"><button id="at"></button></a>"#;
    assert_eq!(run(link, "at.click();").1, ["https://example.test/next"]);
}

#[test]
fn fieldset_disables_controls_outside_its_first_legend() {
    let (log, _) = run(
        r#"<fieldset disabled>
            <legend><button id="legend"></button></legend>
            <p><button id="at"></button></p>
        </fieldset>"#,
        r#"
        at.onclick = () => log.push("field");
        document.getElementById("legend").onclick = () => log.push("legend");
        at.click();
        document.getElementById("legend").click();
        "#,
    );
    assert_eq!(log, "legend");
}

#[test]
fn clicks_from_their_own_events_end() {
    let (log, _) = run(
        r#"<form id="form"><button id="at"></button><input type="checkbox" id="box"></form>"#,
        r#"
        document.getElementById("form").onsubmit = (event) => {
            log.push("submit");
            event.preventDefault();
            at.click();
        };
        at.click();
        const box = document.getElementById("box");
        let changes = 0;
        box.onchange = () => {
            changes += 1;
            try {
                box.dispatchEvent(new MouseEvent("click"));
            } catch (error) {
                log.push(error.name);
            }
        };
        box.click();
        log.push(changes < 100);
        "#,
    );
    assert_eq!(log, "submit,RangeError,true");
}

#[test]
fn file_dialog_and_new_window_need_input_by_the_user() {
    let navigation = Arc::new(Navigation::default());
    let dialogs = Arc::new(Dialogs::default());
    let mut doc = ScriptDocument::from_html(
        r#"<html><body>
            <button id="at"></button>
            <label id="label"><input type="file" id="file"></label>
            <a href="/next" target="_blank" id="link"></a>
        </body></html>"#,
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            navigation_provider: Some(navigation.clone()),
            shell_provider: Some(dialogs.clone()),
            ..Default::default()
        },
    );
    doc.inner_mut().resolve_at_time_origin();
    let opened = || {
        (
            dialogs.0.load(Ordering::Relaxed),
            navigation.0.lock().unwrap().len(),
        )
    };

    doc.eval(
        r#"
        const byId = (id) => document.getElementById(id);
        const detached = document.createElement("input");
        detached.type = "file";
        const all = [byId("file"), byId("label"), detached, byId("link")];
        for (const element of all) element.click();
        "#,
    );
    doc.poll(None);
    assert_eq!(opened(), (0, 0));

    // Input by the user is good for one of them
    for (index, expected) in [(0, (1, 0)), (1, (2, 0)), (2, (3, 0)), (3, (3, 1))] {
        doc.eval(&format!(
            r#"byId("at").onclick = () => {{ all[{index}].click(); all[{index}].click(); }};"#
        ));
        click_by_user(&mut doc);
        doc.poll(None);
        assert_eq!(opened(), expected, "element {index}");
    }
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
}

/// The clicks of both ways, by the user and by script
fn click_both_ways(body: &str, script: &str) -> [String; 2] {
    [true, false].map(|is_by_user| {
        let html = format!("<html><body>{body}</body></html>");
        let mut doc = ScriptDocument::from_html(&html, DocumentConfig::default());
        doc.inner_mut().resolve_at_time_origin();
        doc.eval(&format!(
            "const log = []; const at = document.getElementById('at'); {script}"
        ));
        if is_by_user {
            click_by_user(&mut doc);
        } else {
            doc.eval("at.click();");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        doc.poll(None);
        doc.eval("__blitz_send_message(log.map(String).join())");
        assert_eq!(doc.take_js_errors(), Vec::<String>::new());
        doc.take_messages().concat()
    })
}

#[test]
fn click_listener_sees_the_new_state_of_a_checkbox() {
    let logs = click_both_ways(
        r#"<input type="checkbox" id="at">"#,
        r#"
        for (const type of ["click", "input", "change"]) {
            document.body.addEventListener(type, () => log.push(type, at.checked));
        }
        "#,
    );
    assert_eq!(logs, ["click,true,input,true,change,true"; 2]);
}

#[test]
fn prevented_click_restores_checkbox_and_radio_buttons() {
    let logs = click_both_ways(
        r#"<input type="checkbox" checked id="at">"#,
        r#"
        at.onchange = () => log.push("change");
        at.onclick = (event) => {
            log.push(at.checked);
            event.preventDefault();
            setTimeout(() => log.push(at.checked), 0);
        };
        "#,
    );
    assert_eq!(logs, ["false,true"; 2]);

    for (prevented, expected) in [
        (true, "false,true|true,false"),
        (false, "false,true|false,true"),
    ] {
        let (log, _) = run(
            r#"<input type="radio" name="group" checked id="other">
            <input type="radio" name="group" id="at">"#,
            &format!(
                r#"
                const states = () => [document.getElementById("other").checked, at.checked].join();
                let during;
                at.onclick = (event) => {{
                    during = states();
                    if ({prevented}) event.preventDefault();
                }};
                at.click();
                log.push(during + "|" + states());
                "#
            ),
        );
        assert_eq!(log, expected);
    }
}

#[test]
fn checkbox_outside_of_the_page_toggles_without_events() {
    let (log, _) = run(
        "",
        r#"
        const box = document.createElement("input");
        box.type = "checkbox";
        box.onclick = () => log.push("click", box.checked);
        box.onchange = () => log.push("change");
        box.click();
        log.push(box.checked);
        "#,
    );
    assert_eq!(log, "click,true,true");
}

#[test]
fn radio_button_that_a_listener_unchecks_does_not_report_a_change() {
    let (log, _) = run(
        r#"<input type="radio" name="group" checked id="other">
        <input type="radio" name="group" id="at">"#,
        r#"
        const other = document.getElementById("other");
        document.body.onchange = (event) => log.push(event.target.id);
        at.onclick = () => other.click();
        at.click();
        log.push(at.checked, other.checked);
        "#,
    );
    assert_eq!(log, "other,false,true");
}

#[test]
fn double_click_on_a_checkbox() {
    let mut doc = ScriptDocument::from_html(
        r#"<html><body><input type="checkbox" id="at"
            style="position: absolute; left: 0; top: 0; width: 40px; height: 40px"></body></html>"#,
        DocumentConfig::default(),
    );
    doc.inner_mut().resolve_at_time_origin();
    doc.eval(
        r#"
        const log = [];
        for (const type of ["click", "change", "dblclick"]) {
            document.getElementById("at").addEventListener(type, () => log.push(type));
        }
        "#,
    );
    let position = PointerCoords {
        page_x: 20.0,
        page_y: 20.0,
        screen_x: 20.0,
        screen_y: 20.0,
        client_x: 20.0,
        client_y: 20.0,
    };
    let pointer = BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: position,
        button: MouseEventButton::Main,
        buttons: MouseEventButtons::Primary,
        mods: Modifiers::empty(),
        details: PointerDetails::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    };
    for _ in 0..2 {
        doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(pointer.clone())));
        doc.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(pointer.clone())));
    }
    doc.eval("__blitz_send_message(log.join())");
    assert_eq!(doc.take_messages(), ["click,change,click,change,dblclick"]);
}
