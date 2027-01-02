//! All integration tests are compiled into this single test binary because linking
//! one binary per file dominates build time. New test files must be added here.

mod accessibility_description;
mod accessibility_hidden;
mod accessibility_html_aam;
mod accessibility_label;
mod accessibility_placeholder;
mod accessibility_presentational;
mod accessibility_roles;
mod accessibility_selected;
mod accessibility_tree;
mod animations;
mod anonymous_block_cache_invalidation;
mod anonymous_block_leak;
mod anonymous_block_percentage_height;
mod anonymous_block_restyle;
mod anonymous_block_transform;
mod autofocus_attribute;
mod auxclick;
mod background_size;
mod beforeinput;
mod border_rounding;
mod br_trailing_line;
mod button_alignment;
mod button_cursor;
mod checked_attribute;
mod clipboard;
mod comment_layout;
mod composition_events;
mod custom_widget_layout;
mod detached_attribute;
mod details_element;
mod device_coalescing;
mod dioxus_root_element;
mod dir_attribute;
mod display_contents;
mod drag_and_drop;
mod editor_metrics;
mod event_queue;
mod fixed_position;
mod fixed_position_client_rect;
mod flex_br;
mod flex_grid_order;
mod focus_redraw;
mod focus_within;
mod focusability_updates;
mod font_element_attributes;
mod font_family_fallback;
mod form_change_event;
mod fragment_navigation;
mod harness_smoke;
mod hidden_checkbox_input;
mod hit_inline_embedded_box;
mod hit_test_dropped_nodes;
mod hoisted_child_removal;
mod hover_dom_ancestors;
mod html_parsing;
mod iframe_link_target;
mod image_events;
mod image_request_accept;
mod ime_cursor_area;
mod ime_preedit_underline;
mod incremental_oracle;
mod inline_bfc_padding;
mod inline_box_baseline;
mod inline_box_scrollable_overflow;
mod inline_fragment_rects;
mod inline_svg_restyle;
mod inline_svg_serialize;
mod inner_html_leak;
mod interaction_state_canonicalization;
mod interaction_state_teardown;
mod keypress;
mod lang_attribute;
mod line_break;
mod link_cursor;
mod link_rel_attribute;
mod measure_clobber;
mod native_pointer_capture;
mod native_pointer_id;
mod native_wheel_data;
mod nsname;
mod oof_dynamic_cb;
mod outset_box_shadow_shape;
mod overscroll_behavior;
mod paint_order;
mod paint_scene_zoom;
mod paint_tree_bench;
mod paint_tree_incremental;
mod password_masking;
mod pending_images;
mod physical_cssom_size;
mod pointer_capture;
mod pointer_events;
mod pointer_focus;
mod pointer_leave;
mod pointerdown_cancelled;
mod pointerup_cancelled;
mod pre_overflow_scroll;
mod pseudo_document_order;
mod pseudo_element_flow_classification;
mod pseudo_element_update;
mod raster_image_paint;
mod redirected_image;
mod rem_after_viewport_change;
mod render_blocking_stylesheet;
mod replaced_box_sizing;
mod reset_event;
mod resize_observer;
mod resize_restyle;
mod rotate_z_axis;
mod scale_change_overflow;
mod scoped_query_selector;
mod scroll_clamp;
mod scrollbar_drag;
mod scrollbars;
mod scrollend;
mod select_event;
mod selectionchange_event;
mod stale_dirty_descendants;
mod stale_grid_info;
mod stale_interaction_state;
mod stale_node_mapping;
mod style_property_invalidation;
mod submit_event;
mod svg_attr_sizing;
mod svg_background_size;
mod svg_text_fonts;
mod text_decoration_snapping;
mod text_geometry;
mod text_input_caret;
mod text_offset_map;
mod text_selection_anonymous_block;
mod text_transform;
mod touch_action;
mod touch_events;
mod transform_2d_subset;
mod transform_viewport_scale;
mod ua_stylesheet_order;
mod wheel_axis_lock;
mod whitespace_modes;
mod window_focus;
mod window_resize;

#[test]
fn all_test_files_are_included() {
    let listed = include_str!("all.rs");
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        if name != "all" {
            assert!(
                listed.contains(&format!("\nmod {name};")),
                "tests/{name}.rs is not listed in tests/all.rs"
            );
        }
    }
}
