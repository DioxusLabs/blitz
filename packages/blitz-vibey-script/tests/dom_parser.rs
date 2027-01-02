//! `DOMParser`

use std::sync::{Arc, Mutex};

use blitz_dom::DocumentConfig;
use blitz_traits::net::{NetHandler, NetProvider, Request};
use blitz_vibey_script::ScriptDocument;

/// Collects the requested URLs
#[derive(Default)]
struct Net(Mutex<Vec<String>>);

impl NetProvider for Net {
    fn fetch(&self, _doc_id: usize, request: Request, _handler: Box<dyn NetHandler>) {
        self.0.lock().unwrap().push(request.url.to_string());
    }
}

/// Run `script` in a page and return `log`, joined by commas, and the requested URLs
fn run(script: &str) -> (String, Vec<String>) {
    let net = Arc::new(Net::default());
    let mut doc = ScriptDocument::from_html(
        r#"<html><body><p id="here">page</p></body></html>"#,
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.eval(&format!(
        r#"
        const log = [];
        const parse = (markup, type = "text/html") => new DOMParser().parseFromString(markup, type);
        const errorOf = (action) => {{ try {{ action(); }} catch (error) {{ return error.name; }} }};
        {script}
        __blitz_send_message(log.map(String).join());
        "#
    ));
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    let requested = net.0.lock().unwrap().clone();
    (doc.take_messages().concat(), requested)
}

#[test]
fn whole_page() {
    let (log, _) = run(r#"
        const doc = parse(`<!doctype html><html><head><title> A  page </title></head>
            <body class="wide"><p id="there">text</p></body></html>`);
        log.push(doc.nodeType, doc.title, doc.body.className);
        log.push(doc.getElementById("there").textContent, doc.head.children.length);
        log.push(doc.getElementById("here"), document.getElementById("there"));
        doc.title = "changed";
        log.push(doc.head.innerHTML, document.title);
        "#);
    assert_eq!(
        log,
        "9,A page,wide,text,1,null,null,<title>changed</title>,"
    );
}

#[test]
fn missing_parts_are_added() {
    let (log, _) = run(r#"
        for (const markup of ["<li>1</li>text", "", "<p>a</p></body></html><!-- end -->"]) {
            const { documentElement, body } = parse(markup);
            log.push([...documentElement.children].map((child) => child.localName).join("+"));
            log.push(body.innerHTML);
        }
        "#);
    assert_eq!(
        log,
        "head+body,<li>1</li>text,head+body,,head+body,<p>a</p>"
    );
}

#[test]
fn nothing_loads_or_runs_before_it_is_in_the_page() {
    let script = r#"
        const doc = parse(`<link rel="stylesheet" href="a.css"><img src="a.png">
            <script>log.push("ran")</script>`);
        "#;
    assert_eq!(run(script), (String::new(), Vec::new()));
    let moved = format!("{script} document.body.append(doc.querySelector('img'));");
    assert_eq!(run(&moved).1, ["https://example.test/a.png"]);
}

#[test]
fn nodes_move_and_copy_into_the_page() {
    let (log, _) = run(r#"
        const doc = parse("<b>1</b><i>2</i>");
        const [b, i] = doc.body.children;
        document.body.replaceChildren(document.adoptNode(b), document.importNode(i, true));
        log.push(document.body.innerHTML, document.body.firstChild === b, doc.body.innerHTML);
        "#);
    assert_eq!(log, "<b>1</b><i>2</i>,true,<i>2</i>");
}

#[test]
fn other_types() {
    let (log, _) = run(r#"
        log.push(errorOf(() => parse("<a/>", "text/xml")), errorOf(() => parse("", "text/plain")));
        "#);
    assert_eq!(log, "NotSupportedError,TypeError");
}

#[test]
fn title_of_an_icon_is_not_the_title() {
    let (log, _) = run(r#"
        const doc = parse("<body><svg><title>icon</title></svg>");
        log.push(doc.title);
        doc.title = "page";
        log.push(doc.title, doc.querySelector("svg").textContent);
        "#);
    assert_eq!(log, ",page,icon");
}
