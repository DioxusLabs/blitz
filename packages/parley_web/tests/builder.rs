//! `InlineBuilder` driving Parley the way a document engine would.

use parley::{
    FontContext, InlineBox, Layout, LayoutContext, StyleProperty, TextStyle, TextWrapMode,
    WhiteSpaceCollapse,
};
use parley_web::{
    CaseTransform, InlineBuilder, TextCase, TextOffsetMap, TextTransform, TextTransformer,
};

fn build(
    root_transform: CaseTransform,
    f: impl FnOnce(&mut InlineBuilder<'_, (), u32>),
) -> (String, Layout<()>, TextOffsetMap<u32>) {
    let mut font_cx = FontContext::new();
    let mut layout_cx = LayoutContext::new();
    let mut transformer = TextTransformer::default();
    let runs = layout_cx.style_run_builder(&mut font_cx, 1.0, true);
    let mut builder = InlineBuilder::new(
        runs,
        &mut transformer,
        normal(),
        root_transform,
        String::new(),
    );
    f(&mut builder);
    let mut layout = Layout::new();
    let (text, map) = builder.build_into(&mut layout);
    (text, layout, map)
}

/// `white-space-collapse: collapse` (Parley's default preserves white space).
fn normal() -> TextStyle<'static, 'static, ()> {
    TextStyle {
        white_space_collapse: WhiteSpaceCollapse::Collapse,
        ..TextStyle::default()
    }
}

fn wrap_mode(wrap: TextWrapMode) -> TextStyle<'static, 'static, ()> {
    TextStyle {
        text_wrap_mode: wrap,
        ..normal()
    }
}

fn inline_box(id: u64) -> InlineBox {
    InlineBox {
        id,
        index: 0,
        width: 1.0,
        height: 1.0,
        baseline: None,
        vertical_align: Default::default(),
    }
}

#[test]
fn white_space_collapses_across_spans() {
    // `a <b> b </b> c`
    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_text(1, "a ");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_text(2, " b ");
        b.pop_span();
        b.push_text(3, " c ");
    });
    assert_eq!(text, "a b c");
    assert_eq!(map.layout_offset(2, 1), Some(2));
    assert_eq!(map.layout_offset(3, 1), Some(4));
}

#[test]
fn wrappable_space_after_nowrap_span() {
    // `<nobr>a<i> </i>b<i> </i>c</nobr>` with `i { white-space: normal }`: each kept space
    // starts in the `nobr` but wraps.
    let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(2, " ");
        b.pop_span();
        b.push_text(3, "b ");
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(4, " ");
        b.pop_span();
        b.push_text(5, "c");
        b.pop_span();
    });
    assert_eq!(text, "a b c");
    // Root, `nobr`, two `i`s, and one wrappable copy of `nobr` shared by both spaces.
    assert_eq!(layout.styles().len(), 5);
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 3);
}

#[test]
fn pending_space_outlives_its_span() {
    // `<nobr>a </nobr>b`: the space is kept with the `nobr`'s style, so no line break.
    let (text, mut layout, map) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.pop_span();
        b.push_text(2, "b");
    });
    assert_eq!(text, "a b");
    assert_eq!(map.layout_offset(2, 0), Some(2));
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 1);
}

#[test]
fn pending_space_keeps_its_span_after_a_sibling_opens() {
    // `<nobr>a </nobr><i>b</i>`: the space keeps the `nobr`'s style, not the `i`'s.
    let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.pop_span();
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(2, "b");
        b.pop_span();
    });
    assert_eq!(text, "a b");
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 1);
}

#[test]
fn modified_span_white_space() {
    // `display: contents` with `white-space: pre` on its own text only.
    let (text, _, _) = build(CaseTransform::NONE, |b| {
        b.push_modified_span(
            [StyleProperty::WhiteSpaceCollapse(
                WhiteSpaceCollapse::Preserve,
            )],
            CaseTransform::NONE,
        );
        b.push_text(1, "a  b");
        b.pop_span();
        b.push_text(2, "  c");
    });
    assert_eq!(text, "a  b c");
}

#[test]
fn capitalize_restarts_after_inline_boxes() {
    let capitalize = CaseTransform::new(
        TextTransform {
            case: TextCase::Capitalize,
            ..TextTransform::NONE
        },
        WhiteSpaceCollapse::Collapse,
        "",
    );
    let (text, layout, map) = build(capitalize, |b| {
        b.push_text(1, "ab");
        let index = b.push_inline_box(2, inline_box(2));
        assert_eq!(index, 2);
        b.push_text(3, "cd");
    });
    assert_eq!(text, "Ab\u{FFFC}Cd");
    assert_eq!(map.layout_range(2), Some(2..5));
    assert_eq!(layout.inline_boxes().len(), 1);
}
