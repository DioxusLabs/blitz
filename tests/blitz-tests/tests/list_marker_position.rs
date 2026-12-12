use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};

const WIDTH: usize = 320;
const HEIGHT: usize = 80;

fn render(html: &str) -> Vec<u8> {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(
                WIDTH as u32,
                HEIGHT as u32,
                1.0,
                ColorScheme::Light,
            )),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, WIDTH as u32, HEIGHT as u32, 0, 0),
        WIDTH as u32,
        HEIGHT as u32,
    )
}

fn ink_bands(buffer: &[u8], columns: std::ops::Range<usize>) -> usize {
    let mut previous_row_has_ink = false;
    let mut bands = 0;
    for row in buffer.chunks_exact(WIDTH * 4) {
        let row_has_ink = row[columns.start * 4..columns.end * 4]
            .chunks_exact(4)
            .any(|pixel| pixel[0] < 128 && pixel[3] > 128);
        bands += usize::from(row_has_ink && !previous_row_has_ink);
        previous_row_has_ink = row_has_ink;
    }
    bands
}

#[test]
fn rtl_list_attribute_puts_both_bullets_in_right_padding() {
    let buffer = render(
        r#"<!DOCTYPE html>
<body style="margin:0;font:16px sans-serif">
<ul dir="rtl" style="margin:0;padding-right:40px;padding-left:0">
  <li>عنصر القائمة الأول</li>
  <li>עוד פריט ברשימה</li>
</ul>
"#,
    );
    assert_eq!(ink_bands(&buffer, WIDTH - 36..WIDTH), 2);
}

#[test]
fn css_direction_places_numbered_marker_outside_the_item_border_box() {
    for (direction, expected, opposite) in [
        ("ltr", 0..40, WIDTH - 40..WIDTH),
        ("rtl", WIDTH - 40..WIDTH, 0..40),
    ] {
        let buffer = render(&format!(
            r#"<!DOCTYPE html>
<body style="margin:0;font:16px sans-serif">
<ol style="margin:0;padding:0 40px">
  <li style="direction:{direction};border:solid transparent;border-width:0 12px 0 8px;padding:0 20px 0 10px">
    <span style="color:transparent">item</span>
  </li>
</ol>
"#,
        ));
        assert!(ink_bands(&buffer, expected) > 0, "{direction}");
        assert_eq!(ink_bands(&buffer, opposite), 0, "{direction}");
        assert_eq!(ink_bands(&buffer, 40..WIDTH - 40), 0, "{direction}");
    }
}
