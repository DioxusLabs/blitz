use blitz_dom::node::TextInputData;
use blitz_test_harness::{Harness, HarnessOptions};
use keyboard_types::{Key, NamedKey};

const STYLE: &str = "<style>
  body { margin: 0 }
  input { display: block; width: 240px; height: 40px; padding: 0; border: 0; font: 20px monospace }
</style>";

fn harness(body: &str) -> Harness {
    Harness::from_html_with(
        &format!("{STYLE}{body}"),
        HarnessOptions {
            scale: 2.0,
            ..Default::default()
        },
    )
}

fn with_input<R>(harness: &Harness, selector: &str, f: impl FnOnce(&TextInputData) -> R) -> R {
    let doc = harness.base();
    let input = doc
        .get_node(harness.node(selector))
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap();
    f(input)
}

/// The value's line count and its horizontal extent in CSS pixels.
fn line_geometry(harness: &Harness, selector: &str) -> (usize, f32, f32) {
    with_input(harness, selector, |input| {
        let layout = input.editor.try_layout().unwrap();
        let line = layout.lines().next().unwrap();
        let start = line.metrics().offset / layout.scale();
        let width = line.metrics().advance / layout.scale();
        (layout.len(), start, start + width)
    })
}

fn caret_x(harness: &Harness, selector: &str) -> (f32, f32) {
    with_input(harness, selector, |input| {
        let caret = input.editor.cursor_geometry(1.5).unwrap();
        let scale = input.editor.get_scale();
        (caret.x0 as f32 / scale, caret.x1 as f32 / scale)
    })
}

fn value(harness: &Harness, selector: &str) -> String {
    with_input(harness, selector, |input| input.editor.text().to_string())
}

fn scroll_offset(harness: &Harness, selector: &str) -> f32 {
    with_input(harness, selector, |input| input.scroll_offset)
}

#[test]
fn single_line_input_aligns_value() {
    let harness = harness(
        r#"<input id="left" value="2026" style="text-align: left">
           <input id="center" value="2026" style="text-align: center">
           <input id="right" value="2026" style="text-align: right">
           <input id="end" value="2026" style="text-align: end">
           <input id="rtl" value="2026" dir="rtl">"#,
    );
    let (_, left_start, left_end) = line_geometry(&harness, "#left");
    let width = left_end - left_start;
    assert!(width > 0.0 && width < 240.0);
    assert!(left_start.abs() < 0.01, "left: {left_start}");

    let (_, center_start, _) = line_geometry(&harness, "#center");
    assert!(
        (center_start - (240.0 - width) / 2.0).abs() < 0.01,
        "center: {center_start}"
    );

    for selector in ["#right", "#end", "#rtl"] {
        let (_, start, end) = line_geometry(&harness, selector);
        assert!(
            (start - (240.0 - width)).abs() < 0.01,
            "{selector}: {start}"
        );
        assert!((end - 240.0).abs() < 0.01, "{selector}: {end}");
    }
}

#[test]
fn click_in_centered_input_places_caret_in_value() {
    let mut harness = harness(
        r#"<input id="left" value="2026" style="text-align: left">
           <input id="center" value="2026" style="text-align: center">
           <input id="right" value="2026" style="text-align: right">"#,
    );
    harness.click_at(120.0, 60.0);
    let (x0, x1) = caret_x(&harness, "#center");
    assert!(
        (x0 + x1) / 2.0 > 119.0 && (x0 + x1) / 2.0 < 121.0,
        "caret at {x0}..{x1}"
    );
    harness.type_text("X");
    assert_eq!(value(&harness, "#center"), "20X26");

    // Clicking left of right-aligned text puts the caret at its start.
    harness.click_at(10.0, 100.0);
    harness.type_text("X");
    assert_eq!(value(&harness, "#right"), "X2026");
}

#[test]
fn overflowing_value_stays_on_one_line() {
    let text = "the quick brown fox jumps over the lazy dog";
    let mut harness = harness(&format!(
        r#"<input id="center" value="{text}" style="text-align: center; white-space: normal">
           <input id="rtl" value="{text}" dir="rtl">"#
    ));

    // Overflowing text starts at the start edge and scrolls to follow the caret.
    let (lines, start, end) = line_geometry(&harness, "#center");
    assert_eq!(lines, 1);
    assert!(start.abs() < 0.01 && end > 240.0, "center: {start}..{end}");
    harness.click_at(230.0, 20.0);
    harness.press(Key::Named(NamedKey::End));
    let offset = scroll_offset(&harness, "#center");
    assert!(offset > 0.0);
    let (_, caret_end) = caret_x(&harness, "#center");
    assert!(caret_end - offset <= 240.0 + 0.5);
    harness.click_at(230.0, 20.0);
    let (caret_start, _) = caret_x(&harness, "#center");
    assert!((caret_start - offset - 230.0).abs() < 20.0);

    // An RTL input overflows to the left: the right edge of its value stays at the right edge of
    // the content box, and the left end scrolls into view. (The value is LTR text, so its logical
    // start is on the left.)
    let (lines, start, end) = line_geometry(&harness, "#rtl");
    assert_eq!(lines, 1);
    assert!(
        start < 0.0 && (end - 240.0).abs() < 0.01,
        "rtl: {start}..{end}"
    );
    harness.click_at(239.0, 60.0);
    assert!(scroll_offset(&harness, "#rtl").abs() < 1.0);
    harness.type_text("X");
    assert_eq!(value(&harness, "#rtl"), format!("{text}X"));
    harness.press(Key::Named(NamedKey::Home));
    let offset = scroll_offset(&harness, "#rtl");
    assert!(offset < 0.0);
    let (caret_start, _) = caret_x(&harness, "#rtl");
    assert!(
        caret_start >= offset - 0.5,
        "caret {caret_start} scroll {offset}"
    );
    harness.click_at(1.0, 60.0);
    harness.type_text("Y");
    assert_eq!(value(&harness, "#rtl"), format!("Y{text}X"));
}

#[test]
fn changing_text_align_realigns_value() {
    let mut harness = harness(r#"<input id="t" value="2026" style="text-align: left">"#);
    let (_, start, _) = line_geometry(&harness, "#t");
    assert_eq!(start, 0.0);

    let node = harness.node("#t");
    harness.base_mut().mutate().set_attribute(
        node,
        blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("style")),
        "text-align: right",
    );
    harness.pump();
    let (_, _, end) = line_geometry(&harness, "#t");
    assert!((end - 240.0).abs() < 0.01, "end {end}");
}
