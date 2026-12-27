//! `element.click()` and the default action of a `click` from script

use std::sync::{Arc, Mutex};

use blitz_dom::{Document, DocumentConfig};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_vibey_script::ScriptDocument;

/// Collects the URLs navigated to
#[derive(Default)]
struct Navigation(Mutex<Vec<String>>);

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
    assert_eq!(log, "true,false,change,change");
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
