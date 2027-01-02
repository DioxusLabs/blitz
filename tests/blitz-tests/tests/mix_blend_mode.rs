use anyrender::{Scene, recording::RenderCommand, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};

#[test]
fn transparent_stacking_context_isolates_blending_descendants() {
    let mut harness = Harness::from_html_with(
        r#"<body style="margin:0; background:red">
            <div id="parent" style="position:relative; z-index:0">
                <div>
                    <div id="child" style="width:20px; height:20px; background:blue;
                                           clip-path:inset(0); mix-blend-mode:multiply"></div>
                </div>
            </div>
        </body>"#,
        HarnessOptions {
            width: 20,
            height: 20,
            ..Default::default()
        },
    );
    let pixel = |harness: &mut Harness| {
        let rgba = render_to_buffer::<VelloCpuImageRenderer, _>(
            |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, 20, 20, 0, 0),
            20,
            20,
        );
        let i = (10 * 20 + 10) * 4;
        <[u8; 4]>::try_from(&rgba[i..i + 4]).unwrap()
    };
    let assert_no_compositing_layers = |harness: &mut Harness| {
        let mut scene = Scene::new();
        paint_scene(&mut scene, &mut harness.base_mut(), 1.0, 20, 20, 0, 0);
        assert!(
            !scene
                .commands
                .iter()
                .any(|command| matches!(command, RenderCommand::PushLayer(_)))
        );
    };
    let child = harness.node("#child");
    let parent = harness.node("#parent");

    assert_eq!(pixel(&mut harness), [0, 0, 255, 255]);

    // The clip-path keeps the child a stacking context even with normal blending.
    harness
        .base_mut()
        .mutate()
        .set_style_property(child, "mix-blend-mode", "normal");
    harness.pump();
    assert_no_compositing_layers(&mut harness);

    harness
        .base_mut()
        .mutate()
        .set_style_property(child, "mix-blend-mode", "multiply");
    harness.pump();
    assert_eq!(pixel(&mut harness), [0, 0, 255, 255]);

    harness
        .base_mut()
        .mutate()
        .set_style_property(child, "display", "none");
    harness.pump();
    assert_no_compositing_layers(&mut harness);

    harness
        .base_mut()
        .mutate()
        .remove_style_property(child, "display");
    harness.pump();
    assert_eq!(pixel(&mut harness), [0, 0, 255, 255]);

    harness
        .base_mut()
        .mutate()
        .set_style_property(parent, "z-index", "auto");
    harness.pump();
    assert_eq!(pixel(&mut harness), [0, 0, 0, 255]);
}
