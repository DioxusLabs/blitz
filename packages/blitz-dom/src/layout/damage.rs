use blitz_traits::node_id::NodeId;
#[cfg(any(feature = "svg-usvg", feature = "svg-native"))]
use markup5ever::local_name;
use stylo_taffy::CopyStyleGetters;

use crate::document::PendingImage;
use crate::net::ResourceHandler;
use crate::node::NodeFlags;
use crate::stylo::BlitzNode;
use crate::tree::NodeTree;
use crate::{
    BaseDocument, net::ImageHandler, node::ImageResourceData, node::Status, util::ImageLayerKind,
};
use style::matching::StyleChange;
use style::properties::ComputedValues;
use style::properties::generated::longhands::position::computed_value::T as Position;
use style::selector_parser::{PseudoElement, RestyleDamage};
use style::shared_lock::StylesheetGuards;
use style::url::ComputedUrl;
use style::values::generics::image::Image as StyloImage;
use style::values::specified::align::AlignFlags;
use style::values::specified::box_::DisplayInside;
use style::values::specified::box_::DisplayOutside;
use thin_vec::ThinVec;

// Blitz-specific damage bits, in increasing order of severity above Servo's
// `RestyleDamage::RELAYOUT` (0b1111).

pub(crate) const ONLY_RELAYOUT: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_0000_1000);

/// The node's `order` changed: its flex/grid container must re-collect its
/// `layout_children` (which sorts them). Consumed by the container in
/// `propagate_damage_flags`, which marks itself `CONSTRUCT_BOX` without
/// forwarding that further up. Deliberately not part of `ALL_DAMAGE`.
pub(crate) const REORDER_CHILDREN: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_0001_0000);

pub(crate) const CONSTRUCT_BOX: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_0010_0000);
pub(crate) const CONSTRUCT_FC: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_0100_0000);
pub(crate) const CONSTRUCT_DESCENDENT: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_1000_0000);

pub(crate) const ALL_DAMAGE: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_1110_1111);

