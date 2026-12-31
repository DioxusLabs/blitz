use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::SpecialElementData;
use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::{DomEvent, DomEventData, EventState};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::node_id::NodeId;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::{Arc, Mutex};

const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Encode a solid RGBA image as an uncompressed PNG (stored zlib blocks).
fn solid_rgba_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in data {
            crc ^= byte as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + byte as u32) % 65_521;
            b = (b + a) % 65_521;
        }
        (b << 16) | a
    }

    fn push_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let crc_start = out.len();
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        let crc = crc32(&out[crc_start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut raw = Vec::with_capacity(((width * 4) + 1) as usize * height as usize);
    for _ in 0..height {
        raw.push(0); // filter: None
        for _ in 0..width {
            raw.extend_from_slice(&rgba);
        }
    }

    // Wrap raw scanlines in stored zlib blocks (max 65535 bytes each).
    let mut zlib = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65_535).peekable();
    while let Some(chunk) = chunks.next() {
        let is_final = chunks.peek().is_none() as u8;
        let len = chunk.len() as u16;
        zlib.push(is_final);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA

    let mut png = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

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

fn new_doc(html: &str, scale: f32, net: Arc<ManualNetProvider>) -> HtmlDocument {
    HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 300, scale, ColorScheme::Light)),
            net_provider: Some(net),
            ..Default::default()
        },
    )
}

