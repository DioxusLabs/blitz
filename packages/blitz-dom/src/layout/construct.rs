use blitz_traits::node_id::NodeId;
use core::str;
use std::sync::Arc;
use stylo_taffy::CopyStyleGetters;

use markup5ever::{QualName, local_name, ns};
use parley::StyleProperty;
use style::{
    computed_values::position::T as PositionProperty,
    data::ElementData as StyloElementData,
    properties::ComputedValues,
    selector_parser::PseudoElement,
    shared_lock::StylesheetGuards,
    stylist::Stylist,
    values::{
        computed::{Content, ContentItem, Display, Float},
        specified::box_::{DisplayInside, DisplayOutside},
    },
};
use taffy::TableRole;
use thin_vec::ThinVec;

use crate::stylo::BlitzNode;

use crate::{
    BaseDocument, ElementData, Node, NodeData,
    layout::damage::{
        CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC, sort_layout_children_by_order,
    },
    node::{NodeFlags, NodeKind, SpecialElementData, TextInputData, TextLayout},
    qual_name,
    text::parley::stylo_to_parley,
};

use super::{
    damage::ALL_DAMAGE, list::collect_list_item_children, replaced::is_inline_box_element,
    table::build_table_context,
};

const DUMMY_NAME: QualName = qual_name!("div", html);

#[derive(Clone)]
pub(crate) struct ConstructionTask {
    pub(crate) node_id: NodeId,
    pub(crate) data: ConstructionTaskData,
}

pub(crate) struct ConstructionTaskResult {
    pub(crate) node_id: NodeId,
    pub(crate) data: ConstructionTaskResultData,
}

#[derive(Clone)]
pub(crate) enum ConstructionTaskData {
    InlineLayout(Box<TextLayout>),
}

pub(crate) enum ConstructionTaskResultData {
    InlineLayout(Box<TextLayout>),
}

/// Accumulator threaded through layout-child collection.
///
/// `children` is the list of layout children being built up, and
/// `anonymous_block_id` is the currently-open anonymous block container (if
/// any) that wrapping children are being appended to.
#[derive(Default)]
pub(crate) struct LayoutChildren {
    pub(crate) children: ThinVec<NodeId>,
    pub(crate) anonymous_block_id: Option<NodeId>,
    /// The pseudo-element the currently-open anonymous box is styled as.
    pub(crate) anonymous_pseudo: Option<PseudoElement>,
    /// All anonymous blocks created while collecting these layout children.
    ///
    /// These are recorded on the container node so they can be deallocated the
    /// next time it is reconstructed.
    pub(crate) anonymous_blocks: ThinVec<NodeId>,
}

impl LayoutChildren {
    /// Append a single layout child.
    fn push(&mut self, child_id: NodeId, doc: &mut BaseDocument) {
        self.maybe_push_anon_block(doc);
        self.children.push(child_id);
    }

    /// Append all layout children in `slice`.
    fn maybe_push_anon_block(&mut self, doc: &mut BaseDocument) {
        fn block_is_only_whitespace(doc: &BaseDocument, node_id: NodeId) -> bool {
            for child_id in doc.nodes[node_id].children.iter().copied() {
                let child = &doc.nodes[child_id];
                if !child.is_collapsible_whitespace_node() {
                    return false;
                }
            }

            true
        }

        // If anonymous block node only contains whitespace then delete it
        if let Some(anon_id) = self.anonymous_block_id {
            if block_is_only_whitespace(doc, anon_id) {
                // Remove by identity, not pop(): hoisted display:contents
                // children may have been pushed after the anon block.
                if let Some(pos) = self.children.iter().rposition(|id| *id == anon_id) {
                    self.children.remove(pos);
                }
                self.anonymous_blocks.retain(|id| *id != anon_id);
                doc.remove_node_from_tree(anon_id);
            }
        }

        self.anonymous_block_id = None;
        self.anonymous_pseudo = None;
    }

    fn push_wrapped(
        &mut self,
        container_node_id: NodeId,
        child_id: NodeId,
        doc: &mut BaseDocument,
    ) {
        self.push_wrapped_in(
            container_node_id,
            child_id,
            doc,
            PseudoElement::ServoAnonymousBox,
        );
    }

    /// Append `child_id` to the currently-open anonymous box, opening one styled as `pseudo`
    /// (an anonymous block, table row or table cell) if there is none.
    fn push_wrapped_in(
        &mut self,
        container_node_id: NodeId,
        child_id: NodeId,
        doc: &mut BaseDocument,
        pseudo: PseudoElement,
    ) {
        if self.anonymous_pseudo != Some(pseudo) {
            self.maybe_push_anon_block(doc);
            self.create_anonymous_box(container_node_id, doc, pseudo);
        }
        let anon_id = self.anonymous_block_id.unwrap();
        doc.nodes[anon_id].children.push(child_id);
        if pseudo == PseudoElement::ServoAnonymousTable {
            doc.nodes[child_id].layout_parent.set(Some(anon_id));
        }
    }

    fn create_anonymous_box(
        &mut self,
        container_node_id: NodeId,
        doc: &mut BaseDocument,
        pseudo: PseudoElement,
    ) {
        let node_id = new_anonymous_box(doc, container_node_id, pseudo, None);
        self.children.push(node_id);
        self.anonymous_block_id = Some(node_id);
        self.anonymous_pseudo = Some(pseudo);
        self.anonymous_blocks.push(node_id);
    }
}

/// The style of an anonymous box styled as `pseudo` inheriting from `parent_style`, with its
/// `display` replaced by `display` when given
pub(crate) fn anonymous_box_style(
    stylist: &Stylist,
    guards: &StylesheetGuards,
    pseudo: &PseudoElement,
    parent_style: &ComputedValues,
    display: Option<Display>,
) -> style::servo_arc::Arc<ComputedValues> {
    let style = stylist.style_for_anonymous::<BlitzNode>(guards, pseudo, parent_style);
    let Some(display) = display else {
        return style;
    };
    let mut overridden = (*style).clone();
    overridden.mutate_box().set_display(display);
    style::servo_arc::Arc::new(overridden)
}