impl BaseDocument {
    /// Union `RestyleDamage` up the tree and clear the layout caches of every
    /// node whose subtree needs relayout.
    ///
    /// Damage is stored on (styled) DOM nodes, so this pass walks the DOM tree
    /// (`children` + `::before`/`::after`): `display:contents` nodes and the
    /// inline descendants of inline roots carry damage but are not layout
    /// children. Owned anonymous boxes are refreshed through `anonymous_blocks`,
    /// without revisiting their DOM children. Damage inside an anonymous box
    /// also invalidates its cache by walking `layout_parent` upward.
    pub(crate) fn propagate_damage_flags(&mut self, node_id: NodeId) -> RestyleDamage {
        let own_damage = if let Some(data) = self.nodes[node_id]
            .try_stylo_element_data_mut()
            .and_then(|s| s.get_mut())
        {
            data.damage
        } else {
            return RestyleDamage::empty();
        };
        let mut damage = own_damage;

        // Skip subtrees which contain no damage. Anonymous nodes are never
        // skipped themselves because damage marking walks the DOM parent
        // chain, which bypasses anonymous boxes: a damaged node's flagged
        // ancestors may reach it only through an unflagged anonymous wrapper.
        {
            let node = &self.nodes[node_id];
            if damage.is_empty() && !node.has_damaged_descendants() && !node.is_anonymous() {
                return RestyleDamage::empty();
            }
        }

        let mut damage_from_children = RestyleDamage::empty();
        let children = std::mem::take(&mut self.nodes[node_id].children);
        for child in children.iter() {
            damage_from_children |= self.propagate_damage_flags(*child);
        }
        if let Some(before_id) = self.nodes[node_id].before() {
            damage_from_children |= self.propagate_damage_flags(before_id);
        }
        if let Some(after_id) = self.nodes[node_id].after() {
            damage_from_children |= self.propagate_damage_flags(after_id);
        }

        // A child's `order` changed: this container re-collects (and so re-sorts)
        // its layout children. Only the direct parent consumes the flag, and the
        // resulting `CONSTRUCT_BOX` is not forwarded further up: the container's
        // own box is unchanged, so ancestors need only `RELAYOUT` (always set
        // alongside `REORDER_CHILDREN`) plus `CONSTRUCT_DESCENDENT` so that a
        // traversal gated on it still reaches this container.
        let reorder = damage_from_children.contains(REORDER_CHILDREN)
            && matches!(
                self.nodes[node_id].display_constructed_as().inside(),
                DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
            );
        damage_from_children.remove(REORDER_CHILDREN);
        damage |= damage_from_children;

        // Put children back
        self.nodes[node_id].children = children;

        if damage.contains(CONSTRUCT_BOX) {
            damage.insert(RestyleDamage::RELAYOUT);
        }

        // Compute damage to propagate to parent
        let mut damage_for_parent = damage; // & RestyleDamage::RELAYOUT;

        if reorder {
            damage.insert(CONSTRUCT_BOX);
            damage_for_parent.insert(CONSTRUCT_DESCENDENT);
        }

        // A usvg-rendered inline `<svg>` is a snapshot of its subtree (with
        // `currentColor` resolved) taken during box construction, so it must be
        // rebuilt whenever the style of the `<svg>` or any descendant changes.
        //
        // A natively rendered one paints from the live DOM: its descendants have
        // no boxes, so their damage (most SVG properties are `affects = "layout"`
        // in stylo) must not relayout the HTML ancestors. Only the root's own
        // damage and a repaint cross the `<svg>` boundary.
        #[cfg(any(feature = "svg-usvg", feature = "svg-native"))]
        if self.nodes[node_id]
            .data
            .is_element_with_tag_name(&local_name!("svg"))
            && self.nodes[node_id]
                .element_data()
                .is_some_and(|el| el.name.ns == markup5ever::ns!(svg))
        {
            if self.native_svg {
                damage = own_damage | (damage_from_children & RestyleDamage::REPAINT);
                if damage.contains(CONSTRUCT_BOX) {
                    damage.insert(RestyleDamage::RELAYOUT);
                }
                damage_for_parent = damage;
            } else if !damage.is_empty() {
                damage.insert(CONSTRUCT_BOX);
            }
        }

        // Reconstruction replaces the anonymous boxes with freshly styled ones.
        if !own_damage.is_empty() && !damage.intersects(CONSTRUCT_BOX | CONSTRUCT_FC) {
            let anonymous_damage = self.refresh_anonymous_block_styles(node_id);
            damage |= anonymous_damage;
            damage_for_parent |= anonymous_damage;
        }

        #[cfg(feature = "svg-native")]
        let native_svg_descendant = self.native_svg
            && self.nodes[node_id].element_data().is_some_and(|el| {
                el.name.ns == markup5ever::ns!(svg) && el.svg_root_data().is_none()
            });

        let node = &mut self.nodes[node_id];

        // If the node or any of it's children have been mutated or their layout styles
        // have changed, then we should clear it's layout cache.
        let mut invalidate_anonymous_ancestors = false;
        if damage.intersects(ONLY_RELAYOUT | CONSTRUCT_BOX) {
            node.invalidate_layout_cache();
            invalidate_anonymous_ancestors = true;
            damage.remove(ONLY_RELAYOUT);
        }

        // Store damage for current node. Inside a natively rendered `<svg>`
        // (below its root) SVG layout needs each element's own damage, and
        // finds damaged descendants through the damaged-descendants flag.
        #[cfg(feature = "svg-native")]
        let damage = if native_svg_descendant {
            own_damage
        } else {
            damage
        };
        node.set_damage(damage);

        // Anonymous boxes between this node and its nearest element ancestor
        // are not visited by the DOM walk, so invalidate them here by walking
        // `layout_parent`. Stop at the first non-anonymous node: elements are
        // DOM ancestors and clear themselves when RELAYOUT reaches them.
        //
        // The chain is always usable: anonymous blocks are only freed by the
        // reconstruct branch of `resolve_layout_children` (which immediately
        // re-collects and resets `layout_parent` for every child it visits,
        // recursing through the fresh anonymous blocks which are born with
        // `ALL_DAMAGE`) and by node removal (the subtree leaves the document).
        // So when this pass runs, a node's `layout_parent` chain is either
        // current or owned by a container which reconstructs this frame. A
        // stale key for a freed block yields `None` (slab keys are versioned).
        if invalidate_anonymous_ancestors {
            let mut current = self.nodes[node_id].layout_parent.get();
            while let Some(ancestor) = current.and_then(|id| self.nodes.get_mut(id)) {
                if !ancestor.is_anonymous() {
                    break;
                }
                ancestor.invalidate_layout_cache();
                current = ancestor.layout_parent.get();
            }
        }

        // let _is_fc_root = node
        //     .primary_styles()
        //     .map(|s| is_fc_root(&s))
        //     .unwrap_or(false);

        // if damage.contains(CONSTRUCT_BOX) {
        //     // damage_for_parent.insert(CONSTRUCT_FC | CONSTRUCT_DESCENDENT);
        //     damage_for_parent.insert(CONSTRUCT_BOX);
        // }

        // if damage.contains(CONSTRUCT_FC) {
        //     damage_for_parent.insert(CONSTRUCT_DESCENDENT);
        //     // if !is_fc_root {
        //     damage_for_parent.insert(CONSTRUCT_FC);
        //     // }
        // }

        // Propagate damage to parent
        damage_for_parent
    }

