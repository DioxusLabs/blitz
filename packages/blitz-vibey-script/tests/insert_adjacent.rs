//! `insertAdjacentHTML`, `insertAdjacentElement` and `insertAdjacentText`

use blitz_dom::DocumentConfig;
use blitz_vibey_script::ScriptDocument;

/// Run `script` in a page with `body` as its content and return `log`, joined by commas
fn run(body: &str, script: &str) -> String {
    let html = format!("<html><body>{body}</body></html>");
    let mut doc = ScriptDocument::from_html(&html, DocumentConfig::default());
    doc.eval(&format!(
        r#"
        const log = [];
        const at = document.getElementById("at");
        const errorOf = (action) => {{ try {{ action(); }} catch (error) {{ return error.name; }} }};
        {script}
        __blitz_send_message(log.map(String).join());
        "#
    ));
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    doc.take_messages().concat()
}

#[test]
fn html_goes_to_each_position() {
    let log = run(
        r#"<div id="at">text</div>"#,
        r#"
        at.insertAdjacentHTML("beforebegin", "<i>1</i>one");
        at.insertAdjacentHTML("afterBegin", "<i>2</i>two");
        at.insertAdjacentHTML("beforeend", "<i>3</i>three");
        at.insertAdjacentHTML("afterend", "<i>4</i>four");
        log.push(document.body.innerHTML);
        "#,
    );
    assert_eq!(
        log,
        r#"<i>1</i>one<div id="at"><i>2</i>twotext<i>3</i>three</div><i>4</i>four"#
    );
}

#[test]
fn html_is_parsed_for_its_new_parent() {
    let log = run(
        r#"<table><tbody><tr id="at"><td>1</td></tr></tbody></table>"#,
        r#"
        at.insertAdjacentHTML("beforeend", "<td>2</td>");
        at.insertAdjacentHTML("afterend", "<tr><td>3</td></tr>");
        log.push(at.parentNode.innerHTML);
        "#,
    );
    assert_eq!(
        log,
        r#"<tr id="at"><td>1</td><td>2</td></tr><tr><td>3</td></tr>"#
    );
}

// The parser gets another element with this name, which is gone afterwards
#[test]
fn html_goes_into_style_and_title() {
    let log = run(
        r#"<style id="at"></style><title></title>"#,
        r#"
        at.insertAdjacentHTML("beforeend", "p { color: red }");
        const title = document.querySelector("title");
        title.insertAdjacentHTML("beforeend", "text");
        log.push(at.sheet.cssRules.length, title.textContent);
        "#,
    );
    assert_eq!(log, "1,text");
}

#[test]
fn existing_nodes_stay() {
    let log = run(
        r#"<ul id="at"><li>1</li></ul>"#,
        r#"
        const first = at.firstChild;
        at.insertAdjacentHTML("beforeend", "<li>2</li>");
        log.push(at.firstChild === first, at.childNodes.length, at.lastChild.isConnected);
        "#,
    );
    assert_eq!(log, "true,2,true");
}

#[test]
fn elements_and_text() {
    let log = run(
        r#"<b id="moved">1</b><div id="at"></div>"#,
        r#"
        const moved = document.getElementById("moved");
        log.push(at.insertAdjacentElement("beforeend", moved) === moved);
        log.push(at.insertAdjacentText("afterbegin", "<i>"));
        log.push(document.body.innerHTML);
        const detached = document.createElement("p");
        log.push(detached.insertAdjacentElement("afterend", moved), moved.parentNode === at);
        "#,
    );
    assert_eq!(
        log,
        r#"true,undefined,<div id="at">&lt;i&gt;<b id="moved">1</b></div>,null,true"#
    );
}

#[test]
fn errors() {
    let log = run(
        r#"<div id="at"></div>"#,
        r#"
        log.push(errorOf(() => at.insertAdjacentHTML("inside", "")));
        log.push(errorOf(() => document.createElement("p").insertAdjacentHTML("afterend", "")));
        log.push(errorOf(() => document.documentElement.insertAdjacentHTML("beforebegin", "")));
        log.push(errorOf(() => at.insertAdjacentElement("beforeend", "text")));
        const fragment = document.createDocumentFragment();
        log.push(errorOf(() => at.insertAdjacentElement("beforeend", fragment)));
        log.push(errorOf(() => document.documentElement.insertAdjacentText("afterend", "")));
        "#,
    );
    assert_eq!(
        log,
        "SyntaxError,NoModificationAllowedError,NoModificationAllowedError,\
         TypeError,TypeError,HierarchyRequestError"
    );
}
