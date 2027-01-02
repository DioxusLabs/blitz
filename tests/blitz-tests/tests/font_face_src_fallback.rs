//! When a source in an `@font-face` rule's `src` list can't be fetched or isn't a
//! usable font, the next one is tried.
//! Regression test for https://github.com/DioxusLabs/blitz/issues/1609

use blitz_dom::{BULLET_FONT, DocumentConfig};
use blitz_html::HtmlDocument;
use blitz_traits::net::{AbortController, Bytes, NetHandler, NetProvider, Request};
use std::sync::{Arc, Mutex};

const HTML: &str = r#"<!doctype html>
<style>
  @font-face {
    font-family: Probe;
    src: url("first.otf") format("opentype"), url("second.otf") format("opentype");
  }
  #probe { font: 100px Probe; display: inline-block }
</style>
<div id="probe">&bull;</div>"#;

/// Records requests so that the test can answer them.
#[derive(Default)]
struct ManualNetProvider(Mutex<Vec<(String, Box<dyn NetHandler>)>>);

impl NetProvider for ManualNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        self.0.lock().unwrap().push((url, handler));
    }
}

impl ManualNetProvider {
    /// Take the only pending request, which must be for `file`.
    fn take(&self, file: &str) -> (String, Box<dyn NetHandler>) {
        let mut requests = std::mem::take(&mut *self.0.lock().unwrap());
        let urls: Vec<_> = requests.iter().map(|(url, _)| url.as_str()).collect();
        assert_eq!(urls, [format!("https://example.com/{file}")]);
        requests.pop().unwrap()
    }
}

fn load() -> (HtmlDocument, Arc<ManualNetProvider>) {
    load_with(DocumentConfig::default())
}

fn load_with(config: DocumentConfig) -> (HtmlDocument, Arc<ManualNetProvider>) {
    let net = Arc::new(ManualNetProvider::default());
    let config = DocumentConfig {
        base_url: Some("https://example.com/".to_string()),
        net_provider: Some(net.clone()),
        ..config
    };
    (HtmlDocument::from_html(HTML, config), net)
}

fn probe_width(doc: &mut HtmlDocument) -> f32 {
    doc.resolve_at_time_origin();
    let id = doc.get_element_by_id("probe").unwrap();
    doc.get_node(id).unwrap().final_layout().size.width
}

/// Loads the font from the first source, and returns the width it gives the text.
fn width_with_font() -> f32 {
    let (mut doc, net) = load();
    let width_without_font = probe_width(&mut doc);
    let (url, handler) = net.take("first.otf");
    handler.bytes(url, Bytes::from_static(BULLET_FONT));
    let width = probe_width(&mut doc);
    assert_ne!(width, width_without_font);
    assert!(net.0.lock().unwrap().is_empty(), "no fallback is needed");
    width
}

#[test]
fn next_source_is_used_after_a_failed_fetch() {
    let (mut doc, net) = load();
    let (url, handler) = net.take("first.otf");
    handler.error(url, "404 Not Found".to_string());
    let (url, handler) = net.take("second.otf");
    handler.bytes(url, Bytes::from_static(BULLET_FONT));
    assert_eq!(probe_width(&mut doc), width_with_font());
}

#[test]
fn next_source_is_used_after_an_invalid_font() {
    // The second has the signature of an OpenType font, but no tables
    for invalid in [b"invalid font bytes".as_slice(), b"OTTO\0\0\0\0\0\0\0\0"] {
        let (mut doc, net) = load();
        let (url, handler) = net.take("first.otf");
        handler.bytes(url, Bytes::from_static(invalid));
        let (url, handler) = net.take("second.otf");
        handler.bytes(url, Bytes::from_static(BULLET_FONT));
        assert_eq!(probe_width(&mut doc), width_with_font());
    }
}

#[test]
fn every_source_can_fail() {
    let (mut doc, net) = load();
    let width_without_font = probe_width(&mut doc);
    for file in ["first.otf", "second.otf"] {
        let (url, handler) = net.take(file);
        handler.error(url, "404 Not Found".to_string());
    }
    assert!(net.0.lock().unwrap().is_empty());
    assert_eq!(probe_width(&mut doc), width_without_font);
}

#[test]
fn cancelled_fetch_does_not_fall_back() {
    let controller = AbortController::default();
    let (_doc, net) = load_with(DocumentConfig {
        abort_signal: Some(controller.signal.clone()),
        ..Default::default()
    });
    let (url, handler) = net.take("first.otf");
    controller.abort();
    handler.error(url, "aborted".to_string());
    assert!(net.0.lock().unwrap().is_empty());
}
