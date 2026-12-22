use std::cell::RefCell;
use std::ops::Range;

use anyrender::{Scene, recording::RenderCommand, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{NodeId, node::TextInputData};
use blitz_paint::{
    TextFragment, TextInputLayout, TextInputs, paint_scene, paint_scene_with_text_inputs,
};
use blitz_test_harness::{Harness, HarnessOptions};
use keyboard_types::{Key, Modifiers, NamedKey};

fn field(text: &str, scale: f32) -> Harness {
    Harness::from_html_with(
        &format!(
            r#"<body style="margin:0"><textarea style="width:120px;height:52px;
            font:16px/24px monospace; color:blue; caret-color:red">{text}</textarea>"#
        ),
        HarnessOptions {
            scale,
            ..Default::default()
        },
    )
}

fn pixels(harness: &mut Harness, inputs: Option<&dyn TextInputs>) -> Vec<u8> {
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| {
            paint_scene_with_text_inputs(
                scene,
                &mut harness.base_mut(),
                1.25,
                360,
                160,
                0,
                0,
                inputs,
            )
        },
        360,
        160,
    )
}

// Reuse the first line of a cached layout twice, deep in a scrolled document.
// The cursor/selection belongs to the second copy only.
struct Fragments<'a>(&'a TextInputData);

impl TextInputs for Fragments<'_> {
    fn get(&self, _: NodeId) -> Option<&dyn TextInputLayout> {
        Some(self)
    }
}

impl TextInputLayout for Fragments<'_> {
    fn scroll_y(&self) -> f64 {
        4096.0
    }

    fn visit(&self, visible: Range<f64>, emit: &mut dyn FnMut(TextFragment<'_>)) {
        let editor = &self.0.editor;
        let layout = editor.try_layout().unwrap();
        let height = layout.get(1).unwrap().metrics().block_min_coord as f64;
        assert!(visible.contains(&self.scroll_y()) && !visible.contains(&0.0));
        for i in 0..2 {
            emit(TextFragment {
                layout,
                lines: 0..1,
                y: self.scroll_y() + i as f64 * height,
                selection: (i == 1).then(|| editor.display_selection()),
                caret: if i == 1 {
                    editor.cursor_geometry(1.5)
                } else {
                    None
                },
            });
        }
    }
}

#[test]
fn borrowed_fragments_match_the_builtin_editor() {
    for scale in [1.0, 2.0] {
        let mut source = field("abc\nexcluded", scale);
        let mut actual = field("replaced", scale);
        let mut expected = field("abc\nabc", scale);
        for h in [&mut source, &mut actual, &mut expected] {
            h.click_at(8.0, 8.0);
            assert_eq!(h.focused(), h.query("textarea"));
        }
        expected.press(Key::Named(NamedKey::ArrowDown));
        for h in [&mut source, &mut expected] {
            h.press(Key::Named(NamedKey::End));
        }
        let id = source.node("textarea");
        for select in [false, true] {
            if select {
                for h in [&mut source, &mut expected] {
                    h.press_with(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
                }
            }
            let doc = source.base();
            let data = doc
                .get_node(id)
                .unwrap()
                .element_data()
                .unwrap()
                .text_input_data()
                .unwrap();
            assert_eq!(data.editor.selection_is_collapsed(), !select);
            let rendered = pixels(&mut actual, Some(&Fragments(data)));
            assert!(
                rendered == pixels(&mut expected, None),
                "scale={scale}, selection={select}"
            );
        }
    }
}

#[test]
fn missing_layout_falls_back_without_querying_inputs_or_subdocuments() {
    struct Missing(RefCell<Vec<NodeId>>);
    impl TextInputs for Missing {
        fn get(&self, node: NodeId) -> Option<&dyn TextInputLayout> {
            self.0.borrow_mut().push(node);
            None
        }
    }

    let mut parent = Harness::from_html(
        r#"<body style="margin:0"><textarea>parent</textarea>
        <input value="single"><div style="width:200px;height:60px"></div>"#,
    );
    let host = parent.node("div");
    parent
        .base_mut()
        .set_sub_document(host, Box::new(field("child", 1.0).into_inner()));
    parent.pump();
    let missing = Missing(RefCell::default());
    assert!(pixels(&mut parent, Some(&missing)) == pixels(&mut parent, None));
    assert_eq!(missing.0.take(), [parent.node("textarea")]);
}

#[test]
fn long_selection_only_records_lines_near_the_textarea_clip() {
    let render = |count, offset| {
        // Spaces isolate the selection from subpixel glyph rasterization at large offsets.
        let mut harness = field(&"   \n".repeat(count), 1.0);
        harness.click("textarea");
        let modifier = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        harness.press_with(Key::Character("a".into()), modifier);
        let id = harness.node("textarea");
        let mut doc = harness.base_mut();
        let input = doc
            .get_node_mut(id)
            .unwrap()
            .element_data_mut()
            .unwrap()
            .text_input_data_mut()
            .unwrap();
        assert!(!input.editor.selection_is_collapsed());
        input.scroll_offset = offset;
        let mut scene = Scene::new();
        paint_scene(&mut scene, &mut doc, 1.0, 360, 160, 0, 0);
        assert!(
            scene
                .commands
                .iter()
                .any(|cmd| matches!(cmd, RenderCommand::GlyphRun(_)))
        );
        assert!(scene.commands.len() < 100);
        drop(doc);
        pixels(&mut harness, None)
    };
    // Both clips include the preceding line's selection in the top padding.
    let middle = render(512, 256.0 * 24.0);
    assert!(middle.chunks_exact(4).any(|px| px == [180, 213, 255, 255]));
    assert!(middle == render(8, 24.0));
}

#[test]
fn an_offscreen_line_can_cast_a_visible_shadow() {
    let mut harness = Harness::from_html(&format!(
        r#"<textarea style="font:16px/24px monospace; text-shadow:0 -960px red;
            color:transparent">{}abc</textarea>"#,
        " \n".repeat(40)
    ));
    assert!(
        pixels(&mut harness, None)
            .chunks_exact(4)
            .any(|px| px[0] > 200 && px[1] < 80 && px[2] < 80 && px[3] > 200)
    );
}
