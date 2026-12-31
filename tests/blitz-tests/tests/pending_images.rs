use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::node_id::NodeId;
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

fn has_image_data(doc: &HtmlDocument, node_id: NodeId) -> bool {
    doc.get_node(node_id)
        .and_then(|n| n.element_data())
        .and_then(|el| el.image_data())
        .is_some()
}

#[test]
fn stale_img_response_and_non_image_failure_do_not_corrupt_state() {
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

    // Old request finishes first — must not apply to `swap`.
    old_handler.bytes(
        "https://example.test/old.png".into(),
        Bytes::from_static(PNG_1X1),
    );
    // Non-image stylesheet error for the same URL must not cancel the pending `<img>`.
    shared_css_handler.error("https://example.test/shared".into(), "404".into());
    doc.resolve_at_time_origin();
    assert!(!has_image_data(&doc, swap));

    // Current `swap` and `shared` responses apply normally.
    new_handler.bytes(
        "https://example.test/new.png".into(),
        Bytes::from_static(PNG_1X1),
    );
    shared_img_handler.bytes(
        "https://example.test/shared".into(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();
    assert!(has_image_data(&doc, swap));
    assert!(has_image_data(&doc, shared));

    // Changing `src` to a failing URL clears stale image data.
    doc.mutate().set_attribute(
        swap,
        QualName::new(None, ns!(), local_name!("src")),
        "https://example.test/fail.png",
    );
    let (_, fail_handler) = net.take_all().pop().unwrap();
    fail_handler.error("https://example.test/fail.png".into(), "500".into());
    doc.resolve_at_time_origin();
    assert!(!has_image_data(&doc, swap));

    // Removing `src` clears stale image data.
    doc.mutate()
        .clear_attribute(shared, QualName::new(None, ns!(), local_name!("src")));
    assert!(!has_image_data(&doc, shared));
}