/// Create an anonymous box styled as `pseudo` (inheriting from `container_node_id`), with its
/// `display` replaced by `display` when given (the UA sheet only knows block-level anonymous
/// tables, but one generated inside inline content is an inline-table)
fn new_anonymous_box(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    pseudo: PseudoElement,
    display: Option<Display>,
) -> NodeId {
    const NAME: QualName = QualName {
        prefix: None,
        ns: ns!(html),
        local: local_name!("div"),
    };
    let node_id = doc.create_node(NodeData::AnonymousBlock(Box::new(ElementData::new(
        NAME,
        Vec::new(),
    ))));

    // Set style data
    let parent_style = doc.nodes[container_node_id].primary_styles().unwrap();
    let read_guard = doc.guard.read();
    let guards = StylesheetGuards::same(&read_guard);
    let style = anonymous_box_style(&doc.stylist, &guards, &pseudo, &parent_style, display);
    let mut stylo_element_data = StyloElementData {
        damage: ALL_DAMAGE,
        ..Default::default()
    };
    drop(parent_style);

    stylo_element_data.styles.primary = Some(style);
    stylo_element_data.set_restyled();

    *doc.nodes[node_id]
        .stylo_element_data_mut()
        .ensure_init_mut() = stylo_element_data;

    if doc.nodes[container_node_id]
        .flags
        .contains(NodeFlags::IS_IN_DOCUMENT)
    {
        doc.nodes[node_id].flags.insert(NodeFlags::IS_IN_DOCUMENT);
    }
    doc.nodes[node_id].parent = Some(container_node_id);
    doc.nodes[node_id]
        .layout_parent
        .set(Some(container_node_id));
    node_id
}

fn push_children_and_pseudos(layout_children: &mut ThinVec<NodeId>, node: &Node) {
    if let Some(before) = node.before() {
        layout_children.push(before);
    }
    layout_children.extend(node.children.iter().copied().filter(|child_id| {
        let child_node = node.with(*child_id);
        child_node.data.kind() != NodeKind::Comment
    }));
    if let Some(after) = node.after() {
        layout_children.push(after);
    }
}

/// Wrapping policy of the nearest non-contents ancestor container. Children
/// hoisted out of display:contents nodes must be wrapped in anonymous blocks
/// exactly as if they were direct children of that container: without this,
/// a bare text node could end up as the layout child of a block/flex/grid
/// container, which cannot be laid out (text nodes carry no style).
#[derive(Copy, Clone)]
struct WrapContext {
    /// The container whose style anonymous blocks inherit from.
    container_node_id: NodeId,
    needs_wrap: fn(&Node, DisplayOutside, bool) -> bool,
}

/// The wrap rules take the child, its outer display, and whether an anonymous
/// block is open (the previous child was wrapped).
fn block_item_needs_wrap(child: &Node, display_outside: DisplayOutside, _open: bool) -> bool {
    child.data.kind() == NodeKind::Text || display_outside == DisplayOutside::Inline
}

/// Used for flex/grid containers, and for flow containers whose in-flow
/// children are all out-of-flow (where inline elements are pushed raw, but
/// bare text still cannot be laid out directly).
///
/// A `<br>` after text goes into the text's anonymous block, so that it
/// breaks the line as in browsers instead of becoming an item of its own
/// that splits the text into separate items. (Chromium also wraps a `<br>`
/// with no text before it; Firefox does not.)
fn text_item_needs_wrap(child: &Node, _display_outside: DisplayOutside, open: bool) -> bool {
    child.data.kind() == NodeKind::Text
        || (open && child.data.is_element_with_tag_name(&local_name!("br")))
}

/// Push a single hoisted child, recursing through display:contents nodes and
/// wrapping text/inline children per the ancestor container's `WrapContext`.
fn push_hoisted_child(
    doc: &mut BaseDocument,
    child_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    let child = &doc.nodes[child_id];
    let child_display = child.display_style().unwrap_or(Display::inline());
    if matches!(child_display.inside(), DisplayInside::Contents) {
        collect_layout_children_with_wrap(doc, child_id, out, wrap);
        return;
    }
    if let Some(wrap_ctx) = wrap {
        let display_outside = if child.is_or_contains_block() {
            DisplayOutside::Block
        } else {
            child_display.outside()
        };
        if (wrap_ctx.needs_wrap)(child, display_outside, out.anonymous_block_id.is_some()) {
            out.push_wrapped(wrap_ctx.container_node_id, child_id, doc);
            return;
        }
    }
    out.push(child_id, doc);
}

/// Push the container's children (and ::before/::after pseudos) as layout
/// children, hoisting transparently through display:contents nodes and
/// filtering out comments and whitespace.
fn push_hoisted_children_and_pseudos(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    if let Some(before) = doc.nodes[container_node_id].before() {
        push_hoisted_child(doc, before, out, wrap);
    }
    // Take children array from node to avoid borrow checker issues.
    let children = std::mem::take(&mut doc.nodes[container_node_id].children);
    for child_id in children.iter().copied() {
        let child = &doc.nodes[child_id];
        if child.data.kind() == NodeKind::Comment || child.is_collapsible_whitespace_node() {
            continue;
        }
        push_hoisted_child(doc, child_id, out, wrap);
    }
    doc.nodes[container_node_id].children = children;
    if let Some(after) = doc.nodes[container_node_id].after() {
        push_hoisted_child(doc, after, out, wrap);
    }
}

fn push_non_whitespace_children_and_pseudos(layout_children: &mut ThinVec<NodeId>, node: &Node) {
    if let Some(before) = node.before() {
        layout_children.push(before);
    }
    layout_children.extend(node.children.iter().copied().filter(|child_id| {
        let child_node = node.with(*child_id);
        !child_node.is_whitespace_node() && child_node.data.kind() != NodeKind::Comment
    }));
    if let Some(after) = node.after() {
        layout_children.push(after);
    }
}

/// Result of classifying the in-flow children of a flow container as
/// all-block, all-inline and/or all-out-of-flow.
struct FlowClassification {
    all_block: bool,
    all_inline: bool,
    all_out_of_flow: bool,
    has_contents: bool,
    /// An in-flow inline-level child that is laid out in an anonymous block (text, or an inline box without block content).
    has_inline_level: bool,
    /// An in-flow row group, row, column or cell, which is laid out in an anonymous table.
    has_internal_table: bool,
}

impl Default for FlowClassification {
    fn default() -> Self {
        Self {
            all_block: true,
            all_inline: true,
            all_out_of_flow: true,
            has_contents: false,
            has_inline_level: false,
            has_internal_table: false,
        }
    }
}

