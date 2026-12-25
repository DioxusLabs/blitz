//! Construction of the paint tree (`Node::paint_children` and
//! `Node::stacking_context`) from the laid-out box tree.
//!
//! The pass runs once per frame after layout and builds *topology* only: which
//! node ids each node paints itself and which z-indexed descendants are hoisted
//! to the nearest stacking-context root. Geometry (a hoisted box's offset from
//! its stacking-context root) is derived at use time from `final_layout()` and
//! memoised per geometry generation, so replaying a cached list for a clean
//! subtree can never paint or hit-test a box where layout no longer puts it.

use blitz_traits::node_id::NodeId;
use std::cell::Cell;
use std::range::Range;
use stylo_taffy::CopyStyleGetters;
use thin_vec::ThinVec;

use crate::layout::damage::ALL_DAMAGE;
use crate::tree::NodeTree;
use crate::{BaseDocument, Node};
use style::properties::generated::longhands::position::computed_value::T as Position;
use style::selector_parser::RestyleDamage;
use style::values::computed::Float;
use style::values::specified::box_::DisplayInside;
use taffy::{Point, Rect};

/// Offset of the hoisted child `child_id` from the border box of its
/// stacking-context root `sc_root_id`, excluding the child's own
/// `final_layout().location`: the sum of `location - scroll_offset` of every
/// box strictly between the two on the child's positioning chain.
///
/// Walks `Node::containing_block` (the out-of-flow containing block for boxes
/// hoisted by Taffy, otherwise `layout_parent`, which is set for every layout
/// child by `resolve_layout_children`, anonymous blocks included).
pub fn hoisted_child_position(tree: &NodeTree, sc_root_id: NodeId, child_id: NodeId) -> Point<f32> {
    let child = &tree[child_id];
    let mut position = Point::ZERO;
    let mut current = child.containing_block();

    // A fixed-position box whose containing block is the root element is
    // positioned against the viewport and does not scroll with it: cancel the
    // scroll the walk below (or the stacking-context root itself) applies.
    // A fixed box contained by a transformed ancestor scrolls with it.
    if child.position() == Position::Fixed
        && let Some(cb) = current.and_then(|id| tree.get(id))
        && cb.is_root_element()
    {
        let scroll_offset = *cb.scroll_offset();
        let viewport_scroll = tree.viewport_scroll();
        position.x += scroll_offset.x as f32 + viewport_scroll.x as f32;
        position.y += scroll_offset.y as f32 + viewport_scroll.y as f32;
    }

    while let Some(id) = current {
        if id == sc_root_id {
            break;
        }
        let Some(node) = tree.get(id) else {
            break;
        };
        let location = node.final_layout().location;
        let scroll_offset = *node.scroll_offset();
        position.x += location.x - scroll_offset.x as f32;
        position.y += location.y - scroll_offset.y as f32;
        current = node.containing_block();
    }
    position
}

/// A child with a z_index that is hoisted up to it's containing Stacking Context for paint purposes
#[derive(Debug, Clone)]
pub struct HoistedPaintChild {
    pub node_id: NodeId,
    pub z_index: i32,
    /// `(geometry generation, offset from the stacking-context root)`, see
    /// [`Self::position`]. Generation `0` is never current.
    position: Cell<(u64, Point<f32>)>,
}

impl HoistedPaintChild {
    fn new(node_id: NodeId, z_index: i32) -> Self {
        Self {
            node_id,
            z_index,
            position: Cell::new((0, Point::ZERO)),
        }
    }

    /// The child's offset from the border box of its stacking-context root
    /// (`sc_root_id`), excluding the child's own `final_layout().location`.
    /// Computed at most once per geometry generation.
    pub fn position(&self, tree: &NodeTree, sc_root_id: NodeId) -> Point<f32> {
        let generation = tree.geometry_generation();
        let (stamp, cached) = self.position.get();
        if stamp == generation {
            return cached;
        }
        let position = hoisted_child_position(tree, sc_root_id, self.node_id);
        self.position.set((generation, position));
        position
    }

