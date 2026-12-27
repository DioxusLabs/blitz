//! `document.implementation.createHTMLDocument`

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

fn run(script: &str) -> String {
    let html = r#"<html><body><p id="here">page</p></body></html>"#;
    let mut doc = ScriptDocument::from_html(html, DocumentConfig::default());
    doc.eval(&format!(
        "const log = []; {script} __blitz_send_message(log.map(String).join());"
    ));
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    doc.take_messages().concat()
}

#[test]
fn new_document_has_a_title_only_if_one_was_given() {
    let log = run(r#"
        const doc = document.implementation.createHTMLDocument("A & B");
        log.push(doc.nodeType, doc.documentElement.tagName, doc.head.innerHTML);
        log.push(doc.body.childNodes.length);
        log.push(document.implementation.createHTMLDocument().head.childNodes.length);
        "#);
    assert_eq!(log, "9,HTML,<title>A &amp; B</title>,0,0");
}

#[test]
fn markup_is_parsed_apart_from_the_page() {
    let log = run(r#"
        const doc = document.implementation.createHTMLDocument("");
        doc.body.innerHTML = '<form></form><p id="there" class="note">text</p>';
        log.push(doc.body.childNodes.length, doc.getElementById("there").textContent);
        log.push(doc.querySelector(".note") === doc.getElementsByTagName("p")[0]);
        log.push(doc.getElementById("here"), document.getElementById("there"));
        log.push(doc.body.isConnected);
        log.push(doc.querySelector("html") === doc.documentElement);
        log.push(doc.getElementsByTagName("html").length);
        "#);
    assert_eq!(log, "2,text,true,null,null,false,true,1");
}

// The steps of `jQuery.parseHTML`
#[test]
fn base_takes_the_address_of_the_page() {
    let log = run(r#"
        const doc = document.implementation.createHTMLDocument("");
        const base = doc.createElement("base");
        base.href = document.location.href;
        doc.head.appendChild(base);
        log.push(base.getAttribute("href") === location.href, document.location === location);
        "#);
    assert_eq!(log, "true,true");
}

#[test]
fn nodes_can_move_into_the_page() {
    let log = run(r#"
        const doc = document.implementation.createHTMLDocument("");
        const fragment = doc.createDocumentFragment();
        const link = fragment.appendChild(doc.createElement("a"));
        link.appendChild(doc.createTextNode("moved"));
        document.getElementById("here").replaceChildren(fragment);
        log.push(document.querySelector("p > a").textContent, link.isConnected);
        "#);
    assert_eq!(log, "moved,true");
}

#[test]
fn images_load_only_in_the_page() {
    let net = Arc::new(Net::default());
    let mut doc = ScriptDocument::from_html(
        "<html><body></body></html>",
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.eval(
        r#"
        const other = document.implementation.createHTMLDocument("");
        other.body.innerHTML = '<link rel="stylesheet" href="a.css"><img src="a.png">';
        "#,
    );
    assert!(net.0.lock().unwrap().is_empty());
    doc.eval("document.body.append(other.querySelector('img'));");
    assert_eq!(*net.0.lock().unwrap(), ["https://example.test/a.png"]);
}