/// Classify a flow container's children (including its ::before/::after
/// pseudo-elements) for inline-vs-block layout, recursing transparently
/// through display:contents nodes (whose children participate in the
/// container's formatting context).
fn classify_flow_children(
    doc: &BaseDocument,
    container_node_id: NodeId,
    classification: &mut FlowClassification,
) {
    let node = &doc.nodes[container_node_id];
    // ::before/::after pseudos vote like children: a pseudo with display:contents is
    // transparent for box generation, so its children (e.g. generated text) participate
    // in the container's formatting context, and any other pseudo generates its own
    // inline or block box in that formatting context.
    let pseudo_ids = node.before().into_iter().chain(node.after());
    let child_ids = node.children.iter().copied().chain(pseudo_ids);
    for child_id in child_ids {
        let child = &doc.nodes[child_id];

        // Comment nodes generate no boxes and must not affect the
        // inline-vs-block classification: an unstyled comment would
        // default to display:inline below and force an inline
        // formatting context on the container, swallowing element
        // siblings into the inline layout (zero-sizing any
        // out-of-flow ones).
        if child.data.kind() == NodeKind::Comment {
            continue;
        }

        // Unwraps on Text and SVG nodes
        let style = child.primary_styles();
        let style = style.as_ref();
        let display = child.display_style().unwrap_or(Display::inline());
        if matches!(display.inside(), DisplayInside::Contents) {
            // Transparent for box generation: the contents node casts
            // no vote itself — its children decide.
            classification.has_contents = true;
            classify_flow_children(doc, child_id, classification);
        } else if matches!(display.inside(), DisplayInside::None) {
            // display:none children generate no boxes and cast no vote.
            continue;
        } else {
            let position = style
                .map(|s| s.clone_position())
                .unwrap_or(PositionProperty::Static);
            let float = style.map(|s| s.clone_float()).unwrap_or(Float::None);

            // Ignore nodes whose whitespace is entirely collapsed away
            if child.is_collapsible_whitespace_node() {
                continue;
            }

            // display:none children generate no boxes and cast no vote
            if matches!(display.outside(), DisplayOutside::None) {
                continue;
            }

            let is_in_flow = matches!(
                position,
                PositionProperty::Static | PositionProperty::Relative | PositionProperty::Sticky
            ) && matches!(float, Float::None);

            if !is_in_flow {
                continue;
            }

            classification.all_out_of_flow = false;
            match display.outside() {
                DisplayOutside::None => {}
                DisplayOutside::Block => classification.all_inline = false,
                DisplayOutside::InternalTable | DisplayOutside::TableCaption => {
                    classification.all_inline = false;
                    classification.has_internal_table = true;
                }
                DisplayOutside::Inline | DisplayOutside::InternalRuby => {
                    classification.all_block = false;

                    // We need the "complex" tree fixing when an inline contains a block
                    if child.is_or_contains_block() {
                        classification.all_inline = false;
                    } else {
                        classification.has_inline_level = true;
                    }
                }
            }
        }
    }
}

pub(crate) fn collect_layout_children(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
) {
    collect_layout_children_with_wrap(doc, container_node_id, out, None)
}