    /// Whether [`Self::position`] is memoised for the current geometry generation.
    pub fn position_is_cached(&self, tree: &NodeTree) -> bool {
        self.position.get().0 == tree.geometry_generation()
    }
}

#[derive(Debug)]
pub struct StackingContext {
    pub children: ThinVec<HoistedPaintChild>,
    /// The number of hoisted point children with negative z_index
    pub negative_z_count: u32,
    /// `(geometry generation, bounding box of the hoisted children)`, see
    /// [`Self::hoisted_content_bbox`].
    hoisted_content_bbox: Cell<(u64, Rect<f32>)>,
}

impl StackingContext {
    /// Build a sorted stacking context from the hoisted entries collected for it.
    fn from_children(children: ThinVec<HoistedPaintChild>) -> Self {
        let mut sc = Self {
            children,
            negative_z_count: 0,
            hoisted_content_bbox: Cell::new((0, Rect::ZERO)),
        };
        sc.sort();
        sc
    }

    /// Bounding box (in CSS pixels relative to the stacking-context root
    /// `sc_root_id`, unscrolled) of the scrollable overflow of all hoisted
    /// children, including their transforms. `scale` is the device pixel
    /// ratio `scrollable_overflow` is stored in. Computed at most once per
    /// geometry generation.
    pub fn hoisted_content_bbox(
        &self,
        tree: &NodeTree,
        sc_root_id: NodeId,
        scale: f64,
    ) -> Rect<f32> {
        let generation = tree.geometry_generation();
        let (stamp, cached) = self.hoisted_content_bbox.get();
        if stamp == generation {
            return cached;
        }

        let child_rect = |child: &HoistedPaintChild| -> Option<Rect<f32>> {
            let node = tree.get(child.node_id)?;
            let position = child.position(tree, sc_root_id);
            let location = node.final_layout().location;
            let mut overflow = *node.scrollable_overflow();
            if let Some(transform) = node.transform().as_deref() {
                overflow = transform.transform_rect_bbox(overflow);
            }
            let left = position.x + location.x;
            let top = position.y + location.y;
            Some(Rect {
                left: left + (overflow.x0 / scale) as f32,
                top: top + (overflow.y0 / scale) as f32,
                right: left + (overflow.x1 / scale) as f32,
                bottom: top + (overflow.y1 / scale) as f32,
            })
        };

        // Children dropped by a DOM mutation since the last `resolve` yield
        // `None` and are left out, like hit testing skips them.
        let mut rects = self.children.iter().filter_map(child_rect);
        let mut area = rects.next().unwrap_or(Rect::ZERO);
        for pos in rects {
            area.left = area.left.min(pos.left);
            area.top = area.top.min(pos.top);
            area.right = area.right.max(pos.right);
            area.bottom = area.bottom.max(pos.bottom);
        }
        self.hoisted_content_bbox.set((generation, area));
        area
    }

    pub fn sort(&mut self) {
        self.children.sort_by_key(|c| c.z_index);
        self.negative_z_count = self.children.iter().take_while(|c| c.z_index < 0).count() as u32;
    }

    pub fn neg_z_range(&self) -> Range<usize> {
        Range::from(0..self.negative_z_count as usize)
    }

    pub fn pos_z_range(&self) -> Range<usize> {
        Range::from(self.negative_z_count as usize..self.children.len())
    }

    pub fn neg_z_hoisted_children(
        &self,
    ) -> impl ExactSizeIterator<Item = &HoistedPaintChild> + DoubleEndedIterator {
        self.children[self.neg_z_range()].iter()
    }

    pub fn pos_z_hoisted_children(
        &self,
    ) -> impl ExactSizeIterator<Item = &HoistedPaintChild> + DoubleEndedIterator {
        self.children[self.pos_z_range()].iter()
    }
}