    /// Refresh owned anonymous boxes without revisiting their DOM children.
    fn refresh_anonymous_block_styles(&mut self, node_id: NodeId) -> RestyleDamage {
        // Skip owners with no anonymous boxes to refresh.
        if self.nodes[node_id].anonymous_blocks.is_empty() {
            return RestyleDamage::empty();
        }

        // Cascade once from the owner, sharing the result across its anonymous boxes.
        let style = {
            let Some(parent_style) = self.nodes[node_id].primary_styles() else {
                return RestyleDamage::empty();
            };
            let read_guard = self.guard.read();
            let guards = StylesheetGuards::same(&read_guard);
            self.stylist.style_for_anonymous::<BlitzNode>(
                &guards,
                &PseudoElement::ServoAnonymousBox,
                &parent_style,
            )
        };

        // Take the ownership list so we can mutate nodes without copying it.
        let anonymous_blocks = std::mem::take(&mut self.nodes[node_id].anonymous_blocks);
        let mut damage_for_parent = RestyleDamage::empty();
        for &anonymous_id in &anonymous_blocks {
            let (mut damage, changed) = {
                // Skip boxes whose node, style data, or previous style is unavailable.
                let Some(node) = self.nodes.get_mut(anonymous_id) else {
                    continue;
                };
                let Some(mut data) = node.try_stylo_element_data_mut().and_then(|s| s.get_mut())
                else {
                    continue;
                };
                let Some(old_style) = data.styles.primary.as_ref() else {
                    continue;
                };

                // Compute precise damage, retaining the old style allocation if unchanged.
                let diff = RestyleDamage::compute_style_difference::<BlitzNode>(old_style, &style);
                let changed = matches!(diff.change, StyleChange::Changed { .. });
                if changed {
                    data.styles.primary = Some(style.clone());
                    data.set_restyled();
                }
                (data.damage | diff.damage, changed)
            };

            // Refresh nested owned boxes unless reconstruction will replace them.
            if changed && !damage.intersects(CONSTRUCT_BOX | CONSTRUCT_FC) {
                damage |= self.refresh_anonymous_block_styles(anonymous_id);
            }

            // Reconstruction also requires relayout; propagate all damage to the owner.
            if damage.contains(CONSTRUCT_BOX) {
                damage.insert(RestyleDamage::RELAYOUT);
            }
            damage_for_parent |= damage;

            // Invalidate cached layout and consume only the relayout bit.
            let node = &mut self.nodes[anonymous_id];
            if damage.intersects(ONLY_RELAYOUT | CONSTRUCT_BOX) {
                node.invalidate_layout_cache();
                damage.remove(ONLY_RELAYOUT);
            }

            // Store remaining damage and mark the ancestor path when needed.
            node.set_damage(damage);
            if !damage.is_empty() {
                node.mark_damaged();
            }
        }

        // Restore the ownership list and return the combined damage.
        self.nodes[node_id].anonymous_blocks = anonymous_blocks;
        damage_for_parent
    }

    /// Mark every node in the document with `ALL_DAMAGE` (non-incremental
    /// mode). Iterates the node slotmap directly rather than walking the tree,
    /// which is cheaper and also reaches pseudo-elements and anonymous boxes
    /// without special-casing them. Detached nodes get marked too, which is
    /// harmless: they are reconstructed on re-attachment anyway.
    pub(crate) fn mark_all_damaged(&mut self) {
        for (_, node) in self.nodes.iter_mut() {
            node.insert_damage(ALL_DAMAGE);
        }
    }

