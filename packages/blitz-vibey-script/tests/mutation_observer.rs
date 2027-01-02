//! `MutationObserver`

use blitz_dom::DocumentConfig;
use blitz_vibey_script::ScriptDocument;

/// Run `script` in a page with `<ul id="list">` (items `a` and `b`) and return `log`, joined
/// by semicolons, after the microtasks ran. `observe` logs each record in one line.
fn run(script: &str) -> String {
    let mut doc = ScriptDocument::from_html(
        r#"<html><body><ul id="list"><li id="a">1</li><li id="b">2</li></ul></body></html>"#,
        DocumentConfig::default(),
    );
    doc.eval(&format!(
        r#"
        const log = [];
        const [list, a, b] = ["list", "a", "b"].map((id) => document.getElementById(id));
        const c = document.createElement("li");
        c.id = "c";
        const name = (node) => node === null ? "-" : node.id || node.nodeName + node.textContent;
        const show = (record) => {{
            const {{ type, target, addedNodes, removedNodes, oldValue }} = record;
            log.push(type === "childList"
                ? `${{name(target)}} +[${{addedNodes.map(name)}}] -[${{removedNodes.map(name)}}] ` +
                    `${{name(record.previousSibling)}}|${{name(record.nextSibling)}}`
                : `${{name(target)}} ${{record.attributeName ?? type}} ${{oldValue}}`);
        }};
        const observe = (node, options) => {{
            const observer = new MutationObserver((records) => records.forEach(show));
            observer.observe(node, options);
            return observer;
        }};
        const errorOf = (action) => {{ try {{ action(); }} catch (error) {{ return error.name; }} }};
        {script}
        "#
    ));
    doc.eval("__blitz_send_message(log.join('; '))");
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    doc.take_messages().concat()
}