impl BaseDocument {
    /// Rebuild `paint_children` and `stacking_context` for the tree rooted at
    /// `root_id` from the laid-out box tree.
    ///
    /// Each node's layout children are placed either in its `paint_children`
    /// (sorted by paint order) or, when they have a non-zero `z-index` and are
    /// positioned or flex/grid items, in the nearest ancestor stacking context.
    ///
    /// Subtrees whose stored damage lacks `REBUILD_STACKING_CONTEXT` are skipped: their
    /// own lists are still valid and the entries they contributed to the
    /// enclosing stacking context are replayed from `Node::sc_contribution_cache`.
    pub(crate) fn build_paint_tree(&mut self, root_id: NodeId) {
        self.build_paint_tree_impl(root_id, None);
    }

    /// `stacking_context` is the entry list of the nearest ancestor stacking
    /// context, or `None` when `node_id` is itself a stacking-context root.
    fn build_paint_tree_impl(
        &mut self,
        node_id: NodeId,
        stacking_context: Option<&mut ThinVec<HoistedPaintChild>>,
    ) {
        {
            let node = &self.nodes[node_id];
            // `propagate_damage_flags` stores the union of a node's own and
            // its descendants' damage on the node, so the absence of
            // `REBUILD_STACKING_CONTEXT` (which every heavier level implies)
            // means nothing in the subtree can have changed a paint list.
            // Anonymous boxes are never skipped: damage marking walks the DOM
            // parent chain, which bypasses them.
            //
            // Whether a node is a stacking-context root also depends on its
            // parent (z-indexed flex/grid items), which does not damage the
            // node itself, so the role the caller resolved must match the one
            // this node was last built with.
            let role_unchanged = node.stacking_context.is_some() == stacking_context.is_none();
            let clean = role_unchanged
                && !node
                    .damage()
                    .unwrap_or(ALL_DAMAGE)
                    .contains(RestyleDamage::REBUILD_STACKING_CONTEXT)
                && !node.is_anonymous();
            if clean {
                if let Some(stacking_context) = stacking_context {
                    stacking_context.extend(node.sc_contribution_cache.borrow().iter().cloned());
                }
                return;
            }
        }

        let Some(display) = self.nodes[node_id].display_style() else {
            return;
        };

        // Entries hoisted out of this subtree are collected directly into the
        // storage that will hold them afterwards: the node's own stacking
        // context for a root, otherwise its contribution cache (from which
        // they are copied into the enclosing stacking context below).
        let mut entries = {
            let node = &mut self.nodes[node_id];
            let mut entries = match stacking_context {
                None => node
                    .stacking_context
                    .take()
                    .map(|sc| sc.children)
                    .unwrap_or_default(),
                Some(_) => std::mem::take(&mut *node.sc_contribution_cache.borrow_mut()),
            };
            entries.clear();
            entries
        };

        let children = self.nodes[node_id].layout_children.borrow_mut().take();
        if let Some(children) = children {
            let is_flex_or_grid = matches!(
                display.inside(),
                DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
            );

            // Out-of-flow boxes are laid out (and painted) relative to their
            // containing block, as recorded by Taffy's out-of-flow pass in the
            // containing block's `hoisted_children`. A box whose containing
            // block is not its layout parent is owned by the containing block;
            // its layout parent neither visits nor lists it.
            let owned_here = |doc: &Self, child_id: NodeId| -> bool {
                doc.nodes[child_id]
                    .oof_containing_block
                    .get()
                    .is_none_or(|cb| cb == node_id)
            };
            // Boxes hoisted to this node from further down the tree, keyed by
            // the index of the layout child they descend from: they are visited
            // and listed in tree order, directly after that child (CSS 2.1
            // Appendix E). Boxes whose layout-parent chain does not lead through
            // a layout child of this node come after all of them.
            let mut hoisted_past_parent: Vec<(usize, NodeId)> = self.nodes[node_id]
                .hoisted_children
                .borrow()
                .iter()
                .copied()
                .filter(|&id| {
                    self.nodes
                        .get(id)
                        .is_some_and(|n| n.layout_parent.get() != Some(node_id))
                })
                .map(|id| {
                    let anchor = self
                        .layout_child_containing(node_id, id)
                        .and_then(|anchor| children.iter().position(|&c| c == anchor))
                        .unwrap_or(children.len());
                    (anchor, id)
                })
                .collect();
            hoisted_past_parent.sort_by_key(|&(anchor, _)| anchor);
            let mut next_hoisted = 0;

            let is_layer_root =
                stacking_context.is_none() || self.nodes[node_id].is_paint_layer_root();
            let keyed_base = self.scratch.keyed_children.len();

            for (index, &child_id) in children.iter().enumerate() {
                if owned_here(self, child_id) {
                    let is_sc_root = self.nodes[child_id].is_stacking_context_root(is_flex_or_grid);
                    let first_entry = entries.len();
                    self.build_paint_tree_impl(
                        child_id,
                        match is_sc_root {
                            true => None,
                            false => Some(&mut entries),
                        },
                    );

                    // Only stacking contexts with a non-zero z-index are lifted
                    // out of tree order into the enclosing stacking context's
                    // z-sorted list (CSS 2.1 Appendix E).
                    let child = &self.nodes[child_id];
                    let z_index = child.effective_z_index(is_flex_or_grid);
                    let paint_order = node_to_paint_order(child, is_flex_or_grid);
                    if is_sc_root && z_index != 0 {
                        entries.push(HoistedPaintChild::new(child_id, z_index))
                    } else if !is_layer_root && child.is_in_flow_positioned() {
                        // Positioned boxes paint above all in-flow content of
                        // the nearest positioned (or clipping) ancestor, not just
                        // of their parent: lift them out of this static box.
                        entries.push(HoistedPaintChild::new(child_id, 0))
                    } else {
                        self.scratch.keyed_children.push((paint_order, child_id));
                    }

                    // Positioned descendants lifted out of the static boxes of
                    // this child's subtree join this node's positioned paint
                    // level, in tree order after the child.
                    if is_layer_root && entries.len() > first_entry {
                        let subtree_entries: ThinVec<_> = entries.drain(first_entry..).collect();
                        for entry in subtree_entries {
                            if entry.z_index == 0 {
                                self.scratch
                                    .keyed_children
                                    .push(((2, paint_order.1), entry.node_id));
                            } else {
                                entries.push(entry);
                            }
                        }
                    }
                }

                while let Some(&(anchor, hoisted_id)) = hoisted_past_parent.get(next_hoisted)
                    && anchor == index
                {
                    self.attach_hoisted_past_parent(hoisted_id, is_flex_or_grid, &mut entries);
                    next_hoisted += 1;
                }
            }
            for &(_, hoisted_id) in &hoisted_past_parent[next_hoisted..] {
                self.attach_hoisted_past_parent(hoisted_id, is_flex_or_grid, &mut entries);
            }

            self.scratch.keyed_children[keyed_base..].sort_by_key(|&(paint_order, _)| paint_order);

            let mut paint_children = self.nodes[node_id]
                .paint_children
                .borrow_mut()
                .take()
                .unwrap_or_default();
            paint_children.clear();
            paint_children.extend(
                self.scratch
                    .keyed_children
                    .drain(keyed_base..)
                    .map(|(_, id)| id),
            );

            let node = &self.nodes[node_id];
            *node.paint_children.borrow_mut() = Some(paint_children);
            *node.layout_children.borrow_mut() = Some(children);
        }

        let node = &mut self.nodes[node_id];
        if let Some(stacking_context) = stacking_context {
            node.stacking_context = None;
            stacking_context.extend(entries.iter().cloned());
            *node.sc_contribution_cache.borrow_mut() = entries;
        } else {
            node.sc_contribution_cache.borrow_mut().clear();
            node.stacking_context = Some(Box::new(StackingContext::from_children(entries)));
        }
    }

