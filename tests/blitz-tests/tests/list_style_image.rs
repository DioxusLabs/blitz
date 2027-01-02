use std::sync::{Arc, Mutex};

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::{ImageData, ListItemLayoutPosition, Marker, Status};
use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::{DomEvent, DomEventData, EventState};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::node_id::NodeId;
use markup5ever::{QualName, local_name, ns};

// 8x8 solid green (#00ff00) PNG.
const GREEN_PNG_8X8: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x08, 0x06, 0x00, 0x00, 0x00, 0xc4, 0x0f, 0xbe,
    0x8b, 0x00, 0x00, 0x00, 0x0f, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0xf8, 0x4f, 0x00,
    0x8e, 0x0c, 0x05, 0x00, 0x83, 0x17, 0x7f, 0x81, 0xfa, 0x94, 0x77, 0x3c, 0x00, 0x00, 0x00, 0x00,
    0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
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
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        _state: &mut EventState,
    ) {
        if matches!(event.data, DomEventData::Load | DomEventData::Error) {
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

fn marker_of(doc: &HtmlDocument, id: NodeId) -> Option<Marker> {
    doc.get_node(id)
        .and_then(|n| n.element_data())
        .and_then(|el| el.list_item_data.as_deref())
        .map(|item| item.marker.clone())
}

fn has_green_pixel(pixels: &[u8]) -> bool {
    pixels
        .chunks_exact(4)
        .any(|px| px[0] < 32 && px[1] > 200 && px[2] < 32 && px[3] > 200)
}

#[test]
fn list_style_image_shares_fetch_paints_inside_and_outside_and_preserves_img_events() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<!DOCTYPE html>
        <html>
        <head><style>
            body { margin: 0; background: white; font-size: 16px; }
            ul { margin: 0; padding-left: 32px; }
            #inside { list-style-position: inside; list-style-image: url("https://example.test/marker.png"); }
            #outside { list-style-position: outside; list-style-type: none; list-style-image: url("https://example.test/marker.png"); }
        </style></head>
        <body>
            <img id="img" src="https://example.test/marker.png" style="display:none">
            <ul>
                <li id="inside">inside</li>
                <li id="outside">outside</li>
            </ul>
        </body>
        </html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    doc.set_viewport(blitz_traits::shell::Viewport::new(
        200,
        100,
        1.0,
        blitz_traits::shell::ColorScheme::Light,
    ));

    let img_id = doc.get_element_by_id("img").unwrap();
    let inside_id = doc.get_element_by_id("inside").unwrap();
    let outside_id = doc.get_element_by_id("outside").unwrap();

    // First resolve flushes style images; the URL is already pending from <img>,
    // so only a single network request is issued.
    doc.resolve_at_time_origin();
    let reqs = net.take_all();
    assert_eq!(reqs.len(), 1, "<img> and list-style-image must coalesce");
    let (url, handler) = reqs.into_iter().next().unwrap();
    assert_eq!(url, "https://example.test/marker.png");

    // While loading, inside falls back to `disc` and outside has no marker (`list-style-type: none`).
    assert_eq!(marker_of(&doc, inside_id), Some(Marker::Char('•')));
    assert_eq!(marker_of(&doc, outside_id), None);

    // Complete the shared fetch.
    handler.bytes(url, Bytes::from_static(GREEN_PNG_8X8));
    doc.resolve_at_time_origin();

    // <img> receives a load event; <li> elements must not.
    let mut recorder = ImageEventRecorder::default();
    let events = recorder.flush(&mut doc);
    assert_eq!(events, vec![(img_id, "load")]);

    // Both list items now have Marker::Image(8x8) and share the exact decoded buffer with <img>.
    assert_eq!(
        marker_of(&doc, inside_id),
        Some(Marker::Image(taffy::Size {
            width: 8.0,
            height: 8.0,
        }))
    );
    assert_eq!(
        marker_of(&doc, outside_id),
        Some(Marker::Image(taffy::Size {
            width: 8.0,
            height: 8.0,
        }))
    );
    assert!(matches!(
        doc.get_node(outside_id)
            .unwrap()
            .element_data()
            .unwrap()
            .list_item_data
            .as_deref()
            .unwrap()
            .position,
        ListItemLayoutPosition::OutsideImage
    ));

    let img_blob_id = match doc
        .get_node(img_id)
        .unwrap()
        .element_data()
        .unwrap()
        .image_data()
        .unwrap()
    {
        ImageData::Raster(r) => r.data.id(),
        _ => panic!("expected raster image on <img>"),
    };
    for li_id in [inside_id, outside_id] {
        let li_res = doc
            .get_node(li_id)
            .unwrap()
            .element_data()
            .unwrap()
            .list_style_image
            .as_ref()
            .unwrap();
        assert_eq!(li_res.status, Status::Ok);
        match &li_res.image {
            ImageData::Raster(r) => assert_eq!(img_blob_id, r.data.id()),
            _ => panic!("expected shared raster image on <li>"),
        }
    }

    // Painting renders green pixels for both the inside and outside markers
    // (`<img>` is `display: none`).
    let pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, 200, 100, 0, 0),
        200,
        100,
    );
    let inside_y = doc.get_node(inside_id).unwrap().final_layout().location.y as usize;
    let outside_y = doc.get_node(outside_id).unwrap().final_layout().location.y as usize;
    let row_slice = |y0: usize, y1: usize| &pixels[(y0 * 200 * 4)..(y1 * 200 * 4)];
    assert!(
        has_green_pixel(row_slice(inside_y, inside_y + 20)),
        "inside marker should paint green pixels"
    );
    assert!(
        has_green_pixel(row_slice(outside_y, outside_y + 20)),
        "outside marker should paint green pixels"
    );
}