    /// Clear damage and the `damaged_descendants`/`dirty_descendants` flags
    /// on all nodes which may carry them, using the `damaged_descendants`
    /// flags to skip clean subtrees (mirroring `propagate_damage_flags`).
    ///
    /// Every node is visited exactly once: DOM nodes through their parent's
    /// `children`, pseudo-elements through their owner's `before`/`after`,
    /// anonymous boxes through their owner's `anonymous_blocks`. An anonymous
    /// box's `children` are DOM nodes already reached through its owner, so
    /// they are not recursed into.
    pub(crate) fn clear_damage_and_dirty_flags(&mut self, node_id: NodeId) {
        // Anonymous boxes can be freed during construction while still
        // listed in their owner's `anonymous_blocks`.
        let Some(node) = self.nodes.get_mut(node_id) else {
            return;
        };
        let is_anonymous = node.is_anonymous();
        let has_damage = node.damage().is_some_and(|d| !d.is_empty());
        if !has_damage && !node.has_damaged_descendants() && !is_anonymous {
            return;
        }
        let anonymous_blocks = std::mem::take(&mut node.anonymous_blocks);
        let children = std::mem::take(&mut node.children);
        let (before, after) = (node.before(), node.after());

        for anon_id in anonymous_blocks.iter() {
            self.clear_damage_and_dirty_flags(*anon_id);
        }
        if !is_anonymous {
            for child in children.iter() {
                self.clear_damage_and_dirty_flags(*child);
            }
        }
        if let Some(before_id) = before {
            self.clear_damage_and_dirty_flags(before_id);
        }
        if let Some(after_id) = after {
            self.clear_damage_and_dirty_flags(after_id);
        }

        let node = &mut self.nodes[node_id];
        node.anonymous_blocks = anonymous_blocks;
        node.children = children;
        node.clear_damage_mut();
        node.unset_damaged_descendants();
        node.unset_dirty_descendants();
    }
}

// fn is_fc_root(style: &ComputedValues) -> bool {
//     let display = style.clone_display();
//     let display_inside = display.inside();

//     match display_inside {
//         DisplayInside::Flow => {
//             // Depends on parent context
//             false
//         }

//         DisplayInside::None => true,
//         DisplayInside::FlowRoot => true,
//         DisplayInside::Flex => true,
//         DisplayInside::Grid => true,
//         DisplayInside::Table => true,
//         DisplayInside::TableCell => true,

//         DisplayInside::Contents => false,
//         DisplayInside::TableRowGroup => false,
//         DisplayInside::TableColumn => false,
//         DisplayInside::TableColumnGroup => false,
//         DisplayInside::TableHeaderGroup => false,
//         DisplayInside::TableFooterGroup => false,
//         DisplayInside::TableRow => false,
//     }
// }

