//! Atomic inline-level boxes (e.g. `display: inline-flex`) laid out as inline
//! boxes within an inline formatting context must retain the scrollable
//! overflow rect computed by their own layout algorithm, so that `scrollWidth`
//! / `scrollHeight` report their overflowing content.

use blitz_dom::{DocumentConfig, ScrollBehavior};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

#[test]
fn inline_flex_scroller_reports_overflowing_items() {
    let html = r#"<html><body style="margin:0">
<style>
.container { width: 100px; height: 100px; overflow: scroll; border: solid 3px; padding: 10px; gap: 10px; align-items: start; }
.item { min-width: 110px; min-height: 110px; }
</style>
<div id="inline" class="container" style="display: inline-flex"><div class="item"></div><div class="item"></div><div class="item"></div></div>
<div id="block" class="container" style="display: flex"><div class="item"></div><div class="item"></div><div class="item"></div></div>
    </body></html>"#;

    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let scroll_size = |sel: &str| {
        let id = doc.query_selector(sel).unwrap().expect(sel);
        let node = doc.get_node(id).unwrap();
        (node.scroll_width(), node.scroll_height())
    };

    // 3 * 110px items + 2 * 10px gaps + 2 * 10px padding
    assert_eq!(scroll_size("#block"), (370.0, 130.0));
    assert_eq!(scroll_size("#inline"), scroll_size("#block"));
}

fn reverse_scroll_doc(style: &str, items: &str) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        &format!(
            r#"<html><body style="margin:0">
            <div id="scroller" style="display:flex;width:100px;height:100px;overflow:auto;{style}">{items}</div>
            </body></html>"#
        ),
        DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

#[test]
fn non_scroll_containers_measure_overflow_from_the_cssom_origin() {
    for overflow in ["visible", "clip"] {
        for (style, expected) in [
            ("display:flow-root;direction:rtl", (204.0, 201.0)),
            ("display:grid;direction:rtl", (204.0, 201.0)),
            ("display:flex;direction:rtl", (184.0, 201.0)),
            (
                "display:flex;direction:rtl;flex-direction:row-reverse",
                (196.0, 201.0),
            ),
            ("display:flow-root;direction:ltr", (216.0, 201.0)),
        ] {
            let doc = reverse_scroll_doc(
                &format!(
                    "{style};width:80px;height:80px;overflow:{overflow};padding:1px 4px 8px 16px;border-style:solid;border-width:1px 50px 40px 4px"
                ),
                r#"<div style="margin:-100px;width:300px;height:300px"></div>"#,
            );
            let id = doc.query_selector("#scroller").unwrap().unwrap();
            let node = doc.get_node(id).unwrap();
            assert_eq!(
                (node.scroll_width(), node.scroll_height()),
                expected,
                "{style} {overflow}"
            );
            assert_eq!(
                node.final_layout().scrollable_overflow_rect.is_reversed(),
                taffy::Point { x: false, y: false }
            );
        }
    }
    let doc = reverse_scroll_doc("display:flow-root;direction:rtl;overflow:visible", "");
    let id = doc.query_selector("#scroller").unwrap().unwrap();
    assert_eq!(doc.get_node(id).unwrap().scroll_width(), 100.0);
}