fn collect_layout_children_with_wrap(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    // Record the `display` the box is being constructed with
    if let Some(display) = doc.nodes[container_node_id].display_style() {
        if display.is_none() {
            doc.iter_subtree_mut(container_node_id, |id, doc| doc.reset_node_scroll_state(id));
        } else if matches!(display.inside(), DisplayInside::Contents) {
            doc.reset_node_scroll_state(container_node_id);
        }
        *doc.nodes[container_node_id].display_constructed_as_mut() = display;
    }

    // Reset construction flags
    // TODO: make incremental and only remove this if the element is no longer an inline root
    doc.nodes[container_node_id]
        .flags
        .reset_construction_flags();
    if let Some(element_data) = doc.nodes[container_node_id].element_data_mut() {
        element_data.take_inline_layout();
    }

    flush_pseudo_elements(doc, container_node_id);

    if let Some(el) = doc.nodes[container_node_id].data.downcast_element() {
        // Handle text inputs
        let tag_name = el.name.local.as_ref();
        if matches!(tag_name, "input" | "textarea") {
            let type_attr: Option<&str> = doc.nodes[container_node_id]
                .data
                .downcast_element()
                .and_then(|el| el.attr(local_name!("type")));
            if tag_name == "textarea" {
                create_text_editor(doc, container_node_id, true, false);
                return;
            } else if matches!(
                type_attr,
                None | Some("text" | "password" | "email" | "number" | "search" | "tel" | "url")
            ) {
                let is_password = type_attr == Some("password");
                create_text_editor(doc, container_node_id, false, is_password);
                return;
            } else if matches!(type_attr, Some("checkbox" | "radio")) {
                create_checkbox_input(doc, container_node_id);
                return;
            }
        }

        #[cfg(feature = "svg")]
        if matches!(tag_name, "svg") {
            let outer_html = doc.get_node(container_node_id).unwrap().svg_source();

            // Remove contruction damage from subtree
            doc.iter_subtree_mut(container_node_id, |id: NodeId, doc: &mut BaseDocument| {
                doc.nodes[id].remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            });

            match crate::util::parse_svg(
                outer_html.as_bytes(),
                &doc.font_ctx,
                Some((&doc.url, &doc.image_cache)),
            ) {
                Ok(svg) => {
                    doc.get_node_mut(container_node_id)
                        .unwrap()
                        .element_data_mut()
                        .unwrap()
                        .special_data =
                        SpecialElementData::Image(Box::new(crate::node::ImageData::Svg(svg)));
                }
                Err(err) => {
                    #[cfg(feature = "tracing")]
                    tracing::warn!(
                        node_id = ?container_node_id,
                        html = outer_html,
                        error = ?err,
                        "SVG parse failed",
                    );
                    #[cfg(not(feature = "tracing"))]
                    let _ = err;
                }
            };
            return;
        }

        //Only ol tags have start and reversed attributes
        let (mut index, reversed) = if tag_name == "ol" {
            (
                el.attr_parsed(local_name!("start"))
                    .map(|start: usize| start - 1)
                    .unwrap_or(0),
                el.attr_parsed(local_name!("reversed")).unwrap_or(false),
            )
        } else {
            (0, false)
        };
        collect_list_item_children(doc, &mut index, reversed, container_node_id);
    }

    // Skip further construction if the node has no children or psuedo-children
    {
        let node = &doc.nodes[container_node_id];
        if node.children.is_empty() && node.before().is_none() && node.after().is_none() {
            return;
        }
    }

    let container_display = doc.nodes[container_node_id].display_style().unwrap_or(
        match doc.nodes[container_node_id].data.kind() {
            NodeKind::AnonymousBlock => Display::Block,
            _ => Display::Inline,
        },
    );

    match container_display.inside() {
        DisplayInside::None => {}
        DisplayInside::Contents => {
            doc.nodes[container_node_id]
                .remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            // display:contents is transparent for box generation: hoist the
            // children THEMSELVES (not their layout children) into the
            // parent, recursing only through nested contents nodes.
            push_hoisted_children_and_pseudos(doc, container_node_id, out, wrap);
        }
        DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes => {
            // ::before/::after pseudos must be checked too: a pseudo with
            // display:contents hoists its text content into the container.
            let container = &doc.nodes[container_node_id];
            let has_text_node_or_contents = container
                .children
                .iter()
                .copied()
                .chain(container.before())
                .chain(container.after())
                .map(|child_id| &doc.nodes[child_id])
                .any(|child| {
                    let display = child.display_style().unwrap_or(Display::inline());
                    let node_kind = child.data.kind();
                    display.inside() == DisplayInside::Contents || node_kind == NodeKind::Text
                });

            if !has_text_node_or_contents {
                push_non_whitespace_children_and_pseudos(
                    &mut out.children,
                    &doc.nodes[container_node_id],
                );
            } else {
                collect_complex_layout_children(
                    doc,
                    container_node_id,
                    out,
                    ChildFlow::FlexOrGrid,
                    text_item_needs_wrap,
                );
            }

            // Flex/grid items are laid out in order-modified document order.
            sort_layout_children_by_order(&doc.nodes, &mut out.children);
        }

        DisplayInside::Table => {
            let table_context = build_table_context(doc, container_node_id);
            #[allow(clippy::arc_with_non_send_sync)]
            let data = SpecialElementData::TableRoot(Arc::new(table_context));
            doc.nodes[container_node_id]
                .flags
                .insert(NodeFlags::IS_TABLE_ROOT);
            doc.nodes[container_node_id]
                .data
                .downcast_element_mut()
                .unwrap()
                .special_data = data;
            collect_table_children(doc, container_node_id, out, TableRole::Other);
        }

        // Row groups and rows inside a table (possibly through display:contents) hold the
        // table's rows and cells. Outside of a table they are laid out as flow containers
        // below: Blitz does not yet generate anonymous table wrapper boxes.
        DisplayInside::TableRowGroup
        | DisplayInside::TableHeaderGroup
        | DisplayInside::TableFooterGroup
            if matches!(
                table_parent_role(doc, container_node_id),
                Some(TableRole::Other)
            ) =>
        {
            collect_table_children(doc, container_node_id, out, TableRole::RowGroup);
        }
        DisplayInside::TableRow
            if matches!(
                table_parent_role(doc, container_node_id),
                Some(TableRole::Other | TableRole::RowGroup)
            ) =>
        {
            collect_table_children(doc, container_node_id, out, TableRole::Row);
        }
        DisplayInside::TableColumnGroup
            if matches!(
                table_parent_role(doc, container_node_id),
                Some(TableRole::Other)
            ) =>
        {
            collect_table_children(doc, container_node_id, out, TableRole::ColumnGroup);
        }

        // Flow, FlowRoot and TableCell, plus internal table displays (row,
        // row group, column, ...) occurring outside of a table. Blitz does
        // not yet generate anonymous table wrapper boxes for the latter, so
        // they are laid out as flow containers, which crucially ensures
        // their text children get wrapped rather than being pushed as bare
        // layout children (text nodes carry no style and cannot be laid out
        // as block/flex/grid items).
        _ => {
            let mut classification = FlowClassification::default();
            classify_flow_children(doc, container_node_id, &mut classification);

            // Inline box whose in-flow content is block-level only: it is laid out as block
            // boxes, so paint must not draw its own box over them.
            if doc.nodes[container_node_id]
                .display_style()
                .is_some_and(|display| display.is_inline_flow())
                && !classification.all_inline
                && !classification.has_inline_level
            {
                doc.nodes[container_node_id]
                    .flags
                    .insert(NodeFlags::IS_INLINE_WITH_ONLY_BLOCK_CHILDREN);
            }

            if classification.all_out_of_flow {
                // Contents-transparent: a display:contents child may be
                // holding the out-of-flow elements (otherwise the contents
                // node itself would be pushed as a layout box).
                let wrap = Some(WrapContext {
                    container_node_id,
                    needs_wrap: text_item_needs_wrap,
                });
                return push_hoisted_children_and_pseudos(doc, container_node_id, out, wrap);
            }

            // TODO: fix display:contents
            if classification.all_inline {
                let existing_layout = doc.nodes[container_node_id]
                    .element_data_mut()
                    .and_then(|el| el.inline_layout_data.take());
                let layout = existing_layout.unwrap_or_else(|| Box::new(TextLayout::new()));

                // Queue node for inline layout construction. Deferring construction of inline layouts to a
                // dedicated phase allows us to multithread the expensive text shaping step.
                doc.deferred_construction_nodes.push(ConstructionTask {
                    node_id: container_node_id,
                    data: ConstructionTaskData::InlineLayout(layout),
                });
                doc.nodes[container_node_id]
                    .flags
                    .insert(NodeFlags::IS_INLINE_ROOT);

                find_inline_layout_embedded_boxes(doc, container_node_id, out);
                return;
            }

            // If the children are either all inline or all block then simply return the regular children
            // as the layout children
            if classification.has_internal_table {
                // Wrapped in anonymous tables below
            } else if classification.all_block & !classification.has_contents {
                return push_non_whitespace_children_and_pseudos(
                    &mut out.children,
                    &doc.nodes[container_node_id],
                );
            } else if classification.all_inline & !classification.has_contents {
                return push_children_and_pseudos(&mut out.children, &doc.nodes[container_node_id]);
            }

            collect_complex_layout_children(
                doc,
                container_node_id,
                out,
                ChildFlow::Block,
                block_item_needs_wrap,
            );
        }
    }
}

/// The table role of the box that will lay out `node_id`'s box (its nearest non-`display: contents`
/// ancestor): `Other` for a table, or `None` when the node has no styled ancestor.
fn table_parent_role(doc: &BaseDocument, node_id: NodeId) -> Option<TableRole> {
    let node = &doc.nodes[node_id];
    // Boxes wrapped in an anonymous table during the parent's box construction
    if let Some(anon_id) = node.layout_parent.get()
        && let Some(anon) = doc.nodes.get(anon_id)
        && matches!(anon.data, NodeData::AnonymousBlock(_))
        && anon.children.contains(&node_id)
        && anon
            .display_style()
            .is_some_and(|d| d.inside() == DisplayInside::Table)
    {
        return Some(TableRole::Other);
    }
    let mut parent_id = node.parent;
    while let Some(id) = parent_id {
        let parent = &doc.nodes[id];
        let display = parent.display_style()?;
        if display.inside() == DisplayInside::Contents {
            parent_id = parent.parent;
            continue;
        }
        return match display.inside() {
            DisplayInside::Table => Some(TableRole::Other),
            _ => Some(stylo_taffy::convert::table_role(display)),
        };
    }
    None
}

