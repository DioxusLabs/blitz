use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, LocalName, QualName, ns};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::{
    events::{DomEvent, EventDispatchSource},
    shell::{ColorScheme, Viewport},
    time::Timestamp,
};

fn click(doc: &mut BaseDocument, name: &str) {
    let id = doc.get_element_by_id(name).unwrap();
    let data = doc
        .get_node(id)
        .unwrap()
        .synthetic_click_event(Default::default());
    let mut event = DomEvent::new(id, data, EventDispatchSource::UserAgent, Timestamp::ZERO);
    doc.handle_dom_event(&mut event, false);
    doc.resolve_at_frame_time();
}

fn sample(doc: &mut HtmlDocument, name: &str, color: [u8; 3]) {
    let pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, doc, 1.0, 200, 120, 0, 0),
        200,
        120,
    );
    let offset = (60 * 200 + 70) * 4;
    assert_eq!(&pixels[offset..offset + 3], &color, "{name} paint");
    assert_eq!(
        doc.element_from_point(70., 60.),
        doc.get_element_by_id(name),
        "{name} hit"
    );
}

#[test]
fn popover_order_survives_detach_and_attribute_removal() {
    let mut doc = HtmlDocument::from_html(
        r#"<!doctype html><style>
        body { margin: 0; height: 1000px }
        #clip { transform:translate(90px, 30px); overflow:hidden; width:2px; height:2px }
        #a, #b, #cover { position:fixed; inset:40px auto auto 50px; margin:0;
                          width:60px; height:40px; padding:0; border:0 }
        #cover { background:red; z-index:999 }
        #a { background:lime; z-index:5 }
        #b { background:blue; z-index:-1 }
    </style>
    <button id=open-a popovertarget=a></button>
    <button id=open-b popovertarget=b></button>
    <div id=clip><div id=b popover=manual></div><div id=a popover=manual></div></div>
    <div id=cover></div>"#,
        DocumentConfig {
            viewport: Some(Viewport::new(200, 120, 1., ColorScheme::Light)),
            incremental: Some(true),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    let clip = doc.get_element_by_id("clip").unwrap();
    let a = doc.get_element_by_id("a").unwrap();
    let b = doc.get_element_by_id("b").unwrap();
    sample(&mut doc, "cover", [255, 0, 0]);
    click(&mut doc, "open-a");
    assert_eq!(doc.popover_invoker(a), doc.get_element_by_id("open-a"));
    sample(&mut doc, "a", [0, 255, 0]);
    doc.scroll_viewport_by(0., -300.);
    doc.resolve_at_frame_time();
    assert_eq!(doc.viewport_scroll().y, 300.);
    assert_eq!(doc.hit(70., 360.).unwrap().node_id, a);
    doc.scroll_viewport_by(0., 300.);
    doc.resolve_at_frame_time();
    click(&mut doc, "open-b");
    sample(&mut doc, "b", [0, 0, 255]);
    doc.mutate().remove_node(b);
    assert_eq!(doc.popover_invoker(b), None);
    doc.resolve_at_frame_time();
    sample(&mut doc, "a", [0, 255, 0]);
    doc.mutate().append_children(clip, &[b]);
    doc.resolve_at_frame_time();
    sample(&mut doc, "a", [0, 255, 0]);
    doc.mutate()
        .clear_attribute(a, QualName::new(None, ns!(), LocalName::from("popover")));
    doc.resolve_at_frame_time();
    assert_eq!(doc.popover_invoker(a), None);
    sample(&mut doc, "cover", [255, 0, 0]);
}

#[test]
fn popover_uses_the_opening_button_as_its_implicit_anchor() {
    let mut doc = HtmlDocument::from_html(
        r#"<!doctype html><style>
        #clip { transform:translate(90px,30px); overflow:hidden; width:2px; height:2px }
        button { position:absolute; left:10px; top:30px; width:50px; height:20px; border:0; padding:0 }
        #second { left:90px }
        #pop { position:fixed; inset:auto; margin:0; padding:0; border:0; background:lime;
               position-anchor:auto; left:anchor(right,3px); top:anchor(bottom,4px);
               width:anchor-size(width,7px); height:30px }
    </style>
    <div id=clip><div id=pop popover=manual></div></div>
    <button id=first popovertarget=pop></button>
    <button id=second popovertarget=pop></button>"#,
        DocumentConfig {
            viewport: Some(Viewport::new(200, 120, 1., ColorScheme::Light)),
            incremental: Some(true),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    let first = doc.get_element_by_id("first").unwrap();
    let pop = doc.get_element_by_id("pop").unwrap();
    let geometry = |doc: &BaseDocument| {
        let node = doc.get_node(pop).unwrap();
        let p = node.absolute_position(0., 0.);
        (p.x, p.y, node.final_layout().size.width)
    };
    click(&mut doc, "first");
    assert_eq!(geometry(&doc), (60., 50., 50.));
    sample(&mut doc, "pop", [0, 255, 0]);
    doc.mutate().set_style_property(first, "left", "45px");
    doc.resolve_at_frame_time();
    assert_eq!(geometry(&doc), (95., 50., 50.));
    assert_ne!(doc.element_from_point(70., 60.), Some(pop));
    doc.mutate().remove_node(first);
    doc.resolve_at_frame_time();
    assert_eq!(geometry(&doc), (3., 4., 7.));
    click(&mut doc, "second");
    click(&mut doc, "second");
    assert_eq!(geometry(&doc), (140., 50., 50.));
}

#[test]
fn lower_layer_can_anchor_higher_but_not_the_reverse() {
    let mut doc = HtmlDocument::from_html(
        r#"<!doctype html>
        <style>
        [popover] { position:fixed; inset:auto; margin:0; padding:0; border:0;
                    left:10px; top:30px; width:50px; height:20px }
        #query { position-anchor:--source; left:anchor(right,3px) }
        #source { anchor-name:--source }
        </style>
        <div id=query popover=manual></div><div id=source popover=manual></div>
        <button id=open-query popovertarget=query></button><button id=open-source popovertarget=source></button>"#,
        Default::default(),
    );
    doc.viewport_mut().window_size = (320, 200);
    doc.set_incremental_layout(true);
    doc.resolve_at_time_origin();
    let query = doc.get_element_by_id("query").unwrap();
    let x = |doc: &BaseDocument| doc.get_node(query).unwrap().absolute_position(0., 0.).x;
    click(&mut doc, "open-source");
    click(&mut doc, "open-query");
    assert_eq!(x(&doc), 60.);
    click(&mut doc, "open-source");
    assert_eq!(x(&doc), 3.);
    click(&mut doc, "open-source");
    assert_eq!(x(&doc), 3.);
    click(&mut doc, "open-query");
    click(&mut doc, "open-query");
    assert_eq!(x(&doc), 60.);
}
