//! White space collapsing, `text-transform` and the offset map, driven through
//! `InlineBuilder` the way a document engine would.

use parley::{
    CollapsedSpace, FloatedBox, FontContext, InlineBox, Layout, LayoutContext, TextStyle,
    TextWrapMode, WhiteSpaceCollapse,
};
use parley_web::{
    Affinity, CaseTransform, InlineBuilder, InlineBuilderScratch, TextCase, TextOffsetMap,
    TextTransform,
};
use std::range::Range;

/// The computed styles of a text node that the collapser and transformer read.
#[derive(Clone, Copy)]
struct Style {
    collapse: WhiteSpaceCollapse,
    wrap: TextWrapMode,
    transform: TextTransform,
    lang: &'static str,
}

const NORMAL: Style = Style {
    collapse: WhiteSpaceCollapse::Collapse,
    wrap: TextWrapMode::Wrap,
    transform: TextTransform::NONE,
    lang: "",
};

const fn transformed(transform: TextTransform) -> Style {
    Style {
        transform,
        ..NORMAL
    }
}

const fn white_space(collapse: WhiteSpaceCollapse, wrap: TextWrapMode) -> Style {
    Style {
        collapse,
        wrap,
        ..NORMAL
    }
}

const fn case(case: TextCase) -> TextTransform {
    TextTransform {
        case,
        ..TextTransform::NONE
    }
}

const FULL_WIDTH: TextTransform = TextTransform {
    full_width: true,
    ..TextTransform::NONE
};

#[derive(Clone, Copy, PartialEq)]
enum BoxKind {
    InFlow,
    Floated,
}

