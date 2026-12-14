//! Resolve style and layout

use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;
use std::cell::RefCell;

use debug_timer::debug_timer;
use kurbo::{Affine, Rect};
use parley::LayoutContext;

#[cfg(feature = "parallel-construct")]
use rayon::prelude::*;

// FIXME: static thread_local FontCtx isn't necessarily correct in multi-document context.
// Should use thread_local crate with ThreadLocal value store in the Document.
thread_local! {
    pub(crate) static LAYOUT_CTX: RefCell<Option<Box<LayoutContext<TextBrush>>>> = const { RefCell::new(None) };
    #[cfg(feature = "parallel-construct")]
    static INLINE_SCRATCH: RefCell<Option<Box<parley_web::InlineBuilderScratch>>> = const { RefCell::new(None) };
}

use taffy::AvailableSpace;

use crate::{
    BaseDocument,
    document::DocumentFlags,
    layout::{
        LayoutPassState,
        construct::{
            ConstructionTask, ConstructionTaskData, ConstructionTaskResult,
            ConstructionTaskResultData, LayoutChildren, collect_layout_children,
        },
        damage::{ALL_DAMAGE, CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC},
        inline::build_inline_layout_into,
    },
    node::TextBrush,
};

impl BaseDocument {
    /// Start a new frame at `now` (on the same clock as the document's
    /// [`time_origin`](Self::time_origin)), then restyle and relayout the tree with
    /// animations (including smooth scrolls and flings) sampled at `now`.
    ///
    /// Embedders should call this once per frame, before painting it.
    pub fn resolve_frame(&mut self, now: Timestamp) {
        self.set_frame_time(now);
        self.resolve_at_frame_time();
    }

    /// Resolve the document's first frame, at its [`time_origin`](Self::time_origin).
    ///
    /// For embedders without a running clock (e.g. rendering a single screenshot). Must not
    /// be called after a later frame has been resolved, as that would rewind animations.
    pub fn resolve_at_time_origin(&mut self) {
        debug_assert!(
            self.frame_time == self.time_origin,
            "resolve_at_time_origin called after a later frame was resolved"
        );
        self.resolve_frame(self.time_origin);
    }