pub(crate) fn compute_layout_damage(old: &ComputedValues, new: &ComputedValues) -> RestyleDamage {
    let box_tree_needs_rebuild = || {
        let old_box = old.get_box();
        let new_box = new.get_box();

        if old_box.display != new_box.display
            || old_box.float != new_box.float
            || old_box.position != new_box.position
            || old_box.contain != new_box.contain
            || old.clone_visibility() != new.clone_visibility()
        {
            return true;
        }

        if old.get_font() != new.get_font() {
            return true;
        }

        if new_box.display.outside() == DisplayOutside::Block
            && new_box.display.inside() == DisplayInside::Flow
        {
            let alignment_establishes_new_block_formatting_context = |style: &ComputedValues| {
                style.get_position().align_content.primary() != AlignFlags::NORMAL
            };

            let old_column = old.get_column();
            let new_column = new.get_column();
            if old_box.overflow_x.is_scrollable() != new_box.overflow_x.is_scrollable()
                || old_column.is_multicol() != new_column.is_multicol()
                || old_column.column_span != new_column.column_span
                || alignment_establishes_new_block_formatting_context(old)
                    != alignment_establishes_new_block_formatting_context(new)
            {
                return true;
            }
        }

        if old_box.display.is_list_item() {
            let old_list = old.get_list();
            let new_list = new.get_list();
            if old_list.list_style_position != new_list.list_style_position
                || old_list.list_style_image != new_list.list_style_image
                || (new_list.list_style_image == StyloImage::None
                    && old_list.list_style_type != new_list.list_style_type)
            {
                return true;
            }
        }

        new.is_pseudo_style() && old.get_counters().content != new.get_counters().content
    };

    let text_shaping_needs_recollect = || {
        if old.clone_direction() != new.clone_direction()
            || old.clone_unicode_bidi() != new.clone_unicode_bidi()
        {
            return true;
        }

        let old_text = old.get_inherited_text();
        let new_text = new.get_inherited_text();
        !std::ptr::eq(old_text, new_text)
            && (old_text.white_space_collapse != new_text.white_space_collapse
                || old_text.text_transform != new_text.text_transform
                || old_text.word_break != new_text.word_break
                || old_text.line_break != new_text.line_break
                || old_text.overflow_wrap != new_text.overflow_wrap
                || old_text.letter_spacing != new_text.letter_spacing
                || old_text.word_spacing != new_text.word_spacing
                || old_text.text_rendering != new_text.text_rendering)
    };

    // Table layout bakes the sizes of the table and its internal boxes into the table
    // context when the table is constructed.
    let table_needs_rebuild = || {
        matches!(
            new.get_box().display.inside(),
            DisplayInside::Table
                | DisplayInside::TableRowGroup
                | DisplayInside::TableColumn
                | DisplayInside::TableColumnGroup
                | DisplayInside::TableHeaderGroup
                | DisplayInside::TableFooterGroup
                | DisplayInside::TableRow
                | DisplayInside::TableCell
        ) && (old.get_position() != new.get_position()
            || old.get_padding() != new.get_padding()
            || old.get_border() != new.get_border())
    };

    #[allow(
        clippy::if_same_then_else,
        reason = "these branches will soon be different"
    )]
    if box_tree_needs_rebuild() {
        ALL_DAMAGE
    } else if text_shaping_needs_recollect() {
        ALL_DAMAGE
    } else if table_needs_rebuild() {
        ALL_DAMAGE
    } else if old.get_position().order != new.get_position().order
        // `position` is unchanged here (else the box tree would be rebuilt), so
        // checking the new style suffices. Out-of-flow children are not flex/grid
        // items: `Node::order()` keys them as 0 regardless of `order`.
        && !matches!(
            new.get_box().position,
            Position::Absolute | Position::Fixed
        )
    {
        RestyleDamage::RELAYOUT | REORDER_CHILDREN
    } else {
        // This element needs to be laid out again, but does not have any damage to
        // its box. In the future, we will distinguish between types of damage to the
        // fragment as well.
        RestyleDamage::RELAYOUT
    }
}

/// Stable-sort a flex/grid container's freshly constructed `layout_children`
/// (in document order) by `order`. Skips the sort when every child has the
/// default `order` (0).
pub(crate) fn sort_layout_children_by_order(
    nodes: &NodeTree,
    layout_children: &mut ThinVec<NodeId>,
) {
    if layout_children.iter().all(|id| nodes[*id].order() == 0) {
        return;
    }
    layout_children.sort_by_cached_key(|id| nodes[*id].order());
}

impl BaseDocument {
    pub(crate) fn invalidate_inline_contexts(&mut self) {
        let scale = self.viewport.scale();

        let font_ctx = &self.font_ctx;
        let layout_ctx = &mut self.layout_ctx;

        let mut anon_nodes = Vec::new();

        for (_, node) in self.nodes.iter_mut() {
            if !(node.flags.contains(NodeFlags::IS_IN_DOCUMENT)) {
                continue;
            }

            let Some(element) = node.data.downcast_element_mut() else {
                continue;
            };

            if element.inline_layout_data.is_some() {
                if node.is_anonymous() {
                    anon_nodes.push(node.id);
                } else {
                    node.insert_damage(ALL_DAMAGE);
                }
            } else if let Some(input) = element.text_input_data_mut() {
                input.set_scale(scale);
                // A textarea's text is laid out again once layout knows its width.
                if !input.is_multiline {
                    let mut font_ctx = font_ctx.lock().unwrap();
                    input.editor.refresh_layout(&mut font_ctx, layout_ctx);
                }
                node.insert_damage(ONLY_RELAYOUT);
            }
        }

        for node_id in anon_nodes {
            if let Some(parent_id) = *(self.nodes[node_id].layout_parent.get_mut()) {
                self.nodes[parent_id].insert_damage(ALL_DAMAGE);
            }
        }

        // Native SVG text is shaped during SVG layout: lay out each root again.
        #[cfg(feature = "svg-native")]
        for &root in &self.svg_roots {
            if let Some(crate::node::SpecialElementData::SvgRoot(data)) = self
                .nodes
                .get_mut(root)
                .and_then(|node| node.element_data_mut())
                .map(|el| &mut el.special_data)
            {
                data.layout = None;
            }
        }
    }

