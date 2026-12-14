//! Redirected image fetches: `pending_images` and `image_cache` must stay keyed
//! on the pre-redirect request URL, and fetch errors must clear `pending_images`.

use blitz_dom::node::{Attribute, ImageData, SpecialElementData, Status};
use blitz_dom::{DocumentConfig, NodeId};
use blitz_html::HtmlDocument;
use blitz_test_harness::{Harness, HarnessOptions};
use blitz_traits::events::{DomEventKind, EventDispatchSource};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use dioxus_core::prelude::*;
use markup5ever::{QualName, local_name, ns};
use std::sync::{Arc, Mutex};

const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn src_attr() -> QualName {
    QualName::new(None, ns!(), local_name!("src"))
}

fn assert_image_events(doc: &mut HtmlDocument, expected: &[(NodeId, DomEventKind)]) {
    let mut actual = Vec::new();
    while let Some(event) = doc.pop_pending_event() {
        if matches!(event.data.kind(), DomEventKind::Load | DomEventKind::Error) {
            assert!(!event.data.bubbles());
            assert!(!event.data.cancelable());
            assert_eq!(event.source, EventDispatchSource::UserAgent);
            actual.push((event.target, event.data.kind()));
        }
    }
    assert_eq!(actual, expected);
}

#[derive(Default)]
struct ManualNetProvider {
    requests: Mutex<Vec<(String, Box<dyn NetHandler>)>>,
}

impl NetProvider for ManualNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.requests
            .lock()
            .unwrap()
            .push((request.url.to_string(), handler));
    }
}

fn append_img(doc: &mut HtmlDocument, src: &str) -> blitz_dom::NodeId {
    let body = doc
        .find_element_by_tag_name(&local_name!("body"))
        .expect("body")
        .id;
    let img = doc.mutate().create_element(
        QualName::new(None, ns!(html), local_name!("img")),
        vec![Attribute {
            name: QualName::new(None, ns!(), local_name!("src")),
            value: src.to_string(),
        }],
    );
    doc.mutate().append_children(body, &[img]);
    img
}