    /// The layout child of `node_id` whose subtree contains `id`, following
    /// `layout_parent`.
    fn layout_child_containing(&self, node_id: NodeId, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        loop {
            let parent = self.nodes.get(current)?.layout_parent.get()?;
            if parent == node_id {
                return Some(current);
            }
            current = parent;
        }
    }

    /// Visit an out-of-flow box hoisted to its containing block past its
    /// layout parent and place it in the paint lists: z-indexed boxes go to
    /// the enclosing stacking context like any other z-indexed positioned
    /// child, the rest join `paint_children` at the same paint level as other
    /// positioned boxes (the caller's stable sort keeps tree order).
    fn attach_hoisted_past_parent(
        &mut self,
        child_id: NodeId,
        is_flex_or_grid: bool,
        entries: &mut ThinVec<HoistedPaintChild>,
    ) {
        self.build_paint_tree_impl(
            child_id,
            match self.nodes[child_id].is_stacking_context_root(false) {
                true => None,
                false => Some(entries),
            },
        );

        let z_index = self.nodes[child_id].effective_z_index(false);
        if z_index != 0 {
            entries.push(HoistedPaintChild::new(child_id, z_index));
        } else {
            let paint_order = node_to_paint_order(&self.nodes[child_id], is_flex_or_grid);
            self.scratch.keyed_children.push((paint_order, child_id));
        }
    }
}