    /// Restyle and relayout the tree without advancing time: animations are sampled at the
    /// time of the current frame (as set by [`set_frame_time`](Self::set_frame_time)), so that
    /// style and layout queries made between frames see the same animation state as the
    /// frame's paint.
    pub fn resolve_at_frame_time(&mut self) {
        let current_time_for_animations = self.animation_time();
        if self.root_node().first_element_child().is_none() {
            #[cfg(feature = "tracing")]
            tracing::warn!("No DOM - not resolving");
            return;
        }

        // Process messages that have been sent to our message channel (e.g. loaded resource)
        self.handle_messages();

        // While render-blocking resources (e.g. stylesheets linked from the `<head>`) are
        // still loading, don't resolve styles or layout (matching how browsers block
        // rendering). Resolving styles before the document's stylesheets have loaded would
        // give elements computed styles based on an incomplete cascade, and a later restyle
        // (once the stylesheet loads) would treat those as genuine "before-change styles",
        // spuriously starting CSS transitions from unstyled values. See issue #689.
        //
        // `handle_messages` above must still run so that loaded resources are ingested and
        // this state can clear.
        if self.has_pending_critical_resources() {
            return;
        }

        self.resolve_scroll_animation();
        self.wheel_gesture.resolve_end(self.frame_time);

        // Resolve overlay scrollbar opacities for this frame, dropping entries whose
        // fade-out has finished (which also sheds entries for removed nodes).
        let now = self.frame_time();
        self.scrollbar_activity.retain(|_, fade| fade.advance(now));

        let root_node_id = self.root_element().id;
        debug_timer!(timer, feature = "log-phase-times");

        // Apply any device changes (viewport resize, zoom, color-scheme, etc)
        // accumulated since the last resolve as a single device rebuild.
        self.flush_pending_device_changes();

        // we need to resolve stylist first since it will need to drive our layout bits
        self.resolve_stylist(current_time_for_animations);
        timer.record_time("style");

        // Non-incremental mode is "every node is damaged every frame": mark the
        // whole tree and let the same damage pipeline reconstruct and relayout
        // everything.
        if !self.incremental_layout {
            self.mark_all_damaged();
            timer.record_time("mark_all");
        }

        // Propagate damage flags (from mutation and restyles) up and down the tree
        self.propagate_damage_flags(root_node_id);
        timer.record_time("damage");

        // Fix up tree for layout (insert anonymous blocks as necessary, etc)
        self.resolve_layout_children();
        #[cfg(debug_assertions)]
        self.assert_layout_parents_consistent();
        timer.record_time("construct");

        self.resolve_deferred_tasks();
        // Flush background/mask images from style to dedicated storage on the
        // nodes whose style changed (queued by the style traversal and by
        // pseudo-element box construction), fetching any not-yet-loaded images.
        self.flush_pending_style_images();
        timer.record_time("pconstruct");

        // Next we resolve layout with the data resolved by stlist
        self.resolve_layout();
        self.clamp_viewport_scroll();
        self.clamp_scroll_animation();
        self.queue_scrollend_events();
        self.check_resize_observers();
        timer.record_time("layout");
        self.nodes.bump_geometry_generation();

        // Resolve transforms
        let resolve_all = self.flags.contains(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        self.flags.remove(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        self.resolve_transforms(root_node_id, resolve_all);
        timer.record_time("transform");

        // Build paint children / stacking contexts for damaged subtrees. Runs
        // after layout and transforms so that stacking-context roots created by
        // this frame's transforms are picked up, and before damage is cleared.
        self.build_paint_tree(root_node_id);
        timer.record_time("paint_tree");

        // Clear all damage and dirty flags, walking only subtrees which are
        // marked as (potentially) containing damage.
        let doc_node_id = self.root_node().id;
        self.clear_damage_and_dirty_flags(doc_node_id);
        timer.record_time("c_damage");

        // Re-resolve the hover node from the pointer position against the fresh
        // layout. This must run *after* the damage/dirty flags are cleared
        // above, so that the restyle hint and ancestor `dirty_descendants`
        // flags set by any resulting hover change survive into the next resolve
        // pass (the clearing loop would otherwise wipe them). Any resulting
        // restyle is picked up on the next resolve pass; a redraw is requested
        // if the hovered node actually changes.
        self.refresh_hover();

        let mut subdoc_is_animating = false;
        for &node_id in &self.sub_document_nodes {
            let node = &mut self.nodes[node_id];
            let size = node.final_layout().size;
            if let Some(mut sub_doc) = node.subdoc_mut().map(|doc| doc.inner_mut()) {
                // Set viewport
                // viewport_mut handles change detection. So we just unconditionally set the values;
                let mut sub_viewport = sub_doc.viewport_mut();
                sub_viewport.hidpi_scale = self.viewport.hidpi_scale;
                sub_viewport.zoom = self.viewport.zoom;
                sub_viewport.color_scheme = self.viewport.color_scheme;

                let viewport_scale = self.viewport.scale();
                sub_viewport.window_size = (
                    (size.width * viewport_scale) as u32,
                    (size.height * viewport_scale) as u32,
                );
                drop(sub_viewport);

                // Sub-documents share the embedder's clock
                sub_doc.resolve_frame(self.frame_time);

                subdoc_is_animating |= sub_doc.is_animating();
            }
        }
        self.subdoc_is_animating = subdoc_is_animating;
        timer.record_time("subdocs");

        timer.print_times(&format!("Resolve({}): ", self.id()));
    }

    fn resolve_transforms(&mut self, node_id: NodeId, resolve_all: bool) -> Rect {
        if !self.nodes.contains_key(node_id) {
            return Rect::ZERO;
        }

        let scale = self.viewport.scale_f64();

        // Anonymous boxes are never skipped: damage marking walks the DOM
        // parent chain, which bypasses them, so a damaged descendant may be
        // reachable only through an undamaged anonymous box.
        if !resolve_all
            && !self.nodes[node_id].is_anonymous()
            && !self.nodes[node_id]
                .damage()
                .map(|d| d.contains(style::selector_parser::RestyleDamage::RECALCULATE_OVERFLOW))
                .unwrap_or(false)
        {
            let node = &self.nodes[node_id];
            let location = node.final_layout().location.map(|v| v as f64 * scale);

            let mut transform = Affine::translate((location.x, location.y));
            if let Some(t) = node.transform().as_deref() {
                transform *= *t
            }

            let overflow = *node.scrollable_overflow();
            return transform.transform_rect_bbox(overflow);
        }

        let transform = self.nodes[node_id].set_transform(scale as f32);

        let w = self.nodes[node_id].final_layout().size.width as f64 * scale;
        let h = self.nodes[node_id].final_layout().size.height as f64 * scale;
        let mut overflow = Rect::new(0.0, 0.0, w, h);

        let layout_children = std::mem::take(self.nodes[node_id].layout_children.get_mut());

        if let Some(ref children) = layout_children {
            for &child_id in children {
                // Out-of-flow children are laid out relative to their containing
                // block, not their DOM parent: they are visited (and their overflow
                // accounted for) via the containing block's hoisted list below.
                if self.nodes[child_id].is_out_of_flow() {
                    continue;
                }
                let child_rect_in_self = self.resolve_transforms(child_id, resolve_all);
                overflow = overflow.union(child_rect_in_self);
            }
        }
        let hoisted_children =
            std::mem::take(&mut *self.nodes[node_id].hoisted_children.borrow_mut());
        for &child_id in &hoisted_children {
            if !self.nodes.contains_key(child_id) {
                continue;
            }
            let child_rect_in_self = self.resolve_transforms(child_id, resolve_all);
            overflow = overflow.union(child_rect_in_self);
        }
        *self.nodes[node_id].hoisted_children.borrow_mut() = hoisted_children;
        for pseudo in [self.nodes[node_id].before(), self.nodes[node_id].after()] {
            let Some(pseudo) = pseudo else { continue };
            if self.nodes[pseudo].is_out_of_flow() {
                continue;
            }
            let child_rect_in_self = self.resolve_transforms(pseudo, resolve_all);
            overflow = overflow.union(child_rect_in_self);
        }

        *self.nodes[node_id].scrollable_overflow_mut() = overflow;
        *self.nodes[node_id].layout_children.get_mut() = layout_children;

        let scaled_x = self.nodes[node_id].final_layout().location.x as f64 * scale;
        let scaled_y = self.nodes[node_id].final_layout().location.y as f64 * scale;

        let full = if let Some(t) = transform {
            Affine::translate((scaled_x, scaled_y)) * t
        } else {
            Affine::translate((scaled_x, scaled_y))
        };

        full.transform_rect_bbox(overflow)
    }

    /// Ensure that the layout_children field is populated for all nodes
    pub fn resolve_layout_children(&mut self) {
        resolve_layout_children_recursive(self, self.root_node().id);

        fn resolve_layout_children_recursive(doc: &mut BaseDocument, node_id: NodeId) {
            // Anonymous blocks and pseudo-elements can be removed from the slab
            // between render passes. Bail out rather than panicking on a stale key.
            if doc.nodes.get(node_id).is_none() {
                return;
            }

            let mut damage = doc.nodes[node_id].damage().unwrap_or(ALL_DAMAGE);
            let was_unconstructed = doc.nodes[node_id].layout_children.borrow().is_none();

            if damage.intersects(CONSTRUCT_FC | CONSTRUCT_BOX) || was_unconstructed {
                if was_unconstructed {
                    damage.insert(ALL_DAMAGE);
                    doc.nodes[node_id].mark_damaged();
                }

                // Clear reverse `layout_parent` pointers on the previous layout
                // children before overwriting `layout_children`, so any child
                // dropped from this container does not retain a stale pointer.
                let old_layout_children = doc.nodes[node_id].layout_children.borrow_mut().take();
                if let Some(old_children) = old_layout_children {
                    for child_id in old_children {
                        if let Some(child) = doc.nodes.get(child_id) {
                            if child.layout_parent.get() == Some(node_id) {
                                child.layout_parent.set(None);
                            }
                        }
                    }
                }

                // Deallocate the anonymous blocks created for this node in the
                // previous construction round. They live only in the slab, so
                // reconstructing without freeing them would leak a slab entry per
                // anonymous block per reconstruction.
                let old_anonymous_blocks = std::mem::take(&mut doc.nodes[node_id].anonymous_blocks);
                for anon_id in old_anonymous_blocks {
                    doc.deallocate_anonymous_block(anon_id);
                }

                let mut collected = LayoutChildren::default();
                collect_layout_children(doc, node_id, &mut collected);
                let layout_children = collected.children;
                doc.nodes[node_id].anonymous_blocks = collected.anonymous_blocks;

                // Recurse into newly collected layout children
                for child_id in layout_children.iter().copied() {
                    resolve_layout_children_recursive(doc, child_id);
                    doc.nodes[child_id].layout_parent.set(Some(node_id));
                    if let Some(mut data) = doc.nodes[child_id]
                        .try_stylo_element_data_mut()
                        .and_then(|s| s.get_mut())
                    {
                        data.damage
                            .remove(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                    }
                }

                *doc.nodes[node_id].layout_children.borrow_mut() = Some(layout_children);
                // *doc.nodes[node_id].paint_children.borrow_mut() = Some(layout_children);

                damage.remove(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                // damage.insert(RestyleDamage::RELAYOUT | RestyleDamage::REPAINT);
            } else {
                //if damage.contains(CONSTRUCT_DESCENDENT) {
                let layout_children = doc.nodes[node_id].layout_children.borrow_mut().take();
                if let Some(mut layout_children) = layout_children {
                    layout_children.retain(|&child_id| doc.nodes.contains_key(child_id));
                    for child_id in layout_children.iter().copied() {
                        resolve_layout_children_recursive(doc, child_id);
                        doc.nodes[child_id].layout_parent.set(Some(node_id));
                    }

                    *doc.nodes[node_id].layout_children.borrow_mut() = Some(layout_children);
                }

                // damage.remove(CONSTRUCT_DESCENDENT);
                // damage.insert(RestyleDamage::RELAYOUT | RestyleDamage::REPAINT);
            }

            doc.nodes[node_id].set_damage(damage);
        }
    }

    /// Verify box-tree pointer invariants after `resolve_layout_children`:
    /// - Detached nodes hold no box-tree pointers, owned layout-only nodes, or
    ///   paint caches.
    /// - Every `layout_parent`, `oof_containing_block`, `layout_children`,
    ///   `hoisted_children`, `anonymous_blocks`, and pseudo-element edge on an
    ///   in-document node points to a live, in-document node with matching
    ///   reverse links.
    #[cfg(debug_assertions)]
    fn assert_layout_parents_consistent(&self) {
        use crate::node::NodeFlags;

        for (node_id, node) in self.nodes.iter() {
            if !node.flags.contains(NodeFlags::IS_IN_DOCUMENT) {
                debug_assert_eq!(
                    node.layout_parent.get(),
                    None,
                    "detached node {node_id:?} still has layout_parent"
                );
                debug_assert_eq!(
                    node.oof_containing_block.get(),
                    None,
                    "detached node {node_id:?} still has oof_containing_block"
                );
                debug_assert!(
                    node.hoisted_children.borrow().is_empty(),
                    "detached node {node_id:?} still has hoisted_children"
                );
                debug_assert!(
                    node.layout_children.borrow().is_none(),
                    "detached node {node_id:?} still has layout_children"
                );
                debug_assert!(
                    node.anonymous_blocks.is_empty(),
                    "detached node {node_id:?} still owns anonymous_blocks"
                );
                debug_assert_eq!(
                    node.before(),
                    None,
                    "detached node {node_id:?} still owns ::before pseudo"
                );
                debug_assert_eq!(
                    node.after(),
                    None,
                    "detached node {node_id:?} still owns ::after pseudo"
                );
                debug_assert!(
                    node.paint_children.borrow().is_none(),
                    "detached node {node_id:?} still has paint_children"
                );
                debug_assert!(
                    node.stacking_context.is_none(),
                    "detached node {node_id:?} still has stacking_context"
                );
                debug_assert!(
                    node.sc_contribution_cache.borrow().is_empty(),
                    "detached node {node_id:?} still has sc_contribution_cache"
                );
                continue;
            }

            if let Some(lp_id) = node.layout_parent.get() {
                let Some(lp) = self.nodes.get(lp_id) else {
                    panic!("layout_parent {lp_id:?} of {node_id:?} is not in the slab");
                };
                debug_assert!(
                    lp.flags.contains(NodeFlags::IS_IN_DOCUMENT),
                    "layout_parent {lp_id:?} of {node_id:?} is detached"
                );
            }

            if let Some(cb_id) = node.oof_containing_block.get() {
                let Some(cb) = self.nodes.get(cb_id) else {
                    panic!("oof_containing_block {cb_id:?} of {node_id:?} is not in the slab");
                };
                debug_assert!(
                    cb.flags.contains(NodeFlags::IS_IN_DOCUMENT),
                    "oof_containing_block {cb_id:?} of {node_id:?} is detached"
                );
            }

            for &hoisted_id in node.hoisted_children.borrow().iter() {
                let Some(hoisted) = self.nodes.get(hoisted_id) else {
                    panic!("hoisted child {hoisted_id:?} of {node_id:?} is not in the slab");
                };
                debug_assert!(
                    hoisted.flags.contains(NodeFlags::IS_IN_DOCUMENT),
                    "hoisted child {hoisted_id:?} of {node_id:?} is detached"
                );
                debug_assert_eq!(
                    hoisted.oof_containing_block.get(),
                    Some(node_id),
                    "oof_containing_block of {hoisted_id:?} does not point at its containing block {node_id:?}"
                );
            }

            for &anon_id in &node.anonymous_blocks {
                let Some(anon) = self.nodes.get(anon_id) else {
                    panic!("anonymous block {anon_id:?} of {node_id:?} is not in the slab");
                };
                debug_assert!(
                    anon.flags.contains(NodeFlags::IS_IN_DOCUMENT),
                    "anonymous block {anon_id:?} of {node_id:?} is detached"
                );
            }

            for pe_id in [node.before(), node.after()].into_iter().flatten() {
                let Some(pe) = self.nodes.get(pe_id) else {
                    panic!("pseudo-element {pe_id:?} of {node_id:?} is not in the slab");
                };
                debug_assert!(
                    pe.flags.contains(NodeFlags::IS_IN_DOCUMENT),
                    "pseudo-element {pe_id:?} of {node_id:?} is detached"
                );
            }

            let Some(children) = node.layout_children.borrow().clone() else {
                continue;
            };
            for child_id in children {
                let Some(child) = self.nodes.get(child_id) else {
                    panic!("layout child {child_id:?} of {node_id:?} is not in the slab");
                };
                debug_assert!(
                    child.flags.contains(NodeFlags::IS_IN_DOCUMENT),
                    "layout child {child_id:?} of {node_id:?} is detached"
                );
                debug_assert_eq!(
                    child.layout_parent.get(),
                    Some(node_id),
                    "layout_parent of {child_id:?} does not point at its layout container {node_id:?}"
                );
            }
        }
    }

    pub fn resolve_deferred_tasks(&mut self) {
        let mut deferred_construction_nodes = std::mem::take(&mut self.deferred_construction_nodes);

        // Deduplicate deferred tasks by node_id to avoid redundant work
        deferred_construction_nodes.sort_unstable_by_key(|task| task.node_id);
        deferred_construction_nodes.dedup_by_key(|task| task.node_id);

        #[cfg(feature = "parallel-construct")]
        let iter = deferred_construction_nodes.into_par_iter();
        #[cfg(not(feature = "parallel-construct"))]
        let iter = deferred_construction_nodes.into_iter();

        let results: Vec<ConstructionTaskResult> = iter
            .map(|task: ConstructionTask| match task.data {
                ConstructionTaskData::InlineLayout(mut layout) => {
                    #[cfg(feature = "parallel-construct")]
                    let mut layout_ctx = LAYOUT_CTX
                        .take()
                        .unwrap_or_else(|| Box::new(LayoutContext::new()));
                    #[cfg(feature = "parallel-construct")]
                    let layout_ctx_mut = &mut layout_ctx;
                    #[cfg(feature = "parallel-construct")]
                    let mut inline_scratch = INLINE_SCRATCH.take().unwrap_or_default();
                    #[cfg(feature = "parallel-construct")]
                    let inline_scratch_mut = &mut *inline_scratch;

                    #[cfg(feature = "parallel-construct")]
                    let mut font_ctx = self
                        .thread_font_contexts
                        .get_or(|| RefCell::new(Box::new(self.font_ctx.lock().unwrap().clone())))
                        .borrow_mut();
                    #[cfg(feature = "parallel-construct")]
                    let font_ctx_mut = &mut *font_ctx;

                    #[cfg(not(feature = "parallel-construct"))]
                    let layout_ctx_mut = &mut self.layout_ctx;
                    #[cfg(not(feature = "parallel-construct"))]
                    let inline_scratch_mut = &mut self.inline_scratch;
                    #[cfg(not(feature = "parallel-construct"))]
                    let font_ctx_mut = &mut *self.font_ctx.lock().unwrap();

                    layout.content_widths = None;
                    build_inline_layout_into(
                        &self.nodes,
                        layout_ctx_mut,
                        font_ctx_mut,
                        inline_scratch_mut,
                        &mut layout,
                        self.viewport.scale(),
                        task.node_id,
                    );

                    #[cfg(feature = "parallel-construct")]
                    {
                        LAYOUT_CTX.set(Some(layout_ctx));
                        INLINE_SCRATCH.set(Some(inline_scratch));
                    }

                    // If layout doesn't contain any inline boxes, then it is safe to populate the content_widths
                    // cache during this parallelized stage.
                    // if layout.layout.inline_boxes().is_empty() {
                    //     layout.content_widths();
                    // }

                    ConstructionTaskResult {
                        node_id: task.node_id,
                        data: ConstructionTaskResultData::InlineLayout(layout),
                    }
                }
            })
            .collect();

        for result in results {
            match result.data {
                ConstructionTaskResultData::InlineLayout(layout) => {
                    self.nodes[result.node_id].clear_layout_cache();
                    self.nodes[result.node_id]
                        .element_data_mut()
                        .unwrap()
                        .inline_layout_data = Some(layout);
                }
            }
        }

        self.deferred_construction_nodes.clear();
    }

    /// Walk the nodes now that they're properly styled and transfer their styles to the taffy style system
    ///
    /// TODO: update taffy to use an associated type instead of slab key
    /// TODO: update taffy to support traited styles so we don't even need to rely on taffy for storage
    pub fn resolve_layout(&mut self) {
        let size = self.stylist.device().au_viewport_size();

        let available_space = taffy::Size {
            width: AvailableSpace::Definite(size.width.to_f32_px()),
            height: AvailableSpace::Definite(size.height.to_f32_px()),
        };

        let root_element_id = crate::taffy_node_id(self.root_element().id);

        // println!("\n\nRESOLVE LAYOUT\n===========\n");

        let mut state = LayoutPassState::new(self);
        #[cfg(feature = "writing-mode")]
        let available_space = {
            state.layout_wm = state.layout_wm_of(crate::dom_node_id(root_element_id));
            if state.layout_wm.is_vertical() {
                available_space.transpose()
            } else {
                available_space
            }
        };
        taffy::compute_root_layout(&mut state, root_element_id, available_space);
        #[cfg(feature = "writing-mode")]
        state.physicalise_and_round_layout(root_element_id);
        #[cfg(not(feature = "writing-mode"))]
        taffy::round_layout(&mut state, root_element_id);

        // println!("\n\n");
        // taffy::print_tree(self, root_node_id)
    }
}
