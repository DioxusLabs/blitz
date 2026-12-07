use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;

fn render_circle(size: &str) -> Vec<u8> {
    let html = format!(
        "<!doctype html><body style='margin:0'><div style='width:320px;height:80px;background:radial-gradient(circle {size} at 5px 40px,black,white)'></div>"
    );
    let mut harness = Harness::from_html(&html);
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, harness.doc.as_mut(), 1.0, 320, 80, 0, 0),
        320,
        80,
    )
}

#[test]
fn off_center_circle_reaches_the_selected_corner() {
    for (extent, dx) in [("closest-corner", 5.0_f64), ("farthest-corner", 315.0)] {
        let reference = render_circle(&format!("{}px", dx.hypot(40.0)));
        let actual = render_circle(extent);
        let center = (40 * 320 + 5) * 4;
        assert!(reference[center] < reference[(320 * 80 - 1) * 4]);
        assert!(
            actual
                .iter()
                .zip(&reference)
                .all(|(a, b)| a.abs_diff(*b) <= 1),
            "{extent} should match an explicit radius equal to the corner distance"
        );
    }
}