/// Visit the children (and ::before/::after pseudos) of a table part, hoisting the children of
/// `display: contents` nodes, with the display each generates a box with.
fn for_each_table_child(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    visit: &mut impl FnMut(&mut BaseDocument, NodeId, Display),
) {
    let node = &doc.nodes[container_node_id];
    let child_ids: Vec<NodeId> = node
        .before()
        .into_iter()
        .chain(node.children.iter().copied())
        .chain(node.after())
        .collect();
    for child_id in child_ids {
        let child = &doc.nodes[child_id];
        // Whitespace-only text between the children of a table, row group or row generates no
        // box whatever its `white-space` (CSS Tables 3 §3.1)
        if child.data.kind() == NodeKind::Comment || child.is_whitespace_node() {
            continue;
        }
        let display = child.display_style().unwrap_or(Display::inline());
        if display.inside() == DisplayInside::Contents {
            doc.nodes[child_id].remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            for_each_table_child(doc, child_id, visit);
        } else {
            visit(doc, child_id, display);
        }
    }
}

/// Collect the layout children of a table (`container_role` `Other`), row group, row or column
/// group, generating the anonymous boxes the CSS table model requires (CSS 2.1 §17.2.1): cells
/// directly inside a table or row group are wrapped in an anonymous row, and content other
/// than cells inside a row is wrapped in an anonymous cell. Columns, column groups and captions
/// are laid out by the table. Taffy's table algorithm takes care of the anonymous row group
/// around rows that sit directly in the table.
fn collect_table_children(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    container_role: TableRole,
) {
    // Header row groups come first and footer row groups last, whatever their document order
    let group_order = |display: Display| -> u8 {
        match display.inside() {
            DisplayInside::TableHeaderGroup => 0,
            DisplayInside::TableFooterGroup => 2,
            _ => 1,
        }
    };
    let passes: &[u8] = if container_role == TableRole::Other {
        &[0, 1, 2]
    } else {
        &[1]
    };

    for pass in passes {
        for_each_table_child(doc, container_node_id, &mut |doc, child_id, display| {
            let order = if container_role == TableRole::Other {
                group_order(display)
            } else {
                1
            };
            if order != *pass {
                return;
            }

            let node = &doc.nodes[child_id];
            if display.inside() == DisplayInside::None || display.outside() == DisplayOutside::None
            {
                doc.nodes[child_id]
                    .remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
                return;
            }

            // Out-of-flow children take no part in the table grid; Taffy's table algorithm
            // hoists them to their containing block.
            if node.is_out_of_flow() {
                out.push(child_id, doc);
                return;
            }

            let role = if node.is_element() || node.data.kind() == NodeKind::AnonymousBlock {
                stylo_taffy::convert::table_role(display)
            } else {
                TableRole::Other
            };
            match (container_role, role) {
                // Row groups, rows, column groups, columns and captions directly in the table,
                // rows in a row group, columns in a column group, cells in a row
                (
                    TableRole::Other,
                    TableRole::RowGroup
                    | TableRole::Row
                    | TableRole::ColumnGroup
                    | TableRole::Column
                    | TableRole::Caption,
                )
                | (TableRole::RowGroup, TableRole::Row)
                | (TableRole::ColumnGroup, TableRole::Column)
                | (TableRole::Row, TableRole::Cell) => out.push(child_id, doc),
                // Anything else in a table or row group is wrapped in an anonymous row (and,
                // if it is not a cell, in an anonymous cell when that row is constructed)
                (TableRole::Other | TableRole::RowGroup, _) => out.push_wrapped_in(
                    container_node_id,
                    child_id,
                    doc,
                    PseudoElement::ServoAnonymousTableRow,
                ),
                // Anything else in a row is wrapped in an anonymous cell
                (TableRole::Row, _) => out.push_wrapped_in(
                    container_node_id,
                    child_id,
                    doc,
                    PseudoElement::ServoAnonymousTableCell,
                ),
                // Anything but a column inside a column group, and anything inside a column,
                // generates no box
                (TableRole::ColumnGroup | TableRole::Column, _) => doc.nodes[child_id]
                    .remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC),
                (TableRole::Cell | TableRole::Caption, _) => {
                    unreachable!("cells and captions are flow containers")
                }
            }
        });
    }
}

/// Extract the text generated by a pseudo-element's `content` property
/// (only string content items are currently supported; other item types
/// are skipped).
fn pe_content_text(style: &ComputedValues) -> Option<String> {
    match &style.get_counters().content {
        Content::Items(item_data) => {
            let items = &item_data.items[0..item_data.alt_start];
            let mut text = String::new();
            let mut has_string = false;
            for item in items {
                // TODO: other types of content
                if let ContentItem::String(owned_str) = item {
                    text.push_str(owned_str);
                    has_string = true;
                }
            }
            has_string.then_some(text)
        }
        _ => None,
    }
}