#[test]
fn reversed_flex_origins_scroll_to_negative_offsets_and_hit_the_painted_child() {
    for (style, horizontal) in [
        ("flex-wrap:wrap-reverse", false),
        ("flex-direction:column-reverse", false),
        ("flex-direction:row-reverse", true),
        ("direction:rtl", true),
        ("flex-direction:column;flex-wrap:wrap-reverse", true),
    ] {
        let items = if style.contains("wrap") {
            r#"<div id="first" style="flex:none;width:100px;height:100px"></div><div id="last" style="flex:none;width:100px;height:100px"></div>"#
        } else if horizontal {
            r#"<div id="first" style="flex:none;width:200px;height:100px"></div>"#
        } else {
            r#"<div id="first" style="flex:none;width:100px;height:200px"></div>"#
        };
        let mut doc = reverse_scroll_doc(style, items);
        let id = doc.query_selector("#scroller").unwrap().unwrap();
        let node = doc.get_node(id).unwrap();
        assert_eq!(
            (node.scroll_offset().x, node.scroll_offset().y),
            (0.0, 0.0),
            "{style}"
        );
        assert_eq!(
            if horizontal {
                node.scroll_width()
            } else {
                node.scroll_height()
            },
            200.0,
            "{style}"
        );
        doc.scroll_by(id, -1000.0, -1000.0, ScrollBehavior::Instant);
        let node = doc.get_node(id).unwrap();
        assert_eq!(
            if horizontal {
                node.scroll_offset().x
            } else {
                node.scroll_offset().y
            },
            -100.0,
            "{style}"
        );
        let expected = doc
            .query_selector(if style.contains("wrap") {
                "#last"
            } else {
                "#first"
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            doc.element_from_point(50.0, 50.0),
            Some(expected),
            "{style}"
        );
        doc.scroll_by(id, 1000.0, 1000.0, ScrollBehavior::Instant);
        let node = doc.get_node(id).unwrap();
        assert_eq!(
            (node.scroll_offset().x, node.scroll_offset().y),
            (0.0, 0.0),
            "{style}"
        );
    }
}

#[test]
fn normal_origin_negative_overflow_stays_unreachable() {
    let mut doc = reverse_scroll_doc(
        "align-items:flex-end",
        r#"<div style="flex:none;width:100px;height:200px"></div>"#,
    );
    let id = doc.query_selector("#scroller").unwrap().unwrap();
    assert_eq!(doc.get_node(id).unwrap().scroll_height(), 100.0);
    doc.scroll_by(id, 0.0, -1000.0, ScrollBehavior::Instant);
    assert_eq!(doc.get_node(id).unwrap().scroll_offset().y, 0.0);
}

#[test]
fn empty_reversed_scroller_and_clipped_overflow_cannot_scroll() {
    for (style, items) in [
        ("flex-wrap:wrap-reverse", ""),
        (
            "flex-direction:column-reverse;overflow:clip",
            r#"<div style="flex:none;height:200px;width:100px"></div>"#,
        ),
    ] {
        let mut doc = reverse_scroll_doc(style, items);
        let id = doc.query_selector("#scroller").unwrap().unwrap();
        doc.scroll_by(id, -1000.0, -1000.0, ScrollBehavior::Instant);
        let node = doc.get_node(id).unwrap();
        assert_eq!((node.scroll_offset().x, node.scroll_offset().y), (0.0, 0.0));
    }
}

#[test]
fn negative_margins_do_not_extend_normal_origin_scroll_dimensions() {
    let doc = reverse_scroll_doc(
        "flex-direction:column;height:auto;padding:10px 20px;overflow:visible",
        &r#"<div style="flex:none;width:20px;height:20px;margin:-5px -7px"></div>"#.repeat(4),
    );
    let id = doc.query_selector("#scroller").unwrap().unwrap();
    let node = doc.get_node(id).unwrap();
    assert_eq!(node.client_height(), 60.0);
    assert_eq!(node.scroll_width(), node.client_width());
    assert_eq!(node.scroll_height(), node.client_height());
}

#[test]
fn rtl_negative_margin_scroll_width_comes_from_taffy() {
    let doc = reverse_scroll_doc(
        "display:flow-root;direction:rtl;width:80px;height:80px;overflow:hidden;padding:1px 4px 8px 16px;border-style:solid;border-width:1px 50px 40px 4px",
        r#"<div style="margin:-100px;width:300px;height:300px"></div>"#,
    );
    let id = doc.query_selector("#scroller").unwrap().unwrap();
    let node = doc.get_node(id).unwrap();
    let layout = node.final_layout();
    assert_eq!(
        node.client_width() + layout.scroll_width(),
        204.0,
        "Taffy output: {:?}; Blitz scrollWidth: {}",
        layout,
        node.scroll_width(),
    );
}