/// An inline formatting context's content, in tree order.
enum Item {
    Text(u64, &'static str, Style),
    InlineBox(u64, BoxKind),
    LineBreak(u64),
}

struct Laid {
    text: String,
    layout: Layout<()>,
    map: TextOffsetMap,
}

impl Laid {
    /// The layout offset of every byte offset of text node `node`.
    fn layout_offsets(&self, node: u64, len: usize) -> Vec<usize> {
        (0..=len)
            .map(|source| self.map.layout_offset(node, source).unwrap())
            .collect()
    }
}

/// Builds `items` and breaks its lines at `width`.
fn lay_out(items: &[Item], width: Option<f32>) -> Laid {
    let mut font_cx = FontContext::new();
    let mut layout_cx = LayoutContext::new();
    let mut scratch = InlineBuilderScratch::default();
    let runs = layout_cx.style_run_builder(&mut font_cx, 1.0, true);
    let root_style = TextStyle {
        white_space_collapse: WhiteSpaceCollapse::Collapse,
        ..TextStyle::default()
    };
    let mut builder = InlineBuilder::new(
        runs,
        &mut scratch,
        root_style,
        CaseTransform::NONE,
        String::new(),
    );
    for item in items {
        match *item {
            Item::Text(node, source, style) => {
                let text_style = TextStyle {
                    white_space_collapse: style.collapse,
                    text_wrap_mode: style.wrap,
                    collapsed_space: if style.transform.full_width {
                        CollapsedSpace::IdeographicSpace
                    } else {
                        CollapsedSpace::Space
                    },
                    ..TextStyle::default()
                };
                let transform = CaseTransform::new(style.transform, style.collapse, style.lang);
                builder.push_span(text_style, transform);
                builder.push_text(node, source);
                builder.pop_span();
            }
            Item::InlineBox(node, BoxKind::InFlow) => {
                builder.push_inline_box(
                    node,
                    InlineBox {
                        id: node,
                        index: 0,
                        width: 1.0,
                        height: 1.0,
                        baseline: None,
                        vertical_align: Default::default(),
                    },
                );
            }
            Item::InlineBox(node, BoxKind::Floated) => {
                builder.push_floated_box(node, FloatedBox { id: node, index: 0 });
            }
            Item::LineBreak(node) => builder.push_line_break(node),
        }
    }
    let mut layout = Layout::new();
    let (text, map) = builder.build_into(&mut layout);
    layout.break_all_lines(width);
    Laid { text, layout, map }
}

#[test]
fn maps_full_width_node_ids() {
    let node = u64::MAX;
    let laid = lay_out(&[Item::Text(node, "x", NORMAL)], None);
    assert_eq!(laid.map.layout_offset(node, 0), Some(0));
    assert_eq!(
        laid.map.source_position(0, Affinity::Downstream),
        Some((node, 0))
    );
    assert_eq!(laid.map.layout_offset(u64::from(u32::MAX), 0), None);

    let empty = lay_out(&[], None);
    assert_eq!(empty.map.source_position(0, Affinity::Downstream), None);
}

use Item::{InlineBox as Box, LineBreak, Text};

#[test]
fn collapsed_white_space_across_nodes() {
    // `  a  <b> b </b>  c  `
    let laid = lay_out(
        &[
            Text(1, "  a  ", NORMAL),
            Text(2, " b ", NORMAL),
            Text(3, "  c  ", NORMAL),
        ],
        None,
    );
    assert_eq!(laid.text, "a b c");
    // "  a  " -> "a ": the leading run is removed, the trailing one kept.
    assert_eq!(laid.layout_offsets(1, 5), [0, 0, 0, 1, 2, 2]);
    // " b " -> "b": the leading space collapses into the pending one before it.
    assert_eq!(laid.layout_offsets(2, 3), [2, 2, 3, 4]);
    assert_eq!(laid.layout_offsets(3, 5), [4, 4, 4, 5, 5, 5]);
    let map = &laid.map;
    assert_eq!(map.source_position(2, Affinity::Upstream), Some((1, 4)));
    assert_eq!(map.source_position(2, Affinity::Downstream), Some((2, 1)));
    assert_eq!(map.source_position(1, Affinity::Downstream), Some((1, 3)));
    assert_eq!(map.source_position(5, Affinity::Upstream), Some((3, 3)));
    assert_eq!(map.source_position(5, Affinity::Downstream), Some((3, 5)));
}

#[test]
fn text_transforms_that_change_length() {
    let laid = lay_out(
        &[Text(1, "aßb", transformed(case(TextCase::Uppercase)))],
        None,
    );
    assert_eq!(laid.text, "ASSB");
    // `ß` is two bytes in both texts, but one character becomes two.
    assert_eq!(laid.layout_offsets(1, 4), [0, 1, 3, 3, 4]);
    assert_eq!(
        laid.map.source_position(2, Affinity::Upstream),
        Some((1, 1))
    );
    assert_eq!(
        laid.map.source_position(2, Affinity::Downstream),
        Some((1, 3))
    );
}

#[test]
fn composed_text_transforms() {
    let uppercase_full_width = TextTransform {
        full_width: true,
        ..case(TextCase::Uppercase)
    };
    let laid = lay_out(&[Text(1, "aßb", transformed(uppercase_full_width))], None);
    assert_eq!(laid.text, "ＡＳＳＢ");
    assert_eq!(laid.layout_offsets(1, 4), [0, 3, 9, 9, 12]);
}

#[cfg(feature = "text-transform-icu")]
#[test]
fn language_sensitive_text_transforms() {
    // Greek uppercasing removes the accent and `ß` expands, so the character count is unchanged.
    let greek = Style {
        lang: "el",
        ..transformed(case(TextCase::Uppercase))
    };
    let laid = lay_out(&[Text(1, "α\u{301}ßb", greek)], None);
    assert_eq!(laid.text, "ΑSSB");
    assert_eq!(laid.layout_offsets(1, 7), [0, 1, 2, 2, 2, 4, 4, 5]);
}

#[cfg(feature = "text-transform-icu")]
#[test]
fn maps_contextual_greek_uppercase_marks() {
    let greek = Style {
        lang: "el",
        ..transformed(case(TextCase::Uppercase))
    };
    let laid = lay_out(&[Text(1, "η\u{301}β η\u{301} α\u{301}ιβ", greek)], None);
    assert_eq!(laid.text, "ΗΒ Η\u{301} ΑΙ\u{308}Β");
    assert_eq!(
        laid.layout_offsets(1, 20),
        [
            0, 1, 2, 2, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 12, 12, 16, 16, 17, 18
        ],
    );
}

#[cfg(feature = "text-transform-icu")]
#[test]
fn maps_the_deleted_combining_mark() {
    for (lang, casing, source, text, offsets) in [
        (
            "lt",
            TextCase::Uppercase,
            "i\u{307}\u{301}b",
            "I\u{301}B",
            [0, 1, 1, 1, 2, 3, 4],
        ),
        (
            "tr",
            TextCase::Lowercase,
            "I\u{307}\u{323}B",
            "i\u{323}b",
            [0, 1, 1, 1, 2, 3, 4],
        ),
        (
            "tr",
            TextCase::Lowercase,
            "I\u{323}\u{307}B",
            "i\u{323}b",
            [0, 1, 2, 3, 3, 3, 4],
        ),
        (
            "lt",
            TextCase::Uppercase,
            "i\u{307}\u{307}b",
            "I\u{307}B",
            [0, 1, 1, 1, 2, 3, 4],
        ),
    ] {
        let style = Style {
            lang,
            ..transformed(case(casing))
        };
        let laid = lay_out(&[Text(1, source, style)], None);
        assert_eq!(laid.text, text, "{source:?}");
        assert_eq!(laid.layout_offsets(1, source.len()), offsets, "{source:?}");
    }
}

#[test]
fn full_width_collapses_to_ideographic_space() {
    let laid = lay_out(&[Text(1, "a  b", transformed(FULL_WIDTH))], None);
    assert_eq!(laid.text, "ａ\u{3000}ｂ");
    assert_eq!(laid.layout_offsets(1, 4), [0, 3, 6, 6, 9]);
}

#[test]
fn breaks_and_inline_boxes() {
    // `a \n b<img> <float> c<br>d` under `white-space: pre-line`.
    let pre_line = white_space(WhiteSpaceCollapse::PreserveBreaks, TextWrapMode::Wrap);
    let laid = lay_out(
        &[
            Text(1, "a \n b", pre_line),
            Box(2, BoxKind::InFlow),
            Text(3, " ", pre_line),
            Box(4, BoxKind::Floated),
            Text(5, " c", pre_line),
            LineBreak(6),
            Text(7, "d", pre_line),
        ],
        None,
    );
    // Spaces around the preserved break are removed, and the float doesn't end the run.
    assert_eq!(laid.text, "a\nb\u{FFFC} c\nd");
    assert_eq!(laid.layout_offsets(1, 5), [0, 1, 1, 2, 2, 3]);
    // " c" -> "c": its space collapsed into the one before the float.
    assert_eq!(laid.layout_offsets(5, 2), [7, 7, 8]);
    assert_eq!(laid.map.layout_range(6), Some(Range::from(8..9)));
}

#[test]
fn out_of_flow_boxes_follow_pending_space() {
    // The map keeps document order, so the float comes after the space before it. Parley
    // anchors it before that space.
    let laid = lay_out(
        &[
            Text(1, "a ", NORMAL),
            Box(2, BoxKind::Floated),
            Text(3, "b", NORMAL),
        ],
        None,
    );
    assert_eq!(laid.text, "a b");
    assert_eq!(laid.map.layout_range(2), Some(Range::from(2..2)));
    let anchor = laid
        .layout
        .floated_boxes()
        .find(|floated_box| floated_box.id == 2)
        .unwrap()
        .index;
    assert_eq!(anchor, 1);
}
