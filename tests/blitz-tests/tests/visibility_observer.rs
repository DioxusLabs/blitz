use blitz_dom::{BaseDocument, NodeId, Point, ScrollBehavior};
use blitz_test_harness::Harness;
use blitz_traits::events::{BlitzRect, BlitzVisibleEvent, DomEventData, DomEventKind};
use dioxus_core::prelude::*;
use std::time::{Duration, UNIX_EPOCH};

fn rect(x: f64, y: f64, width: f64, height: f64) -> BlitzRect {
    BlitzRect {
        x,
        y,
        width,
        height,
    }
}

fn drain_visibility(doc: &mut BaseDocument) -> Vec<(NodeId, BlitzVisibleEvent)> {
    let mut events = Vec::new();
    while let Some(event) = doc.pop_pending_event() {
        if let DomEventData::Visible(data) = event.data {
            assert_eq!(event.data.kind(), DomEventKind::Visible);
            assert!(!event.bubbles);
            assert!(!event.cancelable);
            events.push((event.target, data));
        }
    }
    events
}

#[test]
fn initial_observations_and_viewport_scroll_transitions() {
    let mut harness = Harness::from_html(
        r#"<body style="margin:0; height:1600px">
            <div id="zero" style="width:20px; height:0"></div>
            <div id="target" style="position:absolute; top:700px; width:40px; height:50px"></div>
        </body>"#,
    );
    let zero = harness.node("#zero");
    let target = harness.node("#target");
    let mut doc = harness.base_mut();
    doc.observe_visibility(zero);
    doc.observe_visibility(target);
    doc.observe_visibility(target);
    doc.resolve_at_time_origin();

    let root = rect(0.0, 0.0, 800.0, 600.0);
    let events = drain_visibility(&mut doc);
    assert_eq!(events.len(), 2);
    assert!(events.contains(&(
        zero,
        BlitzVisibleEvent {
            bounding_client_rect: rect(0.0, 0.0, 20.0, 0.0),
            intersection_rect: rect(0.0, 0.0, 20.0, 0.0),
            root_bounds: root,
            intersection_ratio: 1.0,
            is_intersecting: true,
            time_ms: 0.0,
        },
    )));
    let initial = BlitzVisibleEvent {
        bounding_client_rect: rect(0.0, 700.0, 40.0, 50.0),
        intersection_rect: BlitzRect::default(),
        root_bounds: root,
        intersection_ratio: 0.0,
        is_intersecting: false,
        time_ms: 0.0,
    };
    assert!(events.contains(&(target, initial)));
    doc.unobserve_visibility(zero);
    doc.unobserve_visibility(target);

    doc.scroll_viewport_by(0.0, -50.0);
    assert_eq!(doc.viewport_scroll().y, 50.0);
    assert!(drain_visibility(&mut doc).is_empty());
    let timestamp = doc.time_origin() + Duration::from_millis(125);
    doc.set_frame_time(timestamp);
    doc.scroll_viewport_by(0.0, -50.0);
    assert_eq!(
        drain_visibility(&mut doc),
        vec![(
            target,
            BlitzVisibleEvent {
                bounding_client_rect: rect(0.0, 600.0, 40.0, 50.0),
                intersection_rect: rect(0.0, 600.0, 40.0, 0.0),
                is_intersecting: true,
                time_ms: 125.0,
                ..initial
            },
        )],
    );
    doc.scroll_viewport_by(0.0, -25.0);
    assert!(drain_visibility(&mut doc).is_empty());
    doc.set_viewport_scroll(Point { x: 0.0, y: 751.0 });
    assert_eq!(
        drain_visibility(&mut doc),
        vec![(
            target,
            BlitzVisibleEvent {
                bounding_client_rect: rect(0.0, -51.0, 40.0, 50.0),
                time_ms: 125.0,
                ..initial
            },
        )],
    );

    doc.unobserve_visibility(target);
    doc.scroll_viewport_by(0.0, 50.0);
    assert!(drain_visibility(&mut doc).is_empty());
}

#[test]
fn ancestor_scrollport_clips_at_its_padding_box() {
    for overflow in ["scroll", "hidden"] {
        let mut harness = Harness::from_html(&format!(
            r#"<body style="margin:0">
                <div id="scroller" style="overflow:{overflow}; width:100px; height:80px; padding:10px; border:5px solid">
                    <div style="height:110px"></div>
                    <div id="target" style="width:40px; height:20px"></div>
                    <div style="height:50px"></div>
                </div>
            </body>"#,
        ));
        let target = harness.node("#target");
        let scroller = harness.node("#scroller");
        let mut doc = harness.base_mut();
        doc.observe_visibility(target);
        doc.resolve_at_time_origin();
        let initial = BlitzVisibleEvent {
            bounding_client_rect: rect(15.0, 125.0, 40.0, 20.0),
            intersection_rect: BlitzRect::default(),
            root_bounds: rect(0.0, 0.0, 800.0, 600.0),
            intersection_ratio: 0.0,
            is_intersecting: false,
            time_ms: 0.0,
        };
        assert_eq!(drain_visibility(&mut doc), vec![(target, initial)]);

        doc.scroll_to(scroller, 0.0, 30.0, ScrollBehavior::Instant);
        assert_eq!(
            drain_visibility(&mut doc),
            vec![(
                target,
                BlitzVisibleEvent {
                    bounding_client_rect: rect(15.0, 95.0, 40.0, 20.0),
                    intersection_rect: rect(15.0, 95.0, 40.0, 10.0),
                    intersection_ratio: 0.5,
                    is_intersecting: true,
                    ..initial
                },
            )],
        );
    }
}