fn flush_pseudo_elements(doc: &mut BaseDocument, node_id: NodeId) {
    let (before_style, after_style, before_node_id, after_node_id) = {
        let node = &doc.nodes[node_id];

        let before_node_id = node.before();
        let after_node_id = node.after();

        // Note: yes these are kinda backwards
        let style_data = node.try_stylo_element_data().and_then(|s| s.get());
        let before_style = style_data
            .as_ref()
            .and_then(|d| d.styles.pseudos.as_array()[1].clone());
        let after_style = style_data
            .as_ref()
            .and_then(|d| d.styles.pseudos.as_array()[0].clone());

        (before_style, after_style, before_node_id, after_node_id)
    };

    // Sync pseudo element
    // TODO: Make incremental
    for (idx, pe_style, pe_node_id) in [
        (1, before_style, before_node_id),
        (0, after_style, after_node_id),
    ] {
        // Delete psuedo element if it exists but shouldn't
        if let (Some(pe_node_id), None) = (pe_node_id, &pe_style) {
            doc.remove_and_drop_pe(pe_node_id);
            let node = &mut doc.nodes[node_id];
            node.set_pe_by_index(idx, None);
            node.insert_damage(ALL_DAMAGE);
        }

        // Create pseudo element if it should exist but doesn't
        if let (None, Some(pe_style)) = (pe_node_id, &pe_style) {
            let new_node_id = doc.create_node(NodeData::AnonymousBlock(Box::new(
                ElementData::new(DUMMY_NAME, Vec::new()),
            )));
            doc.nodes[new_node_id].parent = Some(node_id);
            doc.nodes[new_node_id].layout_parent.set(Some(node_id));
            if doc.nodes[node_id].flags.contains(NodeFlags::IS_IN_DOCUMENT) {
                doc.nodes[new_node_id]
                    .flags
                    .insert(NodeFlags::IS_IN_DOCUMENT);
            }

            if let Some(text) = pe_content_text(pe_style) {
                let text_node_id = doc.create_text_node(&text);
                doc.nodes[text_node_id].parent = Some(new_node_id);
                doc.nodes[new_node_id].children.push(text_node_id);
            }

            doc.nodes[new_node_id].record_out_of_flow(pe_style);
            let mut element_data = StyloElementData::default();
            element_data.styles.primary = Some(pe_style.clone());
            element_data.set_restyled();
            element_data.damage = ALL_DAMAGE;
            *doc.nodes[new_node_id]
                .stylo_element_data_mut()
                .ensure_init_mut() = element_data;

            let node = &mut doc.nodes[node_id];
            node.set_pe_by_index(idx, Some(new_node_id));
            node.insert_damage(ALL_DAMAGE);

            doc.pending_style_image_nodes.push(new_node_id);
        }

        // Else: Update psuedo element
        if let (Some(pe_node_id), Some(pe_style)) = (pe_node_id, pe_style) {
            // Sync the pseudo-element's text node with its `content` style, which
            // may have changed (e.g. `details[open] summary::after { content: ... }`).
            //
            // Note: this deliberately compares the text itself rather than relying on
            // the style-pointer comparison below, as the pseudo-element's style may
            // already have been updated by `sync_pseudo_element_styles` during the
            // style traversal without the text having been updated.
            let new_text = pe_content_text(&pe_style);
            let existing_text_node_id = doc.nodes[pe_node_id]
                .children
                .first()
                .copied()
                .filter(|&child_id| doc.nodes[child_id].is_text_node());
            match (existing_text_node_id, new_text) {
                (Some(text_node_id), Some(new_text)) => {
                    let text_data = doc.nodes[text_node_id].text_data_mut().unwrap();
                    if text_data.content != new_text {
                        text_data.content = new_text;
                        doc.nodes[node_id].insert_damage(ALL_DAMAGE);
                    }
                }
                (None, Some(new_text)) => {
                    let text_node_id = doc.create_text_node(&new_text);
                    doc.nodes[text_node_id].parent = Some(pe_node_id);
                    doc.nodes[pe_node_id].children.push(text_node_id);
                    doc.nodes[node_id].insert_damage(ALL_DAMAGE);
                }
                (Some(text_node_id), None) => {
                    doc.nodes[pe_node_id]
                        .children
                        .retain(|&child_id| child_id != text_node_id);
                    doc.remove_node_from_tree(text_node_id);
                    doc.nodes[node_id].insert_damage(ALL_DAMAGE);
                }
                (None, None) => {}
            }

            doc.nodes[pe_node_id].record_out_of_flow(&pe_style);
            let mut node_styles = doc.nodes[pe_node_id]
                .try_stylo_element_data_mut()
                .and_then(|s| s.get_mut());
            let node_styles = &mut node_styles.as_mut().unwrap();
            node_styles.damage.insert(ALL_DAMAGE);
            let primary_styles = &mut node_styles.styles.primary;

            if !std::ptr::eq(&**primary_styles.as_ref().unwrap(), &*pe_style) {
                *primary_styles = Some(pe_style);
                node_styles.set_restyled();
                doc.pending_style_image_nodes.push(pe_node_id);
            }
        }
    }
}

/// Whether the `display: contents` node `node_id` holds in-flow inline content and nothing
/// block-level, looking through nested `display: contents` children and pseudo-elements.
fn contents_holds_only_inlines(doc: &BaseDocument, node_id: NodeId) -> bool {
    let mut classification = FlowClassification::default();
    classify_flow_children(doc, node_id, &mut classification);
    classification.all_inline && classification.has_inline_level
}

/// The kind of container whose children `collect_complex_layout_children` is collecting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildFlow {
    /// A flow container: runs of text and inline-level children share an anonymous block.
    Block,
    /// A flex or grid container: every child is its own item and whitespace-only text is dropped.
    FlexOrGrid,
}

/// Handles the cases where there are text nodes or inline nodes that need to be wrapped in an anonymous block node
fn collect_complex_layout_children(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    child_flow: ChildFlow,
    needs_wrap: fn(&Node, DisplayOutside, bool) -> bool,
) {
    doc.iter_children_and_pseudos_mut(container_node_id, |child_id, doc| {
        // Get node kind (text, element, comment, etc)
        let child_node_kind = doc.nodes[child_id].data.kind();

        // Get Display style. Default to inline because nodes without styles are probably text nodes
        let contains_block = doc.nodes[child_id].is_or_contains_block();
        let child_display = &doc.nodes[child_id]
            .display_style()
            .unwrap_or(Display::inline());
        let display_inside = child_display.inside();
        let display_outside = if contains_block {
            DisplayOutside::Block
        } else {
            child_display.outside()
        };

        let is_whitespace_node = doc.nodes[child_id].is_whitespace_node();

        // Skip comment nodes. Note that we do *not* skip `Display::None` nodes as they may need to be hidden.
        // Taffy knows how to deal with `Display::None` children.
        //
        // Also hide all-whitespace flexbox children as these should be ignored
        if child_node_kind == NodeKind::Comment
            || (child_flow == ChildFlow::FlexOrGrid && is_whitespace_node)
        {
            // return;
        } else if display_inside == DisplayInside::Contents {
            // A `display: contents` node in block flow that holds only inline
            // content goes into the anonymous block whole, so that its text
            // keeps the style it inherits from the node.
            if child_flow == ChildFlow::Block && contents_holds_only_inlines(doc, child_id) {
                out.push_wrapped(container_node_id, child_id, doc);
            }
            // Otherwise recurse into the node, wrapping hoisted text and inline
            // children as if they were direct children of this container
            else {
                let wrap = Some(WrapContext {
                    container_node_id,
                    needs_wrap,
                });
                collect_layout_children_with_wrap(doc, child_id, out, wrap)
            }
        }
        // Consecutive row groups, rows, columns, cells and captions outside of a table are
        // wrapped in an anonymous table (CSS 2.1 §17.2.1), which the whitespace between them is
        // dropped from.
        else if matches!(
            child_display.outside(),
            DisplayOutside::InternalTable | DisplayOutside::TableCaption
        ) {
            out.push_wrapped_in(
                container_node_id,
                child_id,
                doc,
                PseudoElement::ServoAnonymousTable,
            );
        } else if out.anonymous_pseudo == Some(PseudoElement::ServoAnonymousTable)
            && doc.nodes[child_id].is_collapsible_whitespace_node()
        {
            // Dropped
        }
        // Push nodes that need wrapping into the current "anonymous block container".
        // If there is not an open one then we create one.
        else if needs_wrap(
            &doc.nodes[child_id],
            display_outside,
            out.anonymous_block_id.is_some(),
        ) {
            out.push_wrapped(container_node_id, child_id, doc);
        }
        // Else push the child directly (and close any open "anonymous block container")
        else {
            out.push(child_id, doc);
        }
    });

    // If anonymous block node only contains whitespace then delete it, else push it
    out.maybe_push_anon_block(doc);
}