#[test]
fn children_are_added_moved_and_removed() {
    let log = run(r#"
        observe(list, { childList: true });
        list.appendChild(c);
        list.insertBefore(c, a);
        a.remove();
        list.replaceChild(a, b);
        "#);
    assert_eq!(
        log,
        "list +[c] -[] b|-; list +[] -[c] b|-; list +[c] -[] -|a; \
         list +[] -[a] c|b; list +[a] -[b] c|-"
    );
}

#[test]
fn replacing_all_children_is_one_record() {
    let log = run(r#"
        observe(list, { childList: true });
        list.innerHTML = "<li id=x></li><li id=y></li>";
        list.textContent = "text";
        list.replaceChildren(c);
        "#);
    assert_eq!(
        log,
        "list +[x,y] -[a,b] -|-; list +[#texttext] -[x,y] -|-; list +[c] -[#texttext] -|-"
    );
}

#[test]
fn siblings_and_markup() {
    let log = run(r#"
        observe(list, { childList: true });
        b.before(c, b);
        a.insertAdjacentHTML("afterend", "<li id=x></li><li id=y></li>");
        "#);
    assert_eq!(
        log,
        "list +[] -[b] a|-; list +[c,b] -[] a|-; list +[x,y] -[] a|c"
    );
}

#[test]
fn attributes_with_filter_and_old_value() {
    let log = run(r#"
        observe(a, { attributes: true });
        observe(b, { attributeFilter: ["class"], attributeOldValue: true });
        a.setAttribute("title", "1");
        a.removeAttribute("missing");
        a.style.color = "red";
        b.className = "x";
        b.classList.add("y");
        b.setAttribute("title", "ignored");
        "#);
    assert_eq!(log, "a title null; a style null; b class null; b class x");
}

#[test]
fn writes_without_a_change_are_not_recorded() {
    let log = run(r#"
        a.className = "x";
        a.style.color = "red";
        const input = document.body.appendChild(document.createElement("input"));
        observe(document.body, { attributes: true, subtree: true });
        a.classList.toggle("x", true);
        a.classList.toggle("y", false);
        b.classList.remove("x");
        a.style.color = "red";
        a.style.removeProperty("width");
        input.value = "text";
        input.checked = true;
        "#);
    assert_eq!(log, "");
}

#[test]
fn moving_between_two_parents() {
    let log = run(r#"
        const other = document.createElement("ol");
        other.id = "other";
        observe(list, { childList: true });
        observe(other, { childList: true });
        other.append(a, "text");
        b.replaceWith(a, b);
        "#);
    assert_eq!(
        log,
        "list +[] -[a] -|b; list +[] -[b] -|-; list +[a,b] -[] -|-; \
         other +[a,#texttext] -[] -|-; other +[] -[a] -|#texttext"
    );
}

#[test]
fn a_node_cannot_go_into_itself() {
    let log = run(r#"
        observe(document, { childList: true, subtree: true });
        const fragment = document.createDocumentFragment();
        const inner = fragment.appendChild(document.createElement("p"));
        const attempts = [
            () => list.appendChild(list), () => a.append(list), () => a.prepend("x", list),
            () => a.insertBefore(list, a.firstChild), () => a.replaceChildren(list),
            () => a.firstChild.before(list), () => a.firstChild.replaceWith(list),
            () => inner.append(fragment), () => list.insertBefore(c, document.body),
        ];
        log.push(...attempts.map(errorOf), list.children.length);
        "#);
    let expected = "HierarchyRequestError; ".repeat(8) + "NotFoundError; 2";
    assert_eq!(log, expected);
}

#[test]
fn converting_an_argument_can_change_the_tree() {
    let log = run(r#"
        const during = (action) => ({ toString() { action(); return "x"; } });
        a.after(during(() => b.remove()));
        log.push(list.innerHTML);
        a.replaceWith(during(() => list.replaceChildren()));
        log.push(list.innerHTML);
        log.push(errorOf(() => a.append(b, during(() => b.appendChild(a)))));
        "#);
    assert_eq!(log, r#"<li id="a">1</li>x; ; HierarchyRequestError"#);
}

#[test]
fn a_node_given_twice_is_inserted_once() {
    let log = run(r#"
        const children = () => log.push(list.childNodes.map(name).join());
        list.append(c, "t", c);
        children();
        b.after(c);
        children();
        const fragment = document.createDocumentFragment();
        fragment.append(a, b);
        list.replaceChildren(fragment, a);
        children();
        fragment.append(a, b);
        list.replaceChildren(b, fragment);
        children();
        "#);
    assert_eq!(log, "a,b,#textt,c; a,b,c,#textt; b,a; b,a");
}

#[test]
fn a_callback_can_disconnect_the_next_observer() {
    let log = run(r#"
        const first = new MutationObserver(() => { log.push("first"); second.disconnect(); });
        const second = new MutationObserver(() => log.push("second"));
        for (const observer of [first, second]) observer.observe(list, { childList: true });
        c.id = "";
        list.append(c);
        "#);
    assert_eq!(log, "first");
}

#[test]
fn text_in_a_subtree() {
    let log = run(r#"
        observe(document, { subtree: true, characterDataOldValue: true });
        a.firstChild.nodeValue = "3";
        document.createTextNode("elsewhere").textContent = "4";
        "#);
    assert_eq!(log, "#text3 characterData 1");
}

#[test]
fn records_arrive_in_one_microtask() {
    let log = run(r#"
        const observer = new MutationObserver(function (records, observer) {
            log.push(records.length, this === observer);
        });
        observer.observe(list, { childList: true });
        list.append(c);
        Promise.resolve().then(() => log.push("then"));
        c.remove();
        log.push("sync");
        "#);
    assert_eq!(log, "sync; 2; true; then");
}

#[test]
fn records_can_be_taken_or_dropped() {
    let log = run(r#"
        const observer = observe(list, { childList: true });
        list.append(c);
        log.push(observer.takeRecords().length, observer.takeRecords().length);
        c.remove();
        observer.disconnect();
        list.append(c);
        "#);
    assert_eq!(log, "1; 0");
}

#[test]
fn an_exception_does_not_stop_other_observers() {
    let mut doc = ScriptDocument::from_html("<p id=at></p>", DocumentConfig::default());
    doc.eval(
        r#"
        const at = document.getElementById("at");
        for (const action of [() => { throw "first"; }, () => __blitz_send_message("second")]) {
            new MutationObserver(action).observe(at, { attributes: true });
        }
        at.title = "x";
        at.setAttribute("title", "x");
        "#,
    );
    assert_eq!(doc.take_messages(), ["second"]);
    assert_eq!(doc.take_js_errors().len(), 1);
}

// A job that runs into a limit takes the queued jobs with it
#[test]
fn records_arrive_although_another_job_failed() {
    let mut doc = ScriptDocument::from_html("<p id=at></p>", DocumentConfig::default());
    doc.runtime_limits_mut().set_loop_iteration_limit(1000);
    doc.eval(
        r#"
        const at = document.getElementById("at");
        new MutationObserver((records) => __blitz_send_message(String(records.length)))
            .observe(at, { attributes: true });
        Promise.resolve().then(() => { while (true) {} });
        at.title = "x";
        at.setAttribute("title", "x");
        "#,
    );
    assert_eq!(doc.take_js_errors().len(), 1);
    doc.eval(r#"at.setAttribute("title", "y");"#);
    assert_eq!(doc.take_messages(), ["2"]);
}

#[test]
fn arguments_are_checked() {
    let log = run(r#"
        const observer = new MutationObserver(() => {});
        log.push(errorOf(() => new MutationObserver()));
        log.push(errorOf(() => observer.observe(null, { childList: true })));
        log.push(errorOf(() => observer.observe(list, { subtree: true })));
        log.push(errorOf(() => observer.observe(list, { childList: true, attributes: false, attributeFilter: [] })));
        "#);
    assert_eq!(log, "TypeError; TypeError; TypeError; TypeError");
}