#[test]
fn non_atomic_inline_ancestor_does_not_clip_overflow() {
    let mut harness = Harness::from_html(
        r#"<span style="overflow:hidden"><span id="target">visible</span></span>"#,
    );
    let target = harness.node("#target");
    let mut doc = harness.base_mut();
    doc.observe_visibility(target);
    doc.resolve_at_time_origin();

    let events = drain_visibility(&mut doc);
    assert_eq!(events.len(), 1);
    assert!(events[0].1.is_intersecting);
    assert_eq!(events[0].1.intersection_ratio, 1.0);
}

#[test]
fn hidden_and_removed_targets() {
    let mut harness = Harness::from_html(
        r#"<body><section id="parent" style="display:none">
            <div id="target" style="width:20px; height:20px"></div>
        </section></body>"#,
    );
    let target = harness.node("#target");
    let parent = harness.node("#parent");
    let style =
        markup5ever::QualName::new(None, markup5ever::ns!(), markup5ever::local_name!("style"));
    let mut doc = harness.base_mut();
    doc.observe_visibility(target);
    doc.resolve_at_time_origin();
    assert_eq!(
        drain_visibility(&mut doc),
        vec![(
            target,
            BlitzVisibleEvent {
                bounding_client_rect: BlitzRect::default(),
                intersection_rect: BlitzRect::default(),
                root_bounds: BlitzRect::default(),
                intersection_ratio: 0.0,
                is_intersecting: false,
                time_ms: 0.0,
            },
        )],
    );

    doc.mutate().remove_node(target);
    doc.resolve_at_time_origin();
    assert!(drain_visibility(&mut doc).is_empty());

    doc.mutate()
        .set_attribute(parent, style.clone(), "display:block");
    doc.mutate().append_children(parent, &[target]);
    doc.resolve_at_time_origin();
    let events = drain_visibility(&mut doc);
    assert_eq!(events.len(), 1);
    assert!(events[0].1.is_intersecting);

    doc.mutate()
        .set_attribute(parent, style.clone(), "display:none");
    doc.resolve_at_time_origin();
    doc.mutate().set_attribute(parent, style, "display:block");
    doc.resolve_at_time_origin();
    let transitions: Vec<_> = drain_visibility(&mut doc)
        .into_iter()
        .map(|(_, event)| event.is_intersecting)
        .collect();
    assert_eq!(transitions, [false, true]);

    doc.mutate().remove_and_drop_node(target);
    doc.resolve_at_time_origin();
    assert!(drain_visibility(&mut doc).is_empty());
}

fn dioxus_visibility_app() -> Element {
    let mut reports = use_signal(String::new);
    let mut parent_events = use_signal(|| 0);
    rsx! {
        style { "body {{ margin: 0; }}" }
        div {
            style: "height:800px",
            onvisible: move |_| parent_events += 1,
            div {
                style: "position:absolute; top:590px; width:100px; height:20px",
                onvisible: move |event| {
                    let entry = event.data();
                    let bounds = entry.get_bounding_client_rect().unwrap();
                    let clip = entry.get_intersection_rect().unwrap();
                    let root = entry.get_root_bounds().unwrap();
                    let ratio = entry.get_intersection_ratio().unwrap();
                    let intersecting = entry.is_intersecting().unwrap();
                    let time = entry.get_time().unwrap().duration_since(UNIX_EPOCH).unwrap();
                    reports.set(format!(
                        "{}:{}x{} / {}:{}x{} / {}x{} / {ratio} / {intersecting} / {}",
                        bounds.origin.y, bounds.size.width, bounds.size.height,
                        clip.origin.y, clip.size.width, clip.size.height,
                        root.size.width, root.size.height, time.as_millis(),
                    ));
                },
            }
        }
        div { id: "reported", "{reports}" }
        div { id: "parent-events", "{parent_events}" }
    }
}

#[test]
fn dioxus_onvisible_delivers_entry_data_without_bubbling() {
    let mut harness = Harness::from_component(dioxus_visibility_app);
    assert_eq!(
        harness.text_content("#reported"),
        "590:100x20 / 590:100x10 / 800x600 / 0.5 / true / 0"
    );
    harness.tick(0.125);
    harness.set_viewport_size(800, 500);
    assert_eq!(
        harness.text_content("#reported"),
        "590:100x20 / 0:0x0 / 800x500 / 0 / false / 125"
    );
    assert_eq!(harness.text_content("#parent-events"), "1");
}