fn create_text_editor(
    doc: &mut BaseDocument,
    input_element_id: NodeId,
    is_multiline: bool,
    is_password: bool,
) {
    let node = &mut doc.nodes[input_element_id];
    let parley_style = node
        .primary_styles()
        .as_ref()
        .map(|s| stylo_to_parley::style(node.id, s))
        .unwrap_or_default();
    let alignment = node
        .primary_styles()
        .map(|s| stylo_to_parley::text_align(s.clone_text_align()))
        .unwrap_or(parley::layout::Alignment::Start);
    let base_direction = node
        .primary_styles()
        .map(|s| stylo_to_parley::base_direction(s.clone_direction(), s.clone_unicode_bidi()))
        .unwrap_or(parley::BaseDirection::Auto);

    let initial_text = if is_multiline {
        node.text_content()
    } else {
        node.attr(local_name!("value")).unwrap_or("").to_string()
    };
    let is_focussed = node.is_focussed();
    let element = &mut node.data.downcast_element_mut().unwrap();
    if !matches!(element.special_data, SpecialElementData::TextInput(_)) {
        let mut text_input_data = TextInputData::new(is_multiline);
        let editor = &mut text_input_data.editor;
        editor.set_text(&initial_text);
        element.special_data = SpecialElementData::TextInput(text_input_data);

        // An input focused before its editor existed (e.g. focused before the first layout)
        // could not enable IME or snapshot its committed value when it was focused.
        if is_focussed {
            doc.shell_provider.set_ime_enabled(true);
            doc.focused_input_committed_value = Some(initial_text);
        }
    }

    let SpecialElementData::TextInput(text_input_data) = &mut element.special_data else {
        unreachable!();
    };

    text_input_data.set_scale(doc.viewport.scale());
    text_input_data.set_wrap_width(None);
    let editor = &mut text_input_data.editor;

    let styles = editor.edit_styles();
    styles.retain(|_| false);
    styles.insert(StyleProperty::FontFamily(parley_style.font_family));
    styles.insert(StyleProperty::FontSize(parley_style.font_size));
    styles.insert(StyleProperty::FontWidth(parley_style.font_width));
    styles.insert(StyleProperty::FontStyle(parley_style.font_style));
    styles.insert(StyleProperty::FontWeight(parley_style.font_weight));
    styles.insert(StyleProperty::FontVariations(parley_style.font_variations));
    styles.insert(StyleProperty::FontFeatures(parley_style.font_features));
    styles.insert(StyleProperty::LineHeight(parley_style.line_height));
    styles.insert(StyleProperty::WordSpacing(parley_style.word_spacing));
    styles.insert(StyleProperty::LetterSpacing(parley_style.letter_spacing));
    styles.insert(StyleProperty::WordBreak(parley_style.word_break));
    styles.insert(StyleProperty::OverflowWrap(parley_style.overflow_wrap));
    styles.insert(StyleProperty::TextWrapMode(parley_style.text_wrap_mode));
    styles.insert(StyleProperty::WhiteSpaceCollapse(
        parley_style.white_space_collapse,
    ));
    styles.insert(StyleProperty::Brush(parley_style.brush));
    editor.set_alignment(alignment);
    editor.set_base_direction(base_direction);

    // This runs again when the `type` attribute changes, which is what masks or reveals the value.
    editor
        .driver(&mut doc.font_ctx.lock().unwrap(), &mut doc.layout_ctx)
        .set_masked(is_password);

    // A single-line input never wraps, so its text is laid out now. A textarea's is laid out once
    // layout knows its width.
    if !is_multiline {
        editor.refresh_layout(&mut doc.font_ctx.lock().unwrap(), &mut doc.layout_ctx);
    }
}

fn create_checkbox_input(doc: &mut BaseDocument, input_element_id: NodeId) {
    let node = &mut doc.nodes[input_element_id];

    let element = &mut node.data.downcast_element_mut().unwrap();
    if !matches!(element.special_data, SpecialElementData::CheckboxInput(_)) {
        let checked = element.has_attr(local_name!("checked"));
        element.special_data = SpecialElementData::CheckboxInput(checked);
        element.set_checkbox_input_checked(checked);
    }
}

/// Find and return the "layout_children" (inline boxes) for an inline layout
/// without actually constructing the layout. This allows us to defer the expensive
/// construction of the Parley layout (which invokes text shaping) to a paralell phase.
/// The children an inline box contributes to its inline formatting context: its `::before`, then
/// its DOM children with runs of table parts replaced by the anonymous inline-table wrapping
/// them (see [`wrap_inline_table_parts_recursive`]), then its `::after`.
pub(crate) fn inline_children_and_pseudos(node: &Node) -> Vec<NodeId> {
    let mut children = Vec::with_capacity(node.children.len() + 2);
    children.extend(node.before());
    match node.layout_children.borrow().as_deref() {
        Some(wrapped) => children.extend_from_slice(wrapped),
        None => children.extend_from_slice(&node.children),
    }
    children.extend(node.after());
    children
}

/// Whether `node_id` is an inline box whose children take part in the surrounding inline
/// formatting context (an inline flow box that is not an atomic inline, or `display: contents`)
fn is_transparent_inline(nodes: &crate::NodeTree, node_id: NodeId) -> bool {
    let node = &nodes[node_id];
    let Some(element_data) = node.element_data() else {
        return false;
    };
    let display = node.display_style().unwrap_or(Display::inline());
    match (display.outside(), display.inside()) {
        (DisplayOutside::None, DisplayInside::Contents) => true,
        (DisplayOutside::Inline, DisplayInside::Flow) => {
            !is_inline_box_element(&element_data.name.local)
                && element_data.name.local != local_name!("br")
        }
        _ => false,
    }
}

