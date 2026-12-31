use blitz_dom::node::Attribute;
use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler};
use blitz_html::HtmlDocument;
use blitz_traits::events::{DomEvent, DomEventData, DomEventKind, EventDispatchSource, EventState};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::node_id::NodeId;
use dioxus_core::prelude::*;
use dioxus_native_dom::DioxusDocument;
use markup5ever::{QualName, local_name, ns};
use std::sync::{Arc, Mutex};

const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[derive(Default)]
struct ManualNetProvider {
    requests: Mutex<Vec<(String, Box<dyn NetHandler>)>>,
}

impl ManualNetProvider {
    fn take_all(&self) -> Vec<(String, Box<dyn NetHandler>)> {
        std::mem::take(&mut *self.requests.lock().unwrap())
    }
}

impl NetProvider for ManualNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.requests
            .lock()
            .unwrap()
            .push((request.url.to_string(), handler));
    }
}

#[derive(Default)]
struct ImageEventRecorder {
    events: Vec<(NodeId, &'static str)>,
}

impl EventHandler for &mut ImageEventRecorder {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _state: &mut EventState,
    ) {
        if matches!(event.data, DomEventData::Load | DomEventData::Error) {
            assert!(!event.bubbles);
            assert!(!event.cancelable);
            assert_eq!(event.source, EventDispatchSource::UserAgent);
            assert_eq!(chain, &[event.target]);
            self.events.push((event.target, event.name()));
        }
    }
}

impl ImageEventRecorder {
    fn flush(&mut self, doc: &mut dyn Document) -> Vec<(NodeId, &'static str)> {
        EventDriver::new(doc, &mut *self).flush_pending_events();
        std::mem::take(&mut self.events)
    }
}

fn append_img(doc: &mut HtmlDocument, src: Option<&str>) -> NodeId {
    let body = doc
        .find_element_by_tag_name(&local_name!("body"))
        .expect("body")
        .id;
    let attrs = match src {
        Some(src) => vec![Attribute {
            name: QualName::new(None, ns!(), local_name!("src")),
            value: src.to_string(),
        }],
        None => vec![],
    };
    let img = doc
        .mutate()
        .create_element(QualName::new(None, ns!(html), local_name!("img")), attrs);
    doc.mutate().append_children(body, &[img]);
    img
}

fn has_image_data(doc: &HtmlDocument, node_id: NodeId) -> bool {
    doc.get_node(node_id)
        .and_then(|n| n.element_data())
        .and_then(|el| el.image_data())
        .is_some()
}

#[test]
fn img_load_and_error_events() {
    assert_eq!("load".parse(), Ok(DomEventKind::Load));
    assert_eq!("onload".parse(), Ok(DomEventKind::Load));
    assert_eq!("error".parse(), Ok(DomEventKind::Error));
    assert_eq!("onerror".parse(), Ok(DomEventKind::Error));
    assert_eq!(
        DomEventData::Load.discriminant(),
        DomEventKind::Load.discriminant()
    );
    assert_eq!(
        DomEventData::Error.discriminant(),
        DomEventKind::Error.discriminant()
    );

    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<html><body>
            <img id="ok1" src="https://example.test/ok.png">
            <img id="ok2" src="https://example.test/ok.png">
            <img id="neterr" src="https://example.test/missing.png">
            <img id="badbytes" src="https://example.test/corrupt.png">
            <img id="empty" src="">
            <img id="nosrc">
            <img id="badurl" src="http://[::1">
            <div style="width:10px;height:10px;background-image:url('https://example.test/bg.png')"></div>
        </body></html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let ok1 = doc.get_element_by_id("ok1").unwrap();
    let ok2 = doc.get_element_by_id("ok2").unwrap();
    let neterr = doc.get_element_by_id("neterr").unwrap();
    let badbytes = doc.get_element_by_id("badbytes").unwrap();
    let empty = doc.get_element_by_id("empty").unwrap();
    let badurl = doc.get_element_by_id("badurl").unwrap();

    // Synchronous errors for empty `src=""` and unresolvable URL; missing `src` is silent.
    let mut recorder = ImageEventRecorder::default();
    assert_eq!(
        recorder.flush(&mut doc),
        [(empty, "error"), (badurl, "error")]
    );

    // Deliver responses for the pending network requests.
    for (url, handler) in net.take_all() {
        match url.as_str() {
            "https://example.test/ok.png" | "https://example.test/bg.png" => {
                handler.bytes(url, Bytes::from_static(PNG_1X1));
            }
            "https://example.test/missing.png" => {
                handler.error(url, "404 Not Found".to_string());
            }
            "https://example.test/corrupt.png" => {
                handler.bytes(url, Bytes::from_static(b"not an image"));
            }
            other => panic!("unexpected request: {other}"),
        }
    }
    doc.resolve_at_time_origin();

    // Both coalesced `<img>` nodes fire `load`, network + decode failures fire `error`,
    // and CSS `background-image` fires no event.
    assert_eq!(
        recorder.flush(&mut doc),
        [
            (ok1, "load"),
            (ok2, "load"),
            (neterr, "error"),
            (badbytes, "error"),
        ]
    );
    assert!(has_image_data(&doc, ok1));
    assert!(has_image_data(&doc, ok2));

    // Cache hit dispatches `load` immediately.
    let cached = append_img(&mut doc, Some("https://example.test/ok.png"));
    assert!(net.take_all().is_empty());
    assert!(has_image_data(&doc, cached));
    assert_eq!(recorder.flush(&mut doc), [(cached, "load")]);

    // Changing `src` to a failing URL clears stale image data and fires `error`.
    doc.mutate().set_attribute(
        ok1,
        QualName::new(None, ns!(), local_name!("src")),
        "https://example.test/fail2.png",
    );
    let (_, fail_handler) = net.take_all().pop().unwrap();
    fail_handler.error(
        "https://example.test/fail2.png".into(),
        "500 Internal Server Error".into(),
    );
    doc.resolve_at_time_origin();
    assert!(!has_image_data(&doc, ok1));
    assert_eq!(recorder.flush(&mut doc), [(ok1, "error")]);

    // Removing `src` clears stale image data silently (no `error` event).
    doc.mutate()
        .clear_attribute(ok2, QualName::new(None, ns!(), local_name!("src")));
    assert!(!has_image_data(&doc, ok2));
    assert!(recorder.flush(&mut doc).is_empty());

    // Changing `src` to `""` clears stale image data and fires `error`.
    doc.mutate()
        .set_attribute(cached, QualName::new(None, ns!(), local_name!("src")), "");
    assert!(!has_image_data(&doc, cached));
    assert_eq!(recorder.flush(&mut doc), [(cached, "error")]);
}