    /// Flush the image layers of nodes whose style changed during the last
    /// style traversal (or whose pseudo-element boxes were (re)constructed).
    pub(crate) fn flush_pending_style_images(&mut self) {
        let mut pending = std::mem::take(&mut self.pending_style_image_nodes);
        pending.sort_unstable();
        pending.dedup();
        for node_id in pending {
            // Anonymous boxes (including pseudo-elements) can be removed from
            // the slab between queueing and flushing; skip stale IDs.
            if !self.nodes.contains_key(node_id) {
                continue;
            }
            self.flush_image_layers_from_style(node_id, ImageLayerKind::Background);
            self.flush_image_layers_from_style(node_id, ImageLayerKind::Mask);
        }
    }

    /// Flush a CSS image layer list (`background-image` or `mask-image`) from style
    /// to dedicated storage on the node, fetching any images which are not yet loaded.
    fn flush_image_layers_from_style(&mut self, node_id: NodeId, kind: ImageLayerKind) {
        let doc_id = self.id();
        let node = self.nodes.get_mut(node_id).unwrap();
        // Clone the primary style `Arc` into an owned value so the immutable
        // borrow of `node` (held by the stylo element data guard) is released
        // before we take a mutable borrow of `node.data` below.
        let style = {
            let stylo_element_data = node.try_stylo_element_data().and_then(|s| s.get());
            let primary_styles = stylo_element_data
                .as_ref()
                .and_then(|data| data.styles.get_primary());
            let Some(style) = primary_styles else {
                return;
            };
            style.clone()
        };
        let Some(elem) = node.data.downcast_element_mut() else {
            return;
        };

        let (style_images, elem_images) = match kind {
            ImageLayerKind::Background => (
                &style.get_background().background_image.0,
                &mut elem.background_images,
            ),
            ImageLayerKind::Mask => (&style.get_svg().mask_image.0, &mut elem.mask_images),
        };

        let len = style_images.len();
        elem_images.resize(len, None);

        for idx in 0..len {
            let style_image = &style_images[idx];
            let new_image = match style_image {
                StyloImage::Url(ComputedUrl::Valid(new_url)) => {
                    let old_image = elem_images[idx].as_ref();
                    let old_image_url = old_image.map(|data| &data.url);
                    if old_image_url.is_some_and(|old_url| **new_url == **old_url) {
                        continue;
                    }

                    // Check cache first
                    let url_str = new_url.as_str();
                    if let Some(cached_image) = self.image_cache.get(url_str) {
                        #[cfg(feature = "tracing")]
                        tracing::info!("Loading image {url_str} from cache");
                        Some(ImageResourceData {
                            url: new_url.clone(),
                            status: Status::Ok,
                            image: cached_image.clone(),
                        })
                    } else if let Some(pending) = self.pending_images.get_mut(url_str) {
                        // Image is already being fetched, queue this node
                        #[cfg(feature = "tracing")]
                        tracing::info!("Image {url_str} already pending, queueing node {node_id}");
                        let waiting = (node_id, kind.image_type(idx));
                        if !pending.waiters.contains(&waiting) {
                            pending.waiters.push(waiting);
                        }
                        Some(ImageResourceData::new(new_url.clone()))
                    } else {
                        // Start fetch and track as pending
                        #[cfg(feature = "tracing")]
                        tracing::info!("Fetching image {url_str}");
                        let handler = ResourceHandler::new(
                            self.tx.clone(),
                            doc_id,
                            None, // Don't pass node_id, we'll handle via pending_images
                            (**new_url).clone(),
                            self.shell_provider.clone(),
                            ImageHandler::new(kind.image_type(idx), self.font_ctx.clone()),
                        );
                        self.pending_images.insert(
                            url_str.to_string(),
                            PendingImage {
                                request_id: handler.request_id(),
                                waiters: vec![(node_id, kind.image_type(idx))],
                            },
                        );

                        self.net_provider.fetch(
                            doc_id,
                            crate::net::stamped_request(
                                (**new_url).clone(),
                                self.abort_signal.as_ref(),
                            ),
                            Box::new(handler),
                        );

                        Some(ImageResourceData::new(new_url.clone()))
                    }
                }
                _ => None,
            };

            // Element will always exist due to resize_with above
            elem_images[idx] = new_image;
        }
    }
}

