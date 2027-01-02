//! `<img srcset sizes>`: which image is loaded, and how large it is.

use std::sync::{Arc, Mutex};

use blitz_dom::{BaseDocument, Document, DocumentConfig, EventDriver, EventHandler, NodeId};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::events::{DomEvent, DomEventData, EventState};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::shell::{ColorScheme, Viewport};
use markup5ever::{LocalName, QualName, ns};

/// Answers every request with an SVG image of 100 by 50 pixels, except for `bad.svg`
#[derive(Default)]
struct Images {
    requested: Mutex<Vec<String>>,
    /// Requests for `slow.svg`, which are never answered
    waiting: Mutex<Vec<Box<dyn NetHandler>>>,
}

impl Images {
    /// The file names requested since the last call
    fn take(&self) -> String {
        std::mem::take(&mut *self.requested.lock().unwrap()).join(",")
    }
}

impl NetProvider for Images {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let name = url.rsplit('/').next().unwrap().to_string();
        let is_bad = name == "bad.svg";
        if name == "slow.svg" {
            self.waiting.lock().unwrap().push(handler);
            return;
        }
        self.requested.lock().unwrap().push(name);
        if is_bad {
            return handler.error(url, "404".into());
        }
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"/>"#;
        handler.bytes(url, Bytes::from_static(svg.as_bytes()));
    }
}

fn load(img: &str, width: u32, scale: f32) -> (HtmlDocument, Arc<Images>) {
    let images = Arc::new(Images::default());
    let mut doc = HtmlDocument::from_html(
        &format!("<html><style>img {{ display: block }}</style><body>{img}</body></html>"),
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            net_provider: Some(images.clone()),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            viewport: Some(Viewport::new(width, 600, scale, ColorScheme::Light)),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    (doc, images)
}

fn requested(img: &str, width: u32, scale: f32) -> String {
    load(img, width, scale).1.take()
}

fn img_size(doc: &BaseDocument) -> (f64, f64) {
    let img = doc.query_selector("img").unwrap().unwrap();
    let rect = doc.get_client_bounding_rect(img).unwrap();
    (rect.width, rect.height)
}

#[derive(Default)]
struct ImageEvents(Vec<String>);

impl EventHandler for &mut ImageEvents {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        if matches!(event.data, DomEventData::Load | DomEventData::Error) {
            self.0.push(event.name().to_string());
        }
    }
}

/// The `load` and `error` events since the last call
fn image_events(doc: &mut HtmlDocument) -> String {
    let mut events = ImageEvents::default();
    EventDriver::new(doc, &mut events).flush_pending_events();
    events.0.join(",")
}