impl Node {
    /// Whether this node paints its positioned descendants itself (CSS 2.1
    /// Appendix E step 8) rather than leaving them to an ancestor: positioned
    /// boxes, and boxes that clip their contents. Stacking-context roots are
    /// handled by the caller.
    fn is_paint_layer_root(&self) -> bool {
        use style::values::computed::{Contain, Overflow};

        let Some(style) = self.primary_styles() else {
            return true;
        };
        let box_style = style.get_box();
        style.clone_position() != Position::Static
            || !matches!(box_style.overflow_x, Overflow::Visible)
            || !matches!(box_style.overflow_y, Overflow::Visible)
            || box_style.slow_clone_contain().contains(Contain::PAINT)
            || matches!(
                style.clone_display().inside(),
                DisplayInside::Flex | DisplayInside::Grid
            )
            || self.element_data().is_some_and(|e| {
                e.raster_image_data().is_some()
                    || e.sub_doc_data().is_some()
                    || e.text_input_data().is_some()
            })
    }

    /// Whether this is a `position: relative` or `sticky` box.
    fn is_in_flow_positioned(&self) -> bool {
        self.primary_styles().is_some_and(|style| {
            matches!(
                style.clone_position(),
                Position::Relative | Position::Sticky
            )
        })
    }

    /// The offset from the border box of `painter_id` at which this node is
    /// painted, excluding its own `final_layout().location`, when it is in the
    /// paint list of `painter_id` without being laid out relative to it (a
    /// positioned box lifted past static ancestors).
    pub fn lifted_paint_offset(&self, painter_id: NodeId) -> Option<Point<f32>> {
        match self.containing_block() {
            Some(id) if id == painter_id => None,
            None => None,
            Some(_) => Some(hoisted_child_position(self.tree(), painter_id, self.id)),
        }
    }
}

#[inline(always)]
fn position_to_order(pos: Position) -> i32 {
    match pos {
        Position::Static => 0,
        // All positioned descendants with z-index: auto share one paint
        // level (CSS 2.1 Appendix E step 8); the stable sort keeps them in
        // tree order among themselves, above in-flow content and floats.
        Position::Relative | Position::Sticky | Position::Absolute | Position::Fixed => 2,
    }
}
#[inline(always)]
fn float_to_order(pos: Float) -> i32 {
    match pos {
        Float::None => 0,
        _ => 1,
    }
}