#[test]
fn list_style_image_stale_response_and_error_fallback() {
    let net = Arc::new(ManualNetProvider::default());
    let mut doc = HtmlDocument::from_html(
        r#"<!DOCTYPE html>
        <html><body>
            <img id="img" src="https://example.test/fail.png">
            <ul>
                <li id="swap" style="list-style-type: square; list-style-image: url('https://example.test/old.png')">swap</li>
                <li id="fail" style="list-style-type: square; list-style-image: url('https://example.test/fail.png')">fail</li>
            </ul>
        </body></html>"#,
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );

    let img_id = doc.get_element_by_id("img").unwrap();
    let swap_id = doc.get_element_by_id("swap").unwrap();
    let fail_id = doc.get_element_by_id("fail").unwrap();

    doc.resolve_at_time_origin();
    let mut reqs = net.take_all();
    assert_eq!(reqs.len(), 2);
    let fail_pos = reqs
        .iter()
        .position(|(u, _)| u == "https://example.test/fail.png")
        .unwrap();
    let (_, fail_handler) = reqs.remove(fail_pos);
    let (_, old_handler) = reqs.remove(0);

    // Swap `swap`'s list-style-image to `new.png` before `old.png` finishes.
    doc.mutate().set_attribute(
        swap_id,
        QualName::new(None, ns!(), local_name!("style")),
        "list-style-type: square; list-style-image: url('https://example.test/new.png')",
    );
    doc.resolve_at_time_origin();
    let (_, new_handler) = net.take_all().pop().unwrap();

    // Stale `old.png` completes — must be ignored by `swap`.
    old_handler.bytes(
        "https://example.test/old.png".into(),
        Bytes::from_static(GREEN_PNG_8X8),
    );
    // Shared `fail.png` fails — `<img>` gets error event, `fail` stays on square fallback.
    fail_handler.error("https://example.test/fail.png".into(), "404".into());
    doc.resolve_at_time_origin();

    let mut recorder = ImageEventRecorder::default();
    let events = recorder.flush(&mut doc);
    assert_eq!(events, vec![(img_id, "error")]);

    assert_eq!(marker_of(&doc, swap_id), Some(Marker::Char('▪')));
    assert_eq!(marker_of(&doc, fail_id), Some(Marker::Char('▪')));
    assert_eq!(
        doc.get_node(fail_id)
            .unwrap()
            .element_data()
            .unwrap()
            .list_style_image
            .as_ref()
            .unwrap()
            .status,
        Status::Error
    );

    // Current `new.png` completes — `swap` updates to Marker::Image.
    new_handler.bytes(
        "https://example.test/new.png".into(),
        Bytes::from_static(GREEN_PNG_8X8),
    );
    doc.resolve_at_time_origin();
    assert_eq!(
        marker_of(&doc, swap_id),
        Some(Marker::Image(taffy::Size {
            width: 8.0,
            height: 8.0,
        }))
    );
}