fn raster_dimensions(doc: &HtmlDocument, node_id: blitz_dom::NodeId) -> Option<(u32, u32)> {
    let node = doc.get_node(node_id)?;
    let el = node.element_data()?;
    match &el.special_data {
        SpecialElementData::Image(img) => match img.as_ref() {
            ImageData::Raster(raster) => Some((raster.width, raster.height)),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn redirected_img_applies_to_waiting_nodes_and_caches_by_request_url() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<html><body>
            <img id="a" src="https://example.test/avatar">
            <img id="b" src="https://example.test/avatar">
        </body></html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );

    let (req_url, handler) = {
        let mut reqs = net.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1, "duplicate pending src should coalesce");
        reqs.pop().unwrap()
    };
    assert_eq!(req_url, "https://example.test/avatar");

    // Simulate HTTP redirect to a different final URL
    handler.bytes(
        "https://cdn.example.test/avatar-123.png".to_string(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();

    let a = doc.get_element_by_id("a").unwrap();
    let b = doc.get_element_by_id("b").unwrap();
    assert_eq!(raster_dimensions(&doc, a), Some((1, 1)));
    assert_eq!(raster_dimensions(&doc, b), Some((1, 1)));
    assert_image_events(
        &mut doc,
        &[(a, DomEventKind::Load), (b, DomEventKind::Load)],
    );

    // Subsequent element with the same request URL hits image_cache immediately
    let c = append_img(&mut doc, "https://example.test/avatar");
    assert!(
        net.requests.lock().unwrap().is_empty(),
        "cached request_url should not re-fetch"
    );
    assert_eq!(raster_dimensions(&doc, c), Some((1, 1)));
    assert_image_events(&mut doc, &[(c, DomEventKind::Load)]);

    // Cache is keyed on request_url, not resolved_url
    let _d = append_img(&mut doc, "https://cdn.example.test/avatar-123.png");
    assert_eq!(
        net.requests.lock().unwrap().len(),
        1,
        "resolved_url should not be cached under image_cache"
    );
}

#[test]
fn redirected_background_image_loads() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<html><body>
            <div id="bg" style="width:10px; height:10px; background-image: url('https://example.test/bg');"></div>
        </body></html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let (req_url, handler) = {
        let mut reqs = net.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        reqs.pop().unwrap()
    };
    assert_eq!(req_url, "https://example.test/bg");

    handler.bytes(
        "https://cdn.example.test/bg-final.png".to_string(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();

    let bg = doc.get_element_by_id("bg").unwrap();
    let layer = doc
        .get_node(bg)
        .unwrap()
        .element_data()
        .unwrap()
        .background_images
        .first()
        .and_then(|img| img.as_ref())
        .expect("background image layer");
    assert_eq!(layer.status, Status::Ok);
    match &layer.image {
        ImageData::Raster(raster) => assert_eq!((raster.width, raster.height), (1, 1)),
        other => panic!("expected raster image, got {other:?}"),
    }
}

#[test]
fn redirected_image_error_cleans_up_pending_images() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<html><body><img id="a" src="https://example.test/flaky"></body></html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );

    let (req_url, handler) = net.requests.lock().unwrap().pop().unwrap();
    assert_eq!(req_url, "https://example.test/flaky");

    // Fail with a post-redirect URL different from request_url
    handler.error(
        "https://cdn.example.test/flaky-error".to_string(),
        "502 Bad Gateway".to_string(),
    );
    doc.resolve_at_time_origin();

    let a = doc.get_element_by_id("a").unwrap();
    assert_eq!(raster_dimensions(&doc, a), None);
    assert_image_events(&mut doc, &[(a, DomEventKind::Error)]);

    // Mounting another <img> with the same request URL must issue a fresh fetch
    // rather than getting stuck on a leaked pending_images entry
    let b = append_img(&mut doc, "https://example.test/flaky");
    let (retry_url, retry_handler) = {
        let mut reqs = net.requests.lock().unwrap();
        assert_eq!(
            reqs.len(),
            1,
            "failed request should have been removed from pending_images"
        );
        reqs.pop().unwrap()
    };
    assert_eq!(retry_url, "https://example.test/flaky");

    retry_handler.bytes(
        "https://cdn.example.test/flaky-ok.png".to_string(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();

    assert_eq!(raster_dimensions(&doc, b), Some((1, 1)));
}

#[test]
fn late_response_does_not_replace_a_restyled_background_or_mask() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<div id="target" style="background-image:url(https://example.test/a);
            mask-image:url(https://example.test/a)"></div>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    let (_, old) = net.requests.lock().unwrap().pop().unwrap();

    let target = doc.get_element_by_id("target").unwrap();
    doc.mutate().set_attribute(
        target,
        blitz_dom::qual_name!("style"),
        "background-image:url(https://example.test/b); mask-image:url(https://example.test/b)",
    );
    doc.resolve_at_time_origin();
    let (_, current) = net.requests.lock().unwrap().pop().unwrap();

    // The new request redirects. Match the original URL, not the CDN URL.
    current.bytes(
        "https://cdn.example.test/b.png".into(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();
    old.bytes(
        "https://example.test/a".into(),
        Bytes::from_static(br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"/>"#),
    );
    doc.resolve_at_time_origin();

    let el = doc.get_node(target).unwrap().element_data().unwrap();
    for layer in [&el.background_images[0], &el.mask_images[0]] {
        assert!(matches!(
            layer.as_ref().unwrap().image,
            ImageData::Raster(_)
        ));
    }
}

#[test]
fn empty_or_invalid_src_errors_but_missing_src_is_silent() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<img id="missing"><img id="empty" src="">
           <img id="loaded" src="https://example.test/ok">"#,
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    let empty = doc.get_element_by_id("empty").unwrap();
    assert_image_events(&mut doc, &[(empty, DomEventKind::Error)]);

    let (url, handler) = net.requests.lock().unwrap().pop().unwrap();
    handler.bytes(url, Bytes::from_static(PNG_1X1));
    doc.resolve_at_time_origin();
    let loaded = doc.get_element_by_id("loaded").unwrap();
    assert_image_events(&mut doc, &[(loaded, DomEventKind::Load)]);

    for value in [Some(""), Some("https://["), None] {
        doc.mutate().set_attribute(loaded, src_attr(), "/ok");
        assert_eq!(raster_dimensions(&doc, loaded), Some((1, 1)));
        assert_image_events(&mut doc, &[(loaded, DomEventKind::Load)]);

        if let Some(value) = value {
            doc.mutate().set_attribute(loaded, src_attr(), value);
            assert_image_events(&mut doc, &[(loaded, DomEventKind::Error)]);
        } else {
            doc.mutate().clear_attribute(loaded, src_attr());
            assert_image_events(&mut doc, &[]);
        }
        assert_eq!(raster_dimensions(&doc, loaded), None);
    }
    assert!(net.requests.lock().unwrap().is_empty());

    doc.mutate().set_attribute(loaded, src_attr(), "/pending");
    let (url, handler) = net.requests.lock().unwrap().pop().unwrap();
    doc.mutate().clear_attribute(loaded, src_attr());
    handler.bytes(url, Bytes::from_static(PNG_1X1));
    doc.resolve_at_time_origin();
    assert_image_events(&mut doc, &[]);
    assert_eq!(raster_dimensions(&doc, loaded), None);
}

#[test]
fn stale_responses_are_ignored_and_current_failures_clear_the_image() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<img id="img" src="https://example.test/ok">"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    let img = doc.get_element_by_id("img").unwrap();
    let (url, handler) = net.requests.lock().unwrap().pop().unwrap();
    handler.bytes(url, Bytes::from_static(PNG_1X1));
    doc.resolve_at_time_origin();
    assert_image_events(&mut doc, &[(img, DomEventKind::Load)]);

    for (obsolete, fail_in_network) in [
        ("https://example.test/obsolete-success", false),
        ("https://example.test/obsolete-failure", true),
    ] {
        doc.mutate()
            .set_attribute(img, src_attr(), "https://example.test/ok");
        assert_image_events(&mut doc, &[(img, DomEventKind::Load)]);
        assert_eq!(raster_dimensions(&doc, img), Some((1, 1)));

        doc.mutate().set_attribute(img, src_attr(), obsolete);
        let (old_url, old_handler) = net.requests.lock().unwrap().pop().unwrap();
        doc.mutate()
            .set_attribute(img, src_attr(), "https://example.test/broken");
        let (new_url, new_handler) = net.requests.lock().unwrap().pop().unwrap();

        if fail_in_network {
            old_handler.error(old_url, "obsolete request".to_string());
            doc.resolve_at_time_origin();
            assert_image_events(&mut doc, &[]);
        } else {
            // Use a coalesced waiter to check that the stale response was processed.
            let other = append_img(&mut doc, obsolete);
            assert!(net.requests.lock().unwrap().is_empty());
            old_handler.bytes(old_url, Bytes::from_static(PNG_1X1));
            doc.resolve_at_time_origin();
            assert_image_events(&mut doc, &[(other, DomEventKind::Load)]);
        }
        assert_eq!(raster_dimensions(&doc, img), Some((1, 1)));

        if fail_in_network {
            new_handler.error(new_url, "fetch failed".to_string());
        } else {
            new_handler.bytes(new_url, Bytes::from_static(b"not an image"));
        }
        doc.resolve_at_time_origin();
        assert_image_events(&mut doc, &[(img, DomEventKind::Error)]);
        assert_eq!(raster_dimensions(&doc, img), None);
    }
}

#[test]
fn dioxus_receives_image_event_data() {
    fn app() -> Element {
        let mut loaded = use_signal(|| false);
        let mut failed = use_signal(|| false);
        rsx! {
            img { src: "https://example.test/ok", onload: move |event| loaded.set(!event.data().load_error()) }
            img { src: "https://example.test/broken", onerror: move |event| failed.set(event.data().load_error()) }
            div { id: "seen", "{loaded} {failed}" }
        }
    }

    let net = Arc::new(ManualNetProvider::default());
    let mut harness = Harness::from_vdom(
        VirtualDom::new(app),
        HarnessOptions {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    assert_eq!(harness.text_content("#seen"), "false false");

    for (url, handler) in net.requests.lock().unwrap().drain(..) {
        if url.ends_with("/ok") {
            handler.bytes(url, Bytes::from_static(PNG_1X1));
        } else {
            handler.error(url, "fetch failed".to_string());
        }
    }
    harness.pump();
    assert_eq!(harness.text_content("#seen"), "true true");
}

#[test]
fn stylesheet_failure_does_not_finish_image_request_for_same_url() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<head><link rel="stylesheet" href="https://example.test/shared"></head>
           <body><img id="img" src="https://example.test/shared"></body>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    let (style, image) = {
        let mut requests = net.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let image = requests.pop().unwrap();
        (requests.pop().unwrap(), image)
    };
    style.1.error(style.0, "stylesheet failed".to_string());
    doc.resolve_at_time_origin();
    assert_image_events(&mut doc, &[]);

    image.1.bytes(image.0, Bytes::from_static(PNG_1X1));
    doc.resolve_at_time_origin();
    let img = doc.get_element_by_id("img").unwrap();
    assert_image_events(&mut doc, &[(img, DomEventKind::Load)]);
    assert_eq!(raster_dimensions(&doc, img), Some((1, 1)));
}

#[test]
fn svg_image_removal_falls_back_to_xlink_href() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<svg><image id="img" href="https://example.test/primary"
              xlink:href="https://example.test/fallback"></image></svg>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    let img = doc.get_element_by_id("img").unwrap();
    let (url, handler) = net.requests.lock().unwrap().pop().unwrap();
    assert!(url.ends_with("/primary"));
    handler.bytes(url, Bytes::from_static(PNG_1X1));
    doc.resolve_at_time_origin();
    assert_eq!(raster_dimensions(&doc, img), Some((1, 1)));

    doc.mutate()
        .clear_attribute(img, QualName::new(None, ns!(), local_name!("href")));
    assert_eq!(raster_dimensions(&doc, img), None);
    let (url, handler) = net.requests.lock().unwrap().pop().unwrap();
    assert!(url.ends_with("/fallback"));
    doc.mutate().clear_attribute(
        img,
        QualName::new(Some("xlink".into()), ns!(xlink), local_name!("href")),
    );
    handler.bytes(url, Bytes::from_static(PNG_1X1));
    doc.resolve_at_time_origin();
    assert_eq!(raster_dimensions(&doc, img), None);
    assert_image_events(&mut doc, &[]);
}