/// Paint sort key: (paint level, order-modified position). Positioned
/// (z-index: auto) and stacking context roots (e.g. transforms, opacity)
/// paint above in-flow content at paint level 2 (CSS 2.1 Appendix E step 8 & CSS Transforms);
/// within a level the stable sort preserves (order-modified) document order.
#[inline(always)]
fn node_to_paint_order(node: &Node, is_flex_or_grid: bool) -> (i32, i32) {
    let Some(style) = node.primary_styles() else {
        return (0, 0);
    };
    let position = style.clone_position();
    let is_sc_root = node.is_stacking_context_root(is_flex_or_grid);
    let is_stacked = position != Position::Static || is_sc_root;

    if is_flex_or_grid {
        match position {
            Position::Absolute | Position::Fixed => (2, 0),
            _ if is_stacked => (2, style.clone_order()),
            Position::Static => (0, style.clone_order()),
            _ => (2, style.clone_order()),
        }
    } else if is_stacked {
        (2, 0)
    } else {
        (
            position_to_order(position) + float_to_order(style.clone_float()),
            0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribute, BaseDocument, DocumentConfig, qual_name};
    use blitz_traits::shell::{ColorScheme, Viewport};

    fn make_test_doc() -> (BaseDocument, NodeId) {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(
            qual_name!("body"),
            vec![Attribute {
                name: qual_name!("style"),
                value: "margin: 0; width: 800px; height: 600px;".to_string(),
            }],
        );
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);
        (doc, body)
    }

    fn create_styled_div(doc: &mut BaseDocument, style: &str) -> NodeId {
        let full_style = if style.contains("display:") {
            style.to_string()
        } else {
            format!("display: block; {style}")
        };
        let mut mutator = doc.mutate();
        mutator.create_element(
            qual_name!("div"),
            vec![Attribute {
                name: qual_name!("style"),
                value: full_style,
            }],
        )
    }

    #[test]
    fn static_transformed_after_absolute_auto_z_paints_above() {
        // a. Static transformed element declared AFTER an absolute auto-z element paints above it (DOM order tie-break at level 2).
        let (mut doc, body) = make_test_doc();
        let container =
            create_styled_div(&mut doc, "position: relative; width: 400px; height: 400px;");
        let abs_child =
            create_styled_div(&mut doc, "position: absolute; width: 100px; height: 100px;");
        let transformed_child = create_styled_div(
            &mut doc,
            "position: static; transform: translate(10px, 10px); width: 100px; height: 100px;",
        );

        {
            let mut mutator = doc.mutate();
            mutator.append_children(container, &[abs_child, transformed_child]);
            mutator.append_children(body, &[container]);
        }

        doc.resolve(0.0);

        let paint_children = doc.nodes[container].paint_children.borrow();
        let list = paint_children
            .as_deref()
            .expect("paint_children must be present");
        assert_eq!(&list[..], &[abs_child, transformed_child]);
    }

    #[test]
    fn static_transformed_before_absolute_auto_z_paints_below() {
        // b. Static transformed element declared BEFORE an absolute auto-z element paints below it (DOM order tie-break at level 2).
        let (mut doc, body) = make_test_doc();
        let container =
            create_styled_div(&mut doc, "position: relative; width: 400px; height: 400px;");
        let transformed_child = create_styled_div(
            &mut doc,
            "position: static; transform: translate(10px, 10px); width: 100px; height: 100px;",
        );
        let abs_child =
            create_styled_div(&mut doc, "position: absolute; width: 100px; height: 100px;");

        {
            let mut mutator = doc.mutate();
            mutator.append_children(container, &[transformed_child, abs_child]);
            mutator.append_children(body, &[container]);
        }

        doc.resolve(0.0);

        let paint_children = doc.nodes[container].paint_children.borrow();
        let list = paint_children
            .as_deref()
            .expect("paint_children must be present");
        assert_eq!(&list[..], &[transformed_child, abs_child]);
    }

    #[test]
    fn ordinary_static_remains_below_positioned_auto() {
        // c. Ordinary static non-transformed element remains below positioned auto descendants (level 0 vs level 2).
        let (mut doc, body) = make_test_doc();
        let container =
            create_styled_div(&mut doc, "position: relative; width: 400px; height: 400px;");
        let abs_child =
            create_styled_div(&mut doc, "position: absolute; width: 100px; height: 100px;");
        let static_child =
            create_styled_div(&mut doc, "position: static; width: 100px; height: 100px;");

        {
            let mut mutator = doc.mutate();
            // Declared in DOM order: abs_child first, static_child second
            mutator.append_children(container, &[abs_child, static_child]);
            mutator.append_children(body, &[container]);
        }

        doc.resolve(0.0);

        let paint_children = doc.nodes[container].paint_children.borrow();
        let list = paint_children
            .as_deref()
            .expect("paint_children must be present");
        // Static child (paint level 0) must sort before absolute child (paint level 2)
        assert_eq!(&list[..], &[static_child, abs_child]);
    }

    #[test]
    fn atomic_effects_and_transforms_receive_paint_level_2() {
        // d. `opacity < 1.0`, `scale`, `rotate`, `translate` all receive paint level 2.
        let (mut doc, body) = make_test_doc();
        let container =
            create_styled_div(&mut doc, "position: relative; width: 400px; height: 400px;");
        let static_normal =
            create_styled_div(&mut doc, "position: static; width: 50px; height: 50px;");
        let opacity_child = create_styled_div(&mut doc, "opacity: 0.5; width: 50px; height: 50px;");
        let scale_child = create_styled_div(&mut doc, "scale: 2; width: 50px; height: 50px;");
        let rotate_child = create_styled_div(&mut doc, "rotate: 45deg; width: 50px; height: 50px;");
        let translate_child =
            create_styled_div(&mut doc, "translate: 10px 20px; width: 50px; height: 50px;");

        {
            let mut mutator = doc.mutate();
            mutator.append_children(
                container,
                &[
                    opacity_child,
                    scale_child,
                    rotate_child,
                    translate_child,
                    static_normal,
                ],
            );
            mutator.append_children(body, &[container]);
        }

        doc.resolve(0.0);

        // Verify individual paint orders
        assert_eq!(
            node_to_paint_order(&doc.nodes[opacity_child], false),
            (2, 0)
        );
        assert_eq!(node_to_paint_order(&doc.nodes[scale_child], false), (2, 0));
        assert_eq!(node_to_paint_order(&doc.nodes[rotate_child], false), (2, 0));
        assert_eq!(
            node_to_paint_order(&doc.nodes[translate_child], false),
            (2, 0)
        );
        assert_eq!(
            node_to_paint_order(&doc.nodes[static_normal], false),
            (0, 0)
        );

        let paint_children = doc.nodes[container].paint_children.borrow();
        let list = paint_children
            .as_deref()
            .expect("paint_children must be present");
        // static_normal at level 0 paints first, followed by the level 2 items in their DOM order
        assert_eq!(
            &list[..],
            &[
                static_normal,
                opacity_child,
                scale_child,
                rotate_child,
                translate_child,
            ]
        );
    }

    #[test]
    fn flex_items_with_order_sort_correctly_in_stacked_bucket() {
        // e. Flex items with `order` sort correctly within the stacked bucket.
        let (mut doc, body) = make_test_doc();
        let flex_container =
            create_styled_div(&mut doc, "display: flex; width: 400px; height: 400px;");
        let item_order_3 = create_styled_div(
            &mut doc,
            "position: relative; order: 3; width: 50px; height: 50px;",
        );
        let item_order_1 = create_styled_div(
            &mut doc,
            "position: relative; order: 1; width: 50px; height: 50px;",
        );
        let item_static_order_5 = create_styled_div(
            &mut doc,
            "position: static; order: 5; width: 50px; height: 50px;",
        );
        let item_order_2 = create_styled_div(
            &mut doc,
            "position: relative; order: 2; width: 50px; height: 50px;",
        );

        {
            let mut mutator = doc.mutate();
            mutator.append_children(
                flex_container,
                &[
                    item_order_3,
                    item_order_1,
                    item_static_order_5,
                    item_order_2,
                ],
            );
            mutator.append_children(body, &[flex_container]);
        }

        doc.resolve(0.0);

        assert_eq!(node_to_paint_order(&doc.nodes[item_order_1], true), (2, 1));
        assert_eq!(node_to_paint_order(&doc.nodes[item_order_2], true), (2, 2));
        assert_eq!(node_to_paint_order(&doc.nodes[item_order_3], true), (2, 3));
        assert_eq!(
            node_to_paint_order(&doc.nodes[item_static_order_5], true),
            (0, 5)
        );

        let paint_children = doc.nodes[flex_container].paint_children.borrow();
        let list = paint_children
            .as_deref()
            .expect("paint_children must be present");
        // Level 0 (static, order 5) paints first, then Level 2 sorted by order (1, 2, 3)
        assert_eq!(
            &list[..],
            &[
                item_static_order_5,
                item_order_1,
                item_order_2,
                item_order_3
            ]
        );
    }

    #[test]
    fn static_element_raw_z_index_does_not_hoist() {
        // f. Static element with specified raw z-index (e.g. `z-index: 10`) does NOT hoist and remains effective z-index 0.
        let (mut doc, body) = make_test_doc();
        let container = create_styled_div(
            &mut doc,
            "position: relative; z-index: 0; width: 400px; height: 400px;",
        );
        let static_z10 = create_styled_div(
            &mut doc,
            "position: static; z-index: 10; width: 50px; height: 50px;",
        );
        let relative_z5 = create_styled_div(
            &mut doc,
            "position: relative; z-index: 5; width: 50px; height: 50px;",
        );

        {
            let mut mutator = doc.mutate();
            mutator.append_children(container, &[static_z10, relative_z5]);
            mutator.append_children(body, &[container]);
        }

        doc.resolve(0.0);

        // Verify z-index semantics
        assert_eq!(doc.nodes[static_z10].z_index(), 10);
        assert_eq!(doc.nodes[static_z10].effective_z_index(false), 0);
        assert!(!doc.nodes[static_z10].is_stacking_context_root(false));

        assert_eq!(doc.nodes[relative_z5].z_index(), 5);
        assert_eq!(doc.nodes[relative_z5].effective_z_index(false), 5);
        assert!(doc.nodes[relative_z5].is_stacking_context_root(false));

        // For flex items, static z-index does apply
        assert_eq!(doc.nodes[static_z10].effective_z_index(true), 10);
        assert!(doc.nodes[static_z10].is_stacking_context_root(true));

        // static_z10 must NOT be hoisted, while relative_z5 MUST be hoisted to container's stacking context
        let paint_children = doc.nodes[container].paint_children.borrow();
        let list = paint_children
            .as_deref()
            .expect("paint_children must be present");
        assert!(list.contains(&static_z10));
        assert!(!list.contains(&relative_z5));

        let sc = doc.nodes[container]
            .stacking_context
            .as_ref()
            .expect("container has stacking context");
        assert!(!sc.children.iter().any(|c| c.node_id == static_z10));
        assert!(sc.children.iter().any(|c| c.node_id == relative_z5));
    }

    #[test]
    fn positioned_element_with_valid_z_index_hoists() {
        // g. Positioned element with valid non-zero z-index hoists to enclosing stacking context.
        let (mut doc, body) = make_test_doc();
        let container = create_styled_div(
            &mut doc,
            "position: relative; z-index: 0; width: 400px; height: 400px;",
        );
        let non_sc_wrapper =
            create_styled_div(&mut doc, "position: static; width: 200px; height: 200px;");
        let hoisted_child = create_styled_div(
            &mut doc,
            "position: relative; z-index: 8; width: 50px; height: 50px;",
        );

        {
            let mut mutator = doc.mutate();
            mutator.append_children(non_sc_wrapper, &[hoisted_child]);
            mutator.append_children(container, &[non_sc_wrapper]);
            mutator.append_children(body, &[container]);
        }

        doc.resolve(0.0);

        assert_eq!(doc.nodes[hoisted_child].effective_z_index(false), 8);
        assert!(doc.nodes[hoisted_child].is_stacking_context_root(false));

        // hoisted_child is hoisted to container's stacking context
        let sc = doc.nodes[container]
            .stacking_context
            .as_ref()
            .expect("container has stacking context");
        assert!(
            sc.children
                .iter()
                .any(|c| c.node_id == hoisted_child && c.z_index == 8)
        );
    }
}