#[test]
fn content_url_hidpi_media_queries_and_pseudos() {
    let net = Arc::new(ManualNetProvider::default());
    let html = r#"<html><head><style>
        .badge::before { content: url("https://example.test/icon.png"); }
        .badge::after { content: url("https://example.test/tail.png"); }
        @media (-webkit-min-device-pixel-ratio: 2) {
            .wk { content: url("https://example.test/wk-2x.png"); }
        }
        @media (min-resolution: 2dppx) {
            .dppx { content: url("https://example.test/dppx-2x.png"); }
        }
    </style></head><body>
        <span class="badge">hi</span>
        <div class="wk">wk</div>
        <div class="dppx">dppx</div>
    </body></html>"#;

    let mut doc = new_doc(html, 1.0, net.clone());
    doc.resolve_at_time_origin();

    let badge = doc.query_selector(".badge").unwrap().unwrap();
    let before = doc.get_node(badge).unwrap().before().expect("::before");
    let after = doc.get_node(badge).unwrap().after().expect("::after");
    let wk = doc.query_selector(".wk").unwrap().unwrap();
    let dppx = doc.query_selector(".dppx").unwrap().unwrap();

    let reqs = net.take_all();
    assert_eq!(reqs.len(), 2, "2x media queries must not fire at 1x");
    for (url, handler) in reqs {
        assert!(url == "https://example.test/icon.png" || url == "https://example.test/tail.png");
        handler.bytes(url, Bytes::from(solid_rgba_png(32, 24, [0, 180, 0, 255])));
    }
    doc.resolve_at_time_origin();

    for pe in [before, after] {
        let el = doc.get_node(pe).unwrap().element_data().unwrap();
        assert!(el.has_loaded_content_image());
        let img = el.raster_image_data().unwrap();
        assert_eq!((img.width, img.height), (32, 24));
    }
    assert!(
        !doc.get_node(wk)
            .unwrap()
            .element_data()
            .unwrap()
            .has_loaded_content_image()
    );
    assert!(
        !doc.get_node(dppx)
            .unwrap()
            .element_data()
            .unwrap()
            .has_loaded_content_image()
    );

    doc.set_viewport(Viewport::new(400, 300, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    let reqs = net.take_all();
    assert_eq!(reqs.len(), 2);
    for (url, handler) in reqs {
        handler.bytes(url, Bytes::from(solid_rgba_png(200, 80, [0, 180, 0, 255])));
    }
    doc.resolve_at_time_origin();

    for id in [wk, dppx] {
        let el = doc.get_node(id).unwrap().element_data().unwrap();
        assert!(el.has_loaded_content_image());
        let img = el.raster_image_data().unwrap();
        assert_eq!((img.width, img.height), (200, 80));
    }
}

#[test]
fn content_url_lifecycle_fallback_stale_and_img_override() {
    let net = Arc::new(ManualNetProvider::default());
    let html = r#"<html><head><style>
        .a { content: url("https://example.test/a.png"); }
        .b { content: url("https://example.test/b.png"); }
        .c { content: none; }
    </style></head><body>
        <div id="dyn" class="a">fallback</div>
        <img id="pic" class="a" src="https://example.test/img.png">
    </body></html>"#;

    let mut doc = new_doc(html, 1.0, net.clone());
    let dyn_id = doc.get_element_by_id("dyn").unwrap();
    let pic_id = doc.get_element_by_id("pic").unwrap();
    doc.resolve_at_time_origin();

    let mut recorder = ImageEventRecorder::default();
    let reqs = net.take_all();
    let mut a_handler = None;
    let mut real_img_handler = None;
    for (url, handler) in reqs {
        if url == "https://example.test/a.png" {
            a_handler = Some(handler);
        } else if url == "https://example.test/img.png" {
            real_img_handler = Some(handler);
        }
    }

    // While loading, fallback remains active.
    assert!(
        !doc.get_node(dyn_id)
            .unwrap()
            .element_data()
            .unwrap()
            .has_loaded_content_image()
    );

    // Load underlying <img> first -> fires Load event for `pic`.
    real_img_handler.unwrap().bytes(
        "https://example.test/img.png".into(),
        Bytes::from_static(PNG_1X1),
    );
    doc.resolve_at_time_origin();
    assert_eq!(recorder.flush(&mut doc), vec![(pic_id, "load")]);

    // Switch #dyn from .a -> .b before .a finishes.
    doc.mutate().set_attribute(
        dyn_id,
        markup5ever::QualName::new(None, markup5ever::ns!(), markup5ever::local_name!("class")),
        "b",
    );
    doc.resolve_at_time_origin();
    let (_, b_handler) = net.take_all().pop().unwrap();

    // .a arrives: overrides #pic's <img> (without firing Load on #pic),
    // and must NOT overwrite #dyn (which already moved to .b).
    a_handler.unwrap().bytes(
        "https://example.test/a.png".into(),
        Bytes::from(solid_rgba_png(40, 20, [0, 180, 0, 255])),
    );
    doc.resolve_at_time_origin();
    assert!(recorder.flush(&mut doc).is_empty());
    let pic_el = doc.get_node(pic_id).unwrap().element_data().unwrap();
    assert!(pic_el.has_loaded_content_image());
    assert_eq!(
        (
            pic_el.raster_image_data().unwrap().width,
            pic_el.raster_image_data().unwrap().height
        ),
        (40, 20)
    );
    assert!(
        !doc.get_node(dyn_id)
            .unwrap()
            .element_data()
            .unwrap()
            .has_loaded_content_image()
    );

    // .b arrives -> replaces #dyn with (60, 30).
    b_handler.bytes(
        "https://example.test/b.png".into(),
        Bytes::from(solid_rgba_png(60, 30, [0, 0, 200, 255])),
    );
    doc.resolve_at_time_origin();
    let dyn_el = doc.get_node(dyn_id).unwrap().element_data().unwrap();
    assert!(dyn_el.has_loaded_content_image());
    assert_eq!(
        (
            dyn_el.raster_image_data().unwrap().width,
            dyn_el.raster_image_data().unwrap().height
        ),
        (60, 30)
    );

    // Transition #dyn and #pic to `content: none`: clears content_image,
    // and #pic cleanly falls back to its underlying <img> (1x1).
    for id in [dyn_id, pic_id] {
        doc.mutate().set_attribute(
            id,
            markup5ever::QualName::new(None, markup5ever::ns!(), markup5ever::local_name!("class")),
            "c",
        );
    }
    doc.resolve_at_time_origin();
    let dyn_el = doc.get_node(dyn_id).unwrap().element_data().unwrap();
    assert!(!dyn_el.has_loaded_content_image());
    assert!(dyn_el.image_data().is_none());
    let pic_el = doc.get_node(pic_id).unwrap().element_data().unwrap();
    assert!(!pic_el.has_loaded_content_image());
    assert_eq!(
        (
            pic_el.raster_image_data().unwrap().width,
            pic_el.raster_image_data().unwrap().height
        ),
        (1, 1)
    );

    // Failed content image fetch marks Status::Error and must not emit an
    // <img> DOM error event or clear the underlying <img>.
    doc.mutate().set_attribute(
        pic_id,
        markup5ever::QualName::new(None, markup5ever::ns!(), markup5ever::local_name!("style")),
        r#"content: url("https://example.test/fail-content.png");"#,
    );
    doc.resolve_at_time_origin();
    let (fail_url, fail_handler) = net.take_all().pop().unwrap();
    assert_eq!(fail_url, "https://example.test/fail-content.png");
    fail_handler.error(fail_url, "500".into());
    doc.resolve_at_time_origin();
    assert!(recorder.flush(&mut doc).is_empty());
    let pic_el = doc.get_node(pic_id).unwrap().element_data().unwrap();
    assert!(!pic_el.has_loaded_content_image());
    assert_eq!(
        pic_el.content_image.as_ref().unwrap().status,
        blitz_dom::node::Status::Error
    );
    assert_eq!(
        (
            pic_el.raster_image_data().unwrap().width,
            pic_el.raster_image_data().unwrap().height
        ),
        (1, 1)
    );
}

#[test]
fn content_image_set_density_scale_change_and_bounds() {
    let net = Arc::new(ManualNetProvider::default());
    let html = r#"<html><head><style>
        body { margin: 0; }
        #std { content: image-set(url("https://example.test/s1.png") 1x, "https://example.test/s2.png" 2x); }
        #wk { content: -webkit-image-set(url("https://example.test/w1.png") 1x, url("https://example.test/w2.png") 2x); }
        #same { content: image-set(url("https://example.test/same.png") 1x, url("https://example.test/same.png") 2x); }
        #pe::before { content: image-set(url("https://example.test/p1.png") 1x, url("https://example.test/p2.png") 2x); }
        #tiny { content: image-set(url("https://example.test/tiny.png") 1e-38x); }
        #zero { content: image-set(url("https://example.test/zero.png") 0x); }
    </style></head><body>
        <span id="std">std</span>
        <span id="wk">wk</span>
        <span id="same">same</span>
        <span id="pe">pe</span>
        <span id="tiny">tiny</span>
        <span id="zero">zero</span>
    </body></html>"#;

    let mut doc = new_doc(html, 1.0, net.clone());
    doc.resolve_at_time_origin();

    let reqs = net.take_all();
    assert!(
        !reqs
            .iter()
            .any(|(u, _)| u.contains("s2.png") || u.contains("w2.png")),
        "2x candidates must not be requested at 1x"
    );
    assert!(
        !reqs.iter().any(|(u, _)| u.contains("zero.png")),
        "0x candidate must be rejected by the parser"
    );
    for (url, handler) in reqs {
        handler.bytes(url, Bytes::from(solid_rgba_png(100, 40, [0, 180, 0, 255])));
    }
    doc.resolve_at_time_origin();

    let tiny = doc.get_element_by_id("tiny").unwrap();
    let tiny_size = doc.get_node(tiny).unwrap().final_layout().size;
    assert_eq!((tiny_size.width, tiny_size.height), (100.0, 40.0));

    let zero = doc.get_element_by_id("zero").unwrap();
    assert!(
        !doc.get_node(zero)
            .unwrap()
            .element_data()
            .unwrap()
            .has_loaded_content_image()
    );

    let same = doc.get_element_by_id("same").unwrap();
    let same_size = doc.get_node(same).unwrap().final_layout().size;
    assert_eq!((same_size.width, same_size.height), (100.0, 40.0));
    let pe = doc.get_element_by_id("pe").unwrap();
    let pe_before = doc.get_node(pe).unwrap().before().expect("::before");
    let pe_size = doc.get_node(pe_before).unwrap().final_layout().size;
    assert_eq!((pe_size.width, pe_size.height), (100.0, 40.0));

    // Switch DPR 1x -> 2x: image-set() must re-select 2x candidates and scale
    // their intrinsic layout size by 1/2 (200x80 -> 100x40 CSS px), and
    // re-scale same-URL density candidates without refetching (100x40 -> 50x20).
    doc.set_viewport(Viewport::new(400, 300, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    let reqs = net.take_all();
    assert_eq!(reqs.len(), 3);
    for (url, handler) in reqs {
        assert!(url.ends_with("s2.png") || url.ends_with("w2.png") || url.ends_with("p2.png"));
        handler.bytes(url, Bytes::from(solid_rgba_png(200, 80, [0, 180, 0, 255])));
    }
    doc.resolve_at_time_origin();

    for id in ["std", "wk"] {
        let node_id = doc.get_element_by_id(id).unwrap();
        let size = doc.get_node(node_id).unwrap().final_layout().size;
        assert_eq!((size.width, size.height), (100.0, 40.0));
    }
    let pe_el = doc.get_node(pe_before).unwrap().element_data().unwrap();
    assert!(pe_el.has_loaded_content_image());
    let pe_size = doc.get_node(pe_before).unwrap().final_layout().size;
    assert_eq!((pe_size.width, pe_size.height), (100.0, 40.0));
    let same_size = doc.get_node(same).unwrap().final_layout().size;
    assert_eq!((same_size.width, same_size.height), (50.0, 20.0));
}

#[test]
fn late_content_image_replaces_fixed_box_and_clears_table_root() {
    let net = Arc::new(ManualNetProvider::default());
    let html = r#"<html><head><style>
        body { margin: 0; background: white; }
        table.pic {
            border-collapse: collapse;
            width: 200px;
            height: 40px;
            content: url("https://example.test/banner.png");
        }
        table.pic tr { background: #00f; }
        table.pic td { border: 6px solid #f00; color: black; }
    </style></head><body>
        <table id="t" class="pic"><tr><td>fallback</td></tr></table>
    </body></html>"#;

    let mut doc = new_doc(html, 1.0, net.clone());
    doc.resolve_at_time_origin();
    let table_id = doc.get_element_by_id("t").unwrap();

    // Before load, the table is laid out as a normal collapsed-border table.
    assert!(matches!(
        doc.get_node(table_id)
            .unwrap()
            .element_data()
            .unwrap()
            .special_data,
        SpecialElementData::TableRoot(_)
    ));

    let (_, handler) = net.take_all().pop().unwrap();
    handler.bytes(
        "https://example.test/banner.png".into(),
        Bytes::from(solid_rgba_png(200, 40, [0, 180, 0, 255])),
    );
    doc.resolve_at_time_origin();

    // TableRoot must be cleared so collapsed borders and row backgrounds stop painting.
    assert!(!matches!(
        doc.get_node(table_id)
            .unwrap()
            .element_data()
            .unwrap()
            .special_data,
        SpecialElementData::TableRoot(_)
    ));

    let pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, 200, 40, 0, 0),
        200,
        40,
    );
    let center = ((20 * 200) + 100) * 4;
    let border = 2 * 4;
    assert_eq!(&pixels[center..center + 4], &[0, 180, 0, 255]);
    assert_eq!(&pixels[border..border + 4], &[0, 180, 0, 255]);
}
