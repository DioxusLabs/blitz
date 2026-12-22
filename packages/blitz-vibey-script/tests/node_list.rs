//! DOM lists answer `item()`, as `NodeList` and `HTMLCollection` do.

use blitz_dom::DocumentConfig;
use blitz_vibey_script::ScriptDocument;

fn run(html: &str) -> Vec<String> {
    let mut doc = ScriptDocument::from_html(html, DocumentConfig::default());
    doc.execute_scripts();
    let errors = doc.take_js_errors();
    assert!(errors.is_empty(), "{errors:?}");
    doc.take_messages()
}

#[test]
fn dom_lists_answer_item() {
    let messages = run(r#"
        <p class="x">a</p><p class="x">b</p>
        <script>
            var list = document.querySelectorAll(".x");
            __blitz_send_message([list.item(1).textContent, String(list.item(2)), String(list.item(-1)), document.body.children.item(0).textContent, document.getElementsByClassName("x").item(0).textContent].join(" "));
        </script>
    "#);
    assert_eq!(messages, ["b null null a a"]);
}

#[test]
fn other_arrays_have_no_item() {
    let messages = run(r#"
        <script>__blitz_send_message(String([1, 2].item));</script>
    "#);
    assert_eq!(messages, ["undefined"]);
}