/// Table parts (cells, rows, row groups, columns and captions) inside inline content form an
/// anonymous inline-table (CSS 2.1 §17.2.1): each run of consecutive table parts among the
/// children of `node_id`, and the whitespace between them, is replaced by one anonymous
/// `inline-table` box holding them. The replacement child list is stored as the node's
/// `layout_children`; nodes with no table parts get `None` so that a stale list is never read.
/// Recurses into every inline box that contributes to the same inline formatting context.
fn wrap_inline_table_parts_recursive(
    doc: &mut BaseDocument,
    inline_root_node_id: NodeId,
    node_id: NodeId,
    anonymous_blocks: &mut ThinVec<NodeId>,
) {
    let children: Vec<NodeId> = doc.nodes[node_id].children.to_vec();
    let is_table_part = |doc: &BaseDocument, child_id: NodeId| {
        doc.nodes[child_id].display_style().is_some_and(|d| {
            matches!(
                d.outside(),
                DisplayOutside::InternalTable | DisplayOutside::TableCaption
            )
        })
    };

    // The inline root's own table parts are wrapped during block-level collection
    if node_id != inline_root_node_id {
        let has_table_part = children
            .iter()
            .any(|&child_id| is_table_part(doc, child_id));
        if !has_table_part {
            *doc.nodes[node_id].layout_children.borrow_mut() = None;
        } else {
            let mut wrapped: Vec<NodeId> = Vec::with_capacity(children.len());
            let mut index = 0;
            while index < children.len() {
                let child_id = children[index];
                if !is_table_part(doc, child_id) {
                    wrapped.push(child_id);
                    index += 1;
                    continue;
                }
                // A run of table parts: whitespace between two of them generates no box
                // (CSS Tables 3 §3.1), whitespace after the last one stays in the inline content
                let mut run = vec![child_id];
                let mut end = index + 1;
                let mut cursor = end;
                while cursor < children.len() {
                    let next_id = children[cursor];
                    let next = &doc.nodes[next_id];
                    let generates_no_box = next.data.kind() == NodeKind::Comment
                        || next.is_whitespace_node()
                        || next.display_style().is_some_and(|d| {
                            d.outside() == DisplayOutside::None && d.inside() == DisplayInside::None
                        });
                    if generates_no_box {
                        cursor += 1;
                    } else if is_table_part(doc, next_id) {
                        run.extend_from_slice(&children[end..cursor]);
                        run.push(next_id);
                        cursor += 1;
                        end = cursor;
                    } else {
                        break;
                    }
                }
                let anon_id = new_anonymous_box(
                    doc,
                    node_id,
                    PseudoElement::ServoAnonymousTable,
                    Some(Display::InlineTable),
                );
                for &part_id in &run {
                    doc.nodes[part_id].layout_parent.set(Some(anon_id));
                }
                doc.nodes[anon_id].children = run.into_iter().collect();
                anonymous_blocks.push(anon_id);
                wrapped.push(anon_id);
                index = end;
            }
            *doc.nodes[node_id].layout_children.borrow_mut() = Some(wrapped.into_iter().collect());
        }
    }

    let mut descend: Vec<NodeId> = children
        .into_iter()
        .filter(|&child_id| is_transparent_inline(&doc.nodes, child_id))
        .collect();
    descend.extend(doc.nodes[node_id].before());
    descend.extend(doc.nodes[node_id].after());
    for child_id in descend {
        if is_transparent_inline(&doc.nodes, child_id) {
            wrap_inline_table_parts_recursive(doc, inline_root_node_id, child_id, anonymous_blocks);
        }
    }
}

pub(crate) fn find_inline_layout_embedded_boxes(
    doc: &mut BaseDocument,
    inline_context_root_node_id: NodeId,
    out: &mut LayoutChildren,
) {
    flush_inline_pseudos_recursive(doc, inline_context_root_node_id);
    wrap_inline_table_parts_recursive(
        doc,
        inline_context_root_node_id,
        inline_context_root_node_id,
        &mut out.anonymous_blocks,
    );

    // The root's own `layout_children` is the embedded box list being rebuilt here, so its DOM
    // children are what it contributes
    let root = &doc.nodes[inline_context_root_node_id];
    let root_children: Vec<NodeId> = root
        .before()
        .into_iter()
        .chain(root.children.iter().copied())
        .chain(root.after())
        .collect();
    let layout_children = &mut out.children;
    for child_id in root_children {
        find_inline_layout_embedded_boxes_recursive(
            &mut doc.nodes,
            inline_context_root_node_id,
            child_id,
            layout_children,
        );
    }

    fn flush_inline_pseudos_recursive(doc: &mut BaseDocument, node_id: NodeId) {
        doc.iter_children_mut(node_id, |child_id, doc| {
            flush_pseudo_elements(doc, child_id);
            let display = doc.nodes[node_id]
                .display_style()
                .unwrap_or(Display::inline());
            let do_recurse = match (display.outside(), display.inside()) {
                (DisplayOutside::None, DisplayInside::Contents) => true,
                (DisplayOutside::Inline, DisplayInside::Flow) => true,
                (_, _) => false,
            };
            if do_recurse {
                flush_inline_pseudos_recursive(doc, child_id);
            }
        });
    }

    fn find_inline_layout_embedded_boxes_recursive(
        nodes: &mut crate::NodeTree,
        parent_id: NodeId,
        node_id: NodeId,
        layout_children: &mut ThinVec<NodeId>,
    ) {
        let node = &mut nodes[node_id];

        // Set layout_parent for node.
        node.layout_parent.set(Some(parent_id));

        match &node.data {
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                // if the input type is hidden, hide it
                if *element_data.name.local == *"input" {
                    if let Some("hidden") = element_data.attr(local_name!("type")) {
                        return;
                    }
                }

                let display = node.display_style().unwrap_or(Display::inline());

                match (display.outside(), display.inside()) {
                    (DisplayOutside::None, DisplayInside::None) => {
                        node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                    }
                    (DisplayOutside::None, DisplayInside::Contents) => {
                        node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                        for child_id in inline_children_and_pseudos(&nodes[node_id]) {
                            find_inline_layout_embedded_boxes_recursive(
                                nodes,
                                parent_id,
                                child_id,
                                layout_children,
                            );
                        }
                    }
                    (DisplayOutside::Inline, DisplayInside::Flow) => {
                        let tag_name = &element_data.name.local;

                        if is_inline_box_element(tag_name) {
                            layout_children.push(node_id);
                        } else if *tag_name == local_name!("br") {
                            node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                        } else {
                            node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                            for child_id in inline_children_and_pseudos(&nodes[node_id]) {
                                find_inline_layout_embedded_boxes_recursive(
                                    nodes,
                                    node_id,
                                    child_id,
                                    layout_children,
                                );
                            }
                        }
                    }
                    // Inline box
                    (_, _) => {
                        layout_children.push(node_id);
                    }
                };
            }
            NodeData::Comment { .. } | NodeData::Text(_) => {
                node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            }
            NodeData::Document(_) => unreachable!(),
        }
    }
}