#[test]
fn stale_img_response_and_non_image_failure_do_not_misfire() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<html><body>
            <img id="swap" src="https://example.test/old.png">
            <img id="shared" src="https://example.test/shared">
            <link rel="stylesheet" href="https://example.test/shared">
        </body></html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    let swap = doc.get_element_by_id("swap").unwrap();
    let shared = doc.get_element_by_id("shared").unwrap();

    let mut initial_reqs = net.take_all();
    assert_eq!(initial_reqs.len(), 3);
    let (_, old_handler) = initial_reqs.remove(0);
    let (_, shared_img_handler) = initial_reqs.remove(0);
    let (_, shared_css_handler) = initial_reqs.remove(0);

    // Swap `src` before the old request finishes.
    doc.mutate().set_attribute(
        swap,
        QualName::new(None, ns!(), local_name!("src")),
        "https://example.test/new.png",
    );
    let (_, new_handler) = net.take_all().pop().unwrap();

    // Old request finishes first — must not apply or dispatch `load` on `swap`.
    old_handler.bytes(
        "https://example.test/old.png".into(),
        Bytes::from_static(PNG_1X1),
    );
    // Non-image stylesheet error for the same URL must not fail the pending `<img>`.
    shared_css_handler.error("https://example.test/shared".into(), "404".into());
    doc.resolve_at_time_origin();

    let mut recorder = ImageEventRecorder::default();
    assert!(recorder.flush(&mut doc).is_empty());
    assert!(!has_image_data(&doc, swap));

    // Now deliver the current `swap` image and the `shared` image.
    new_handler.bytes(
        "https://example.test/new.png".into(),
        Bytes::from_static(PNG_1X1),
    );
    shared_img_handler.bytes(
        "https://example.test/shared".into(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();

    assert_eq!(recorder.flush(&mut doc), [(swap, "load"), (shared, "load")]);
    assert!(has_image_data(&doc, swap));
    assert!(has_image_data(&doc, shared));
}

#[test]
fn dioxus_img_onload_and_onerror() {
    fn app() -> Element {
        let mut log = use_signal(Vec::<String>::new);
        rsx! {
            img {
                src: "https://example.test/ok.png",
                onload: move |evt| log.write().push(format!("ok:load:{}", evt.data().load_error())),
                onerror: move |evt| log.write().push(format!("ok:error:{}", evt.data().load_error())),
            }
            img {
                src: "https://example.test/fail.png",
                onload: move |evt| log.write().push(format!("fail:load:{}", evt.data().load_error())),
                onerror: move |evt| log.write().push(format!("fail:error:{}", evt.data().load_error())),
            }
            img {
                src: "",
                onerror: move |evt| log.write().push(format!("empty:error:{}", evt.data().load_error())),
            }
            output { id: "log", "{log.read().join(\",\")}" }
        }
    }

    let net = Arc::new(ManualNetProvider::default());
    let mut doc = DioxusDocument::new(
        VirtualDom::new(app),
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.initial_build();

    for (url, handler) in net.take_all() {
        if url.ends_with("/ok.png") {
            handler.bytes(url, Bytes::from_static(PNG_1X1));
        } else {
            handler.error(url, "404".into());
        }
    }

    doc.resolve_and_settle(blitz_traits::time::Timestamp::ZERO, None);
    for _ in 0..4 {
        if !doc.poll(None) {
            break;
        }
    }

    let inner = doc.inner();
    let log_id = inner.get_element_by_id("log").unwrap();
    let text = inner.get_node(log_id).unwrap().text_content();
    assert_eq!(text, "empty:error:true,ok:load:false,fail:error:true");
}
