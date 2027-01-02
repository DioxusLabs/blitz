//! `document.title`

use std::sync::{Arc, Mutex};

use blitz_dom::DocumentConfig;
use blitz_traits::shell::ShellProvider;
use blitz_vibey_script::ScriptDocument;

/// Collects the titles that the window gets
#[derive(Default)]
struct Shell(Mutex<Vec<String>>);

impl ShellProvider for Shell {
    fn set_window_title(&self, title: String) {
        self.0.lock().unwrap().push(title);
    }
}

/// Run `script` in a page with `head` and return the value of `result` and the last title
/// that the window got
fn run(head: &str, script: &str) -> (String, Option<String>) {
    let shell = Arc::new(Shell::default());
    let mut doc = ScriptDocument::from_html(
        &format!("<html><head>{head}</head><body></body></html>"),
        DocumentConfig {
            shell_provider: Some(shell.clone()),
            ..Default::default()
        },
    );
    doc.eval(&format!("{script} __blitz_send_message(String(result));"));
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    let window_title = shell.0.lock().unwrap().last().cloned();
    (doc.take_messages().concat(), window_title)
}

#[test]
fn whitespace_is_stripped_and_collapsed() {
    let (title, _) = run(
        "<title>\n  Two\t\n words </title>",
        "const result = document.title;",
    );
    assert_eq!(title, "Two words");
}

#[test]
fn setting_changes_the_element_and_the_window() {
    let (result, window_title) = run(
        "<title>before</title>",
        r#"
        document.title = "a < b";
        const result = [document.title, document.head.innerHTML];
        "#,
    );
    assert_eq!(result, "a < b,<title>a &lt; b</title>");
    assert_eq!(window_title.as_deref(), Some("a < b"));
}

#[test]
fn setting_adds_a_missing_element() {
    let (result, window_title) = run(
        "",
        r#"
        document.title = "new";
        const result = [document.title, document.head.innerHTML];
        "#,
    );
    assert_eq!(result, "new,<title>new</title>");
    assert_eq!(window_title.as_deref(), Some("new"));
}

#[test]
fn title_of_an_icon_is_not_the_title() {
    let (result, _) = run(
        "",
        r#"
        document.body.innerHTML = "<svg><title>icon</title></svg>";
        const before = document.title;
        document.title = "page";
        const result = [before, document.title, document.querySelector("svg").textContent];
        "#,
    );
    assert_eq!(result, ",page,icon");
}