fn attribute(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

#[test]
fn density_descriptors_follow_the_scale_of_the_screen() {
    let img = r#"<img src="a.svg" srcset="b.svg 2x, c.svg 3x">"#;
    assert_eq!(requested(img, 800, 1.0), "a.svg");
    assert_eq!(requested(img, 1600, 2.0), "b.svg");
    assert_eq!(requested(img, 4000, 5.0), "c.svg");
    assert_eq!(
        requested(r#"<img srcset="a.svg 0x, b.svg 1x">"#, 800, 1.0),
        "b.svg"
    );
}

#[test]
fn width_descriptors_follow_sizes_and_the_viewport() {
    let img = r#"<img src="old.svg" sizes="(max-width: 500px) 100vw, 200px"
                      srcset="s.svg 200w, m.svg 400w, l.svg 800w">"#;
    assert_eq!(requested(img, 400, 1.0), "m.svg");
    assert_eq!(requested(img, 1000, 1.0), "s.svg");
    assert_eq!(requested(img, 2000, 2.0), "m.svg");

    let without_sizes = r#"<img srcset="s.svg 200w, m.svg 400w, l.svg 800w">"#;
    assert_eq!(requested(without_sizes, 600, 1.0), "l.svg");
}

#[test]
fn density_divides_the_natural_size() {
    let (doc, _) = load(r#"<img srcset="a.svg 2x">"#, 800, 1.0);
    assert_eq!(img_size(&doc), (50.0, 25.0));
    // 400w at 200px is a density of 2 as well
    let (doc, _) = load(r#"<img srcset="a.svg 400w" sizes="200px">"#, 800, 1.0);
    assert_eq!(img_size(&doc), (50.0, 25.0));
    let (doc, _) = load(r#"<img src="a.svg">"#, 800, 1.0);
    assert_eq!(img_size(&doc), (100.0, 50.0));
}

#[test]
fn density_belongs_to_the_element_and_not_to_the_cached_image() {
    let img = r#"<p><img srcset="a.svg 2x"></p><p><b><img id="plain" src="a.svg"></b></p>"#;
    let (doc, _) = load(img, 800, 1.0);
    let plain = doc.get_element_by_id("plain").unwrap();
    assert_eq!(doc.get_client_bounding_rect(plain).unwrap().width, 100.0);
    assert_eq!(img_size(&doc), (50.0, 25.0));
}

#[test]
fn changed_screen_loads_another_image() {
    let (mut doc, images) = load(r#"<img src="a.svg" srcset="b.svg 2x">"#, 800, 1.0);
    assert_eq!(images.take(), "a.svg");

    doc.set_viewport(Viewport::new(1600, 1200, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(images.take(), "b.svg");
    doc.resolve_at_time_origin();
    assert_eq!(img_size(&doc), (50.0, 25.0));

    // Nothing is loaded again if the choice stays the same
    doc.set_viewport(Viewport::new(1400, 1200, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(images.take(), "");
}

#[test]
fn changed_attributes_load_another_image() {
    let (mut doc, images) = load(r#"<img src="a.svg">"#, 800, 1.0);
    let img = doc.query_selector("img").unwrap().unwrap();
    assert_eq!(images.take(), "a.svg");

    doc.mutate()
        .set_attribute(img, attribute("srcset"), "s.svg 400w, l.svg 800w");
    assert_eq!(images.take(), "l.svg");
    doc.mutate().set_attribute(img, attribute("sizes"), "50vw");
    assert_eq!(images.take(), "s.svg");
    doc.mutate().clear_attribute(img, attribute("sizes"));
    doc.mutate().clear_attribute(img, attribute("srcset"));
    doc.resolve_at_time_origin();
    assert_eq!(img_size(&doc), (100.0, 50.0));

    doc.mutate().clear_attribute(img, attribute("src"));
    let element = doc.get_node(img).unwrap().element_data().unwrap();
    assert!(element.image_data().is_none());
}

#[test]
fn image_removed_from_the_document_is_not_loaded_again() {
    let (mut doc, images) = load(r#"<img srcset="a.svg, b.svg 2x">"#, 800, 1.0);
    assert_eq!(images.take(), "a.svg");
    let img = doc.query_selector("img").unwrap().unwrap();
    doc.mutate().remove_node(img);
    doc.set_viewport(Viewport::new(1600, 1200, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(images.take(), "");
}

#[test]
fn image_stays_if_the_one_for_the_new_screen_fails() {
    let (mut doc, images) = load(r#"<img srcset="a.svg, bad.svg 2x">"#, 800, 1.0);
    assert_eq!(img_size(&doc), (100.0, 50.0));
    assert_eq!(image_events(&mut doc), "load");
    images.take();

    for width in [1600, 1500, 1400] {
        doc.set_viewport(Viewport::new(width, 1200, 2.0, ColorScheme::Light));
        doc.resolve_at_time_origin();
        doc.resolve_at_time_origin();
        assert_eq!(img_size(&doc), (100.0, 50.0));
    }
    assert_eq!(images.take(), "bad.svg");
    assert_eq!(image_events(&mut doc), "");
}

#[test]
fn first_image_that_fails_fires_an_error() {
    let (mut doc, _) = load(r#"<img srcset="slow.svg, bad.svg 2x">"#, 800, 1.0);
    doc.set_viewport(Viewport::new(1600, 1200, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    doc.resolve_at_time_origin();
    assert_eq!(image_events(&mut doc), "error");
}

#[test]
fn resizing_changes_the_density_without_loading_again() {
    let (mut doc, images) = load(r#"<img srcset="a.svg 400w">"#, 200, 1.0);
    assert_eq!(img_size(&doc), (50.0, 25.0));
    doc.set_viewport(Viewport::new(100, 600, 1.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(img_size(&doc), (25.0, 12.5));
    assert_eq!(image_events(&mut doc), "load");
    assert_eq!(images.take(), "a.svg");
}

#[test]
fn image_that_fits_exactly_is_enough() {
    let img = r#"<img srcset="exact.svg 1080w, large.svg 5000w">"#;
    for scale in [1.0, 1.75, 2.625, 2.75, 3.0] {
        assert_eq!(requested(img, 1080, scale), "exact.svg", "scale {scale}");
    }
}

#[test]
fn iframe_uses_the_scale_of_its_parent() {
    let iframe = r#"<iframe srcdoc="<img srcset='a.svg, b.svg 2x'>"></iframe>"#;
    let (mut doc, images) = load(iframe, 1600, 2.0);
    doc.resolve_at_time_origin();
    doc.resolve_at_time_origin();
    assert_eq!(images.take(), "b.svg");
}
