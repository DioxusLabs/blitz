use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use blitz_dom::{DocumentConfig, node::ImageData, qual_name};
use blitz_html::HtmlDocument;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

struct ImageProvider {
    bytes: &'static [u8],
    requests: AtomicUsize,
}

impl NetProvider for ImageProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        handler.bytes(request.url.to_string(), Bytes::from_static(self.bytes));
    }
}

fn check_image_lifetime(bytes: &'static [u8]) {
    let net = Arc::new(ImageProvider {
        bytes,
        requests: AtomicUsize::new(0),
    });
    let mut doc = HtmlDocument::from_html(
        r#"<img id="first" src="image"><img id="second">"#,
        DocumentConfig {
            base_url: Some("https://example.com/".to_string()),
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    let first = doc.get_element_by_id("first").unwrap();
    let second = doc.get_element_by_id("second").unwrap();
    doc.resolve(0.0);
    let image = doc
        .get_node(first)
        .unwrap()
        .element_data()
        .unwrap()
        .image_data()
        .unwrap();
    let is_alive: Box<dyn Fn() -> bool> = match image {
        ImageData::Raster(raster) => {
            let weak = raster.data.downgrade();
            Box::new(move || weak.upgrade().is_some())
        }
        ImageData::Svg(svg) => {
            let weak = Arc::downgrade(&svg.tree);
            Box::new(move || weak.strong_count() != 0)
        }
        ImageData::None => panic!("image not decoded"),
    };

    // A second element can reuse the image while the first one still owns it.
    doc.mutate()
        .set_attribute(second, qual_name!("src"), "image");
    doc.resolve(0.0);
    assert_eq!(net.requests.load(Ordering::Relaxed), 1);
    doc.mutate().remove_and_drop_node(first);
    assert!(is_alive());

    // Navigating can replace the favicon on an existing element.
    doc.mutate()
        .set_attribute(second, qual_name!("src"), "another-image");
    doc.resolve(0.0);
    assert_eq!(net.requests.load(Ordering::Relaxed), 2);
    assert!(
        !is_alive(),
        "the cache should not keep the decoded image alive"
    );

    doc.mutate()
        .set_attribute(second, qual_name!("src"), "image");
    doc.resolve(0.0);
    assert_eq!(net.requests.load(Ordering::Relaxed), 3);
}

#[test]
fn decoded_raster_is_shared_but_not_retained() {
    // A 1 x 1 RGBA PNG.
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240,
        31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    check_image_lifetime(PNG);
}

#[test]
fn parsed_svg_is_shared_but_not_retained() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1" /></svg>"#;
    check_image_lifetime(svg);
}
