use parley::{
    FontContext, InlineBox, Layout, LayoutContext, PositionedLayoutItem, TextStyle, TextWrapMode,
};
use parley_web::{Marker, TextOverflowLayout, overflowing_lines, resolve};

fn layout(
    fonts: &mut FontContext,
    text: &str,
    inline_box: Option<InlineBox>,
    width: f32,
) -> Layout<()> {
    let mut context = LayoutContext::new();
    let style = TextStyle {
        text_wrap_mode: TextWrapMode::NoWrap,
        ..TextStyle::default()
    };
    let mut builder = context.tree_builder(fonts, 1.0, false, &style);
    if let Some(inline_box) = inline_box {
        let (before, after) = text.split_at(inline_box.index);
        builder.push_text(before);
        builder.push_inline_box(inline_box);
        builder.push_text(after);
    } else {
        builder.push_text(text);
    }
    let (mut layout, _) = builder.build();
    layout.break_all_lines(Some(width));
    layout
}

fn overflow(
    fonts: &mut FontContext,
    layout: &Layout<()>,
    max_width: f32,
) -> TextOverflowLayout<()> {
    let marker = Marker::shape(
        fonts,
        &mut LayoutContext::new(),
        &TextStyle::default(),
        1.0,
        false,
        "…",
    )
    .unwrap();
    TextOverflowLayout {
        max_width,
        is_rtl: layout.is_rtl(),
        marker,
        lines: overflowing_lines(layout, max_width),
    }
}

#[test]
fn lines_that_fit_do_not_overflow() {
    let mut fonts = FontContext::new();
    assert!(overflowing_lines(&layout(&mut fonts, "hello", None, 200.0), 200.0).is_empty());
    assert!(overflowing_lines(&Layout::<()>::new(), 200.0).is_empty());
}

#[test]
fn ltr_cut_moves_with_scroll_until_the_end_is_visible() {
    let mut fonts = FontContext::new();
    let width = 65.0;
    let layout = layout(&mut fonts, &"abcd".repeat(12), None, width);
    let overflow = overflow(&mut fonts, &layout, width);
    assert_eq!(overflow.lines.len(), 1);
    assert!(overflow.line(1).is_none());
    let truncated = overflow.line(0).unwrap();
    assert!(truncated.end > width);
    let line = layout.get(0).unwrap();
    assert_eq!(truncated.baseline, line.metrics().baseline);

    let cut = overflow.resolve(&layout, truncated, &line, 0.0).unwrap();
    assert!(!cut.is_rtl);
    assert_eq!(cut.marker_x, cut.cut_x);
    assert!(cut.cut_x > 0.0 && cut.cut_x + overflow.marker.advance <= width);
    assert!(!cut.hides(0.0, cut.cut_x));
    assert!(cut.hides(0.0, width));
    assert_eq!(cut.clamp(0.0, width), Some((0.0, cut.cut_x)));
    assert_eq!(cut.clamp(cut.cut_x, width), None);

    let scroll_x = truncated.end - 2.0 * width;
    let scrolled = resolve(&overflow, &layout, truncated, &line, scroll_x).unwrap();
    assert!(scrolled.cut_x > cut.cut_x);
    assert!(scrolled.cut_x + overflow.marker.advance <= scroll_x + width);
    assert_eq!(
        overflow.resolve(&layout, truncated, &line, truncated.end + 1.0),
        None,
    );
}

#[test]
fn rtl_cut_is_on_the_left() {
    let mut fonts = FontContext::new();
    let width = 65.0;
    let layout = layout(&mut fonts, &"אבגד".repeat(12), None, width);
    let overflow = overflow(&mut fonts, &layout, width);
    assert_eq!(overflow.lines.len(), 1);
    let truncated = overflow.line(0).unwrap();
    assert!(truncated.end < 0.0);
    let line = layout.get(0).unwrap();

    let cut = overflow.resolve(&layout, truncated, &line, 0.0).unwrap();
    assert!(cut.is_rtl);
    assert_eq!(cut.marker_x, cut.cut_x - overflow.marker.advance);
    assert!(cut.marker_x >= 0.0 && cut.cut_x < width);
    assert!(!cut.hides(cut.cut_x, width));
    assert!(cut.hides(0.0, width));
    assert_eq!(cut.clamp(0.0, width), Some((cut.cut_x, width)));
    assert_eq!(cut.clamp(0.0, cut.cut_x), None);
    assert_eq!(
        overflow.resolve(&layout, truncated, &line, truncated.end),
        None,
    );
}

#[test]
fn first_atom_is_kept_when_there_is_no_room_for_the_marker() {
    let mut fonts = FontContext::new();
    let width = 1.0;
    let layout = layout(&mut fonts, "abcd", None, width);
    let line = layout.get(0).unwrap();
    let first = line.runs().next().unwrap().clusters().next().unwrap();
    let overflow = overflow(&mut fonts, &layout, width);
    let cut = overflow
        .resolve(&layout, overflow.line(0).unwrap(), &line, 0.0)
        .unwrap();
    assert_eq!(cut.cut_x, first.advance());
    assert!(cut.cut_x + overflow.marker.advance > width);
    assert!(!cut.hides(0.0, first.advance()));
}

#[test]
fn cut_does_not_split_an_inline_box() {
    let mut fonts = FontContext::new();
    let width = 65.0;
    let layout = layout(
        &mut fonts,
        "abcd",
        Some(InlineBox {
            id: 1,
            index: 1,
            width: 80.0,
            height: 10.0,
            baseline: None,
            vertical_align: Default::default(),
        }),
        width,
    );
    let line = layout.get(0).unwrap();
    let inline_box = line
        .items()
        .find_map(|item| match item {
            PositionedLayoutItem::InlineBox(inline_box) => Some(inline_box),
            _ => None,
        })
        .unwrap();
    let overflow = overflow(&mut fonts, &layout, width);
    let cut = overflow
        .resolve(&layout, overflow.line(0).unwrap(), &line, 0.0)
        .unwrap();
    assert!(inline_box.x > 0.0 && inline_box.x < width);
    assert_eq!(cut.cut_x, inline_box.x);
    assert!(cut.hides(inline_box.x, inline_box.x + inline_box.width));
    assert_eq!(
        cut.clamp(inline_box.x, inline_box.x + inline_box.width),
        None
    );
}

#[test]
fn shapes_ellipsis_and_custom_markers() {
    let mut fonts = FontContext::new();
    let mut context = LayoutContext::new();
    let style = TextStyle {
        brush: String::from("marker"),
        ..TextStyle::default()
    };
    let mut shape = |text| Marker::shape(&mut fonts, &mut context, &style, 1.0, true, text);
    let ellipsis = shape("…").unwrap();
    let custom = shape("[more]").unwrap();
    assert_eq!(ellipsis.brush, style.brush);
    assert_eq!(custom.brush, style.brush);
    assert!(ellipsis.advance > 0.0 && custom.advance > 0.0);
    assert_eq!(
        ellipsis
            .runs
            .iter()
            .map(|run| run.glyphs.len())
            .sum::<usize>(),
        1
    );
    assert!(
        custom
            .runs
            .iter()
            .map(|run| run.glyphs.len())
            .sum::<usize>()
            > 1
    );
    assert!(shape("").is_none());
    assert!(Marker::from_layout(&Layout::new(), ()).is_none());
}