#[cfg(all(test, any(feature = "svg-usvg", feature = "svg-native")))]
mod tests {
    use super::*;
    use crate::mutator::DocumentMutator;
    use crate::{Attribute, DocumentConfig, qual_name};
    use blitz_traits::shell::{ColorScheme, Viewport};

    fn attr(name: crate::QualName, value: &str) -> Attribute {
        Attribute {
            name,
            value: value.to_string(),
        }
    }

    /// `<html><body><svg width=50 height=50><circle cx=10 r=5/></svg></body></html>`,
    /// resolved once. Returns the document and the ids of `body`, `svg` and `circle`.
    #[cfg(any(feature = "svg-usvg", feature = "svg-native"))]
    fn svg_document(native_svg: bool) -> (BaseDocument, NodeId, NodeId, NodeId) {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(100, 100, 1.0, ColorScheme::Light)),
            native_svg: Some(native_svg),
            ..Default::default()
        });
        let root = doc.root_node().id;
        let mut m = doc.mutate();
        let html = m.create_element(qual_name!("html"), vec![]);
        // `BaseDocument` has no UA stylesheet, so make `body` a block explicitly.
        let body = m.create_element(
            qual_name!("body"),
            vec![attr(qual_name!("style"), "display: block")],
        );
        let svg = m.create_element(
            qual_name!("svg", svg),
            vec![
                attr(qual_name!("width"), "50"),
                attr(qual_name!("height"), "50"),
            ],
        );
        let circle = m.create_element(
            qual_name!("circle", svg),
            vec![attr(qual_name!("cx"), "10"), attr(qual_name!("r"), "5")],
        );
        m.append_children(svg, &[circle]);
        m.append_children(body, &[svg]);
        m.append_children(html, &[body]);
        m.append_children(root, &[html]);
        drop(m);
        doc.resolve_at_time_origin();
        assert!(!doc.nodes[body].cache().is_empty());
        (doc, body, svg, circle)
    }

    /// Apply `mutate`, then run style resolution and damage propagation (but
    /// not layout) so that the resulting damage can be inspected.
    fn propagate(doc: &mut BaseDocument, mutate: impl FnOnce(&mut DocumentMutator<'_>)) {
        mutate(&mut doc.mutate());
        doc.resolve_stylist(0.0);
        let root = doc.root_element().id;
        doc.propagate_damage_flags(root);
    }

    #[cfg(feature = "svg-native")]
    const LAYOUT: RestyleDamage = RestyleDamage::from_bits_retain(
        ONLY_RELAYOUT.bits()
            | CONSTRUCT_BOX.bits()
            | CONSTRUCT_FC.bits()
            | CONSTRUCT_DESCENDENT.bits(),
    );

    #[test]
    #[cfg(feature = "svg-native")]
    fn native_svg_child_damage_stops_at_the_svg_root() {
        let (mut doc, body, svg, circle) = svg_document(true);
        propagate(&mut doc, |m| {
            m.set_attribute(circle, qual_name!("cx"), "20")
        });
        for id in [svg, body] {
            let node = &doc.nodes[id];
            let damage = node.damage().unwrap();
            assert!(damage.contains(RestyleDamage::REPAINT), "{damage:?}");
            assert!(!damage.intersects(LAYOUT), "{damage:?}");
            assert!(!node.cache().is_empty(), "layout cache was invalidated");
        }
    }

    #[test]
    #[cfg(feature = "svg-native")]
    fn native_svg_root_sizing_relayouts_the_page() {
        let (mut doc, body, svg, _) = svg_document(true);
        propagate(&mut doc, |m| {
            m.set_attribute(svg, qual_name!("width"), "80")
        });
        assert!(doc.nodes[body].damage().unwrap().intersects(LAYOUT));
        assert!(doc.nodes[body].cache().is_empty());
    }

    #[test]
    #[cfg(feature = "svg-usvg")]
    fn usvg_svg_child_damage_reconstructs_the_svg() {
        let (mut doc, _, svg, circle) = svg_document(false);
        propagate(&mut doc, |m| {
            m.set_attribute(circle, qual_name!("cx"), "20")
        });
        assert!(doc.nodes[svg].damage().unwrap().contains(CONSTRUCT_BOX));
    }
}
