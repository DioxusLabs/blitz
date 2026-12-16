//! Enable the dom to lay itself out using taffy
//!
//! In servo, style and layout happen together during traversal
//! However, in Blitz, we do a style pass then a layout pass.
//! This is slower, yes, but happens fast enough that it's not a huge issue.

use crate::node::{ComputedStyleRef, ImageData, NodeData, SpecialElementData};
use crate::{document::BaseDocument, dom_node_id, node::Node, taffy_node_id};
use blitz_traits::node_id::NodeId as DomNodeId;
use markup5ever::{LocalName, local_name};
use std::cell::Ref;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use style::Atom;
use style::values::computed::length_percentage::CalcLengthPercentage;
use style::values::computed::{CSSPixelLength, ColumnSpan};
use style::values::generics::column::ColumnCount;
use style::values::generics::length::{
    LengthPercentageOrAuto as StyloLengthPercentageOrAuto, LengthPercentageOrNormal,
};
use stylo_taffy::CopyStyleGetters;
use stylo_taffy::TaffyStyloStyle;
use taffy::{
    AxisStaticEdge, AxisStaticPosition, BlockContext, BoxGenerationMode, CalcHandle,
    CoreStyle as _, DetailedLayoutInfo, FlexDirection, IntrinsicWidthsInput, IntrinsicWidthsOutput,
    LayoutContainingBlock, LayoutPartialTree, MaybeMath as _, NodeId, OofCandidate, ResolveOrZero,
    RoundTree, RunMode, TraversePartialTree, TraverseTree, compute_block_layout,
    compute_cached_layout, compute_flexbox_layout, compute_grid_lanes_layout, compute_grid_layout,
    compute_leaf_layout, compute_oof_layout, prelude::*,
};

pub(crate) mod construct;
pub(crate) mod damage;
pub(crate) mod inline;
pub(crate) mod list;
pub(crate) mod multicol;
pub(crate) mod paint_tree;
pub(crate) mod replaced;
pub(crate) mod round;
pub(crate) mod table;
#[cfg(feature = "writing-mode")]
pub(crate) mod writing_mode;

use self::multicol::{LayoutMulticolContainer, MulticolContainerStyle, compute_multicol_layout};
use self::replaced::{
    IntrinsicSizes, ReplacedContext, compute_replaced_layout, is_replaced_element,
};
use self::table::TableTreeWrapper;

/// The default object size for replaced elements
/// (https://drafts.csswg.org/css-images/#default-object-size).
const DEFAULT_OBJECT_SIZE: taffy::Size<f32> = taffy::Size {
    width: 300.0,
    height: 150.0,
};

/// The intrinsic dimensions and default object size for a replaced element
/// whose intrinsic dimensions are determined by its tag: an image with no
/// loaded resource has no intrinsic dimensions and a zero default object size;
/// a canvas has an intrinsic size and aspect ratio given by its width/height
/// attributes (defaulting to 300x150); other replaced elements (video, iframe,
/// embed) have no intrinsic dimensions and the 300x150 default object size.
fn tag_intrinsic_sizes(
    tag_name: &LocalName,
    attr_size: taffy::Size<Option<f32>>,
) -> (IntrinsicSizes, taffy::Size<f32>) {
    if *tag_name == local_name!("img") || *tag_name == local_name!("svg") {
        return (IntrinsicSizes::default(), taffy::Size::ZERO);
    }
    if *tag_name == local_name!("canvas") {
        let width = attr_size.width.unwrap_or(300.0);
        let height = attr_size.height.unwrap_or(150.0);
        return (
            IntrinsicSizes {
                width: Some(width),
                height: Some(height),
                ratio: Some(width / height),
            },
            DEFAULT_OBJECT_SIZE,
        );
    }
    (IntrinsicSizes::default(), DEFAULT_OBJECT_SIZE)
}

pub(crate) fn resolve_calc_value(calc: CalcHandle, parent_size: f32) -> f32 {
    let calc = unsafe { &*(calc.ptr() as *const CalcLengthPercentage) };
    let result = calc.resolve(CSSPixelLength::new(parent_size));
    result.px()
}

/// Per-pass layout state: wraps the document for the duration of a layout pass and carries
/// the Taffy tree trait implementations. Derefs to [`BaseDocument`].
///
/// Public so that embedders can drive Taffy over a Blitz document themselves (e.g. a
/// custom `LayoutPartialTree` wrapper which intercepts some nodes — multi-column or
/// paginated layout — and delegates everything else to Blitz).
pub struct LayoutPassState<'doc> {
    doc: &'doc mut BaseDocument,
    flex_item_measure: Option<NodeId>,
    /// The writing mode of the box whose layout algorithm is currently running (see
    /// `layout::writing_mode`). Child styles read during that algorithm are expressed in its axes.
    #[cfg(feature = "writing-mode")]
    pub(crate) layout_wm: stylo_taffy::WritingMode,
    /// The root element and the writing mode its algorithm runs in (see `BaseDocument::root_layout_wm`).
    #[cfg(feature = "writing-mode")]
    root_id: Option<crate::NodeId>,
    #[cfg(feature = "writing-mode")]
    root_wm: stylo_taffy::WritingMode,
    /// Whether the node whose layout algorithm is running aligns its children's `align-self` in its
    /// inline axis (a column flex container).
    #[cfg(feature = "writing-mode")]
    pub(crate) current_align_axis_is_inline: bool,
    /// The box currently being laid out in an orthogonal flow and its containing block's inline
    /// size, against which its percentage padding resolves (see `layout::writing_mode`).
    #[cfg(feature = "writing-mode")]
    pub(crate) orthogonal_percent_basis: Option<(crate::NodeId, f32)>,
}

impl<'doc> LayoutPassState<'doc> {
    /// The containing block's inline size when `dom_id` is the box currently laid out in an orthogonal
    /// flow: its percentage padding resolves against it (see `layout::writing_mode`).
    #[inline]
    fn orthogonal_percent_basis_of(&self, dom_id: crate::NodeId) -> Option<f32> {
        #[cfg(feature = "writing-mode")]
        {
            self.orthogonal_percent_basis
                .filter(|(node, _)| *node == dom_id)
                .map(|(_, basis)| basis)
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            let _ = dom_id;
            None
        }
    }

    /// Start a layout pass over `doc`.
    pub fn new(doc: &'doc mut BaseDocument) -> Self {
        #[cfg(feature = "writing-mode")]
        let root_id = doc.try_root_element().map(|root| root.id);
        Self {
            flex_item_measure: None,
            #[cfg(feature = "writing-mode")]
            root_wm: root_id.map_or(stylo_taffy::WritingMode::empty(), |id| {
                doc.root_layout_wm(id)
            }),
            doc,
            #[cfg(feature = "writing-mode")]
            root_id,
            #[cfg(feature = "writing-mode")]
            layout_wm: stylo_taffy::WritingMode::empty(),
            #[cfg(feature = "writing-mode")]
            current_align_axis_is_inline: false,
            #[cfg(feature = "writing-mode")]
            orthogonal_percent_basis: None,
        }
    }
}

impl Deref for LayoutPassState<'_> {
    type Target = BaseDocument;
    fn deref(&self) -> &BaseDocument {
        self.doc
    }
}

impl DerefMut for LayoutPassState<'_> {
    fn deref_mut(&mut self) -> &mut BaseDocument {
        self.doc
    }
}

impl BaseDocument {
    /// Recursively clear hoisted child lists for this node and its subtree,
    /// including anonymous blocks and pseudo-elements.
    pub(crate) fn clear_subtree_hoisted_children(&self, node_id: DomNodeId) {
        let Some(node) = self.nodes.get(node_id) else {
            return;
        };
        self.clear_hoisted_children(node);
        for &child in &node.anonymous_blocks {
            self.clear_subtree_hoisted_children(child);
        }
        // Anonymous blocks borrow their children from the DOM tree.
        if !node.is_anonymous() {
            for child in node
                .children
                .iter()
                .copied()
                .chain(node.before())
                .chain(node.after())
            {
                self.clear_subtree_hoisted_children(child);
            }
        }
    }

    fn clear_hoisted_children(&self, containing_block: &Node) {
        let mut hoisted = containing_block.hoisted_children.borrow_mut();
        for &hoisted_id in hoisted.iter() {
            // A box which has since been claimed by another containing block
            // must keep pointing at that one.
            if let Some(node) = self.nodes.get(hoisted_id) {
                if node.oof_containing_block.get() == Some(containing_block.id) {
                    node.oof_containing_block.set(None);
                }
            }
        }
        hoisted.clear();
    }
}

impl LayoutPassState<'_> {
    fn node_from_id(&self, node_id: taffy::prelude::NodeId) -> &Node {
        &self.nodes[dom_node_id(node_id)]
    }
    fn node_from_id_mut(&mut self, node_id: taffy::prelude::NodeId) -> &mut Node {
        &mut self.nodes[dom_node_id(node_id)]
    }

    /// Run the node's layout algorithm, then lay out the out-of-flow (absolute/fixed)
    /// boxes for which it is the containing block. Must be called inside the layout
    /// cache wrapper so that cache hits do not re-run the out-of-flow pass.
    fn compute_child_layout_internal(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        #[cfg(feature = "writing-mode")]
        {
            self.compute_child_layout_in_own_wm(node_id, inputs, block_ctx)
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            self.compute_child_layout_in_current_wm(node_id, inputs, block_ctx)
        }
    }

    /// Lay out `node_id` in the writing mode of the currently running algorithm (its parent's)
    pub(crate) fn compute_child_layout_in_current_wm(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        let mut output = self.dispatch_child_layout(node_id, inputs, block_ctx);
        if inputs.run_mode == RunMode::PerformLayout {
            compute_oof_layout(self, node_id, &mut output);
        }
        output
    }

    /// The style of a node being laid out *by* the node whose algorithm is currently running,
    /// expressed in that node's writing mode (see `layout::writing_mode`).
    #[inline]
    pub(crate) fn child_layout_style<'a>(
        &self,
        node: &'a Node,
    ) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        #[cfg(feature = "writing-mode")]
        {
            let mut style = node.layout_style_in(self.layout_wm);
            style.align_axis_is_inline = self.current_align_axis_is_inline;
            style
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            node.layout_style()
        }
    }

    fn dispatch_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        let orthogonal_percent_basis = self.orthogonal_percent_basis_of(dom_node_id(node_id));
        let flex_item_measure = self.flex_item_measure == Some(node_id);
        let node = &mut self.nodes[dom_node_id(node_id)];

        let font_styles = node.primary_styles().map(|style| {
            use style::values::computed::font::LineHeight;

            let font_size = style.slow_clone_font_size().used_size().px();
            let line_height = match style.clone_line_height() {
                LineHeight::Normal => font_size * 1.2,
                LineHeight::Number(num) => font_size * num.0,
                LineHeight::Length(value) => value.0.px(),
            };

            (font_size, line_height)
        });
        let font_size = font_styles.map(|s| s.0);
        let resolved_line_height = font_styles.map(|s| s.1);

        #[cfg(feature = "writing-mode")]
        let is_vertical = node.writing_mode().is_vertical();
        #[cfg(not(feature = "writing-mode"))]
        let is_vertical = false;
        match &mut node.data {
            NodeData::Text(data) => {
                // With the new "inline context" architecture all text nodes should be wrapped in an "inline layout context"
                // and should therefore never be measured individually.
                #[cfg(feature = "tracing")]
                tracing::error!(
                    node_id = ?dom_node_id(node_id),
                    data = ?data,
                    "Tried to lay out text node individually",
                );

                #[cfg(not(feature = "tracing"))]
                let _ = data;

                taffy::LayoutOutput::HIDDEN
                // unreachable!();

                // compute_leaf_layout(inputs, &node.style, |known_dimensions, available_space| {
                //     let context = TextContext {
                //         text_content: &data.content.trim(),
                //         writing_mode: WritingMode::Horizontal,
                //     };
                //     let font_metrics = FontMetrics {
                //         char_width: 8.0,
                //         char_height: 16.0,
                //     };
                //     text_measure_function(
                //         known_dimensions,
                //         available_space,
                //         &context,
                //         &font_metrics,
                //     )
                // })
            }
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                // TODO: deduplicate with single-line text input
                if *element_data.name.local == *"textarea" {
                    let rows = element_data
                        .attr(local_name!("rows"))
                        .and_then(|val| val.parse::<f32>().ok())
                        .unwrap_or(2.0);

                    let cols = element_data
                        .attr(local_name!("cols"))
                        .and_then(|val| val.parse::<f32>().ok());

                    let output = compute_leaf_layout(
                        inputs,
                        &node.layout_style(),
                        resolve_calc_value,
                        |_known_size, _available_space| taffy::Size {
                            width: cols
                                .map(|cols| cols * font_size.unwrap_or(16.0) * 0.6)
                                .unwrap_or(300.0),
                            height: resolved_line_height.unwrap_or(16.0) * rows,
                        },
                    );
                    if inputs.run_mode == RunMode::PerformLayout {
                        let pb = {
                            let style = node.layout_style();
                            style
                                .padding()
                                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                                + style
                                    .border()
                                    .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                        };
                        let content_width = (output.size.width - pb.horizontal_axis_sum()).max(0.0);
                        let doc = &mut *self.doc;
                        let node = &mut doc.nodes[dom_node_id(node_id)];
                        if let Some(input) = node
                            .data
                            .downcast_element_mut()
                            .and_then(|el| el.text_input_data_mut())
                        {
                            input.set_wrap_width(Some(content_width));
                            input.editor.refresh_layout(
                                &mut doc.font_ctx.lock().unwrap(),
                                &mut doc.layout_ctx,
                            );
                        }
                    }
                    return output;
                }

                if *element_data.name.local == *"input" {
                    match element_data.attr(local_name!("type")) {
                        // if the input type is hidden, hide it
                        Some("hidden") => {
                            return taffy::LayoutOutput::HIDDEN;
                        }
                        Some("checkbox") => {
                            return compute_leaf_layout(
                                inputs,
                                &node.layout_style(),
                                resolve_calc_value,
                                |_known_size, _available_space| {
                                    let size = node.layout_style().size();
                                    let width = size.width.resolve_or_zero(
                                        inputs.parent_size.width,
                                        resolve_calc_value,
                                    );
                                    let height = size.height.resolve_or_zero(
                                        inputs.parent_size.height,
                                        resolve_calc_value,
                                    );
                                    let min_size = width.min(height);
                                    taffy::Size {
                                        width: min_size,
                                        height: min_size,
                                    }
                                },
                            );
                        }
                        None
                        | Some(
                            "text" | "password" | "email" | "number" | "tel" | "url" | "search",
                        ) => {
                            return compute_leaf_layout(
                                inputs,
                                &node.layout_style(),
                                resolve_calc_value,
                                |_known_size, _available_space| taffy::Size {
                                    width: match inputs.available_space.width {
                                        AvailableSpace::Definite(limit) => limit.min(300.0),
                                        AvailableSpace::MinContent => 0.0,
                                        AvailableSpace::MaxContent => 300.0,
                                    },
                                    height: resolved_line_height.unwrap_or(16.0),
                                },
                            );
                        }
                        _ => {}
                    }
                }

                if is_replaced_element(&element_data.name.local) {
                    let replaced_context = replaced_context(element_data, is_vertical);

                    let mut style = node.layout_style();
                    style.set_percent_basis(orthogonal_percent_basis);
                    return compute_replaced_layout(
                        inputs,
                        &style,
                        resolve_calc_value,
                        &replaced_context,
                        flex_item_measure,
                    );
                }

                if node.flags.is_table_root() {
                    // The space available to an absolutely positioned table never exceeds
                    // the size of its containing block (less the table's margins), even
                    // when negative insets would otherwise add to it
                    // (https://drafts.csswg.org/css-tables-3/#abspos).
                    let mut inputs = inputs;
                    if self.nodes[dom_node_id(node_id)].is_out_of_flow() {
                        let margin = self.nodes[dom_node_id(node_id)]
                            .layout_style()
                            .margin()
                            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
                        let max_available_space = inputs
                            .parent_size
                            .maybe_sub(margin.sum_axes())
                            .maybe_max(taffy::Size::ZERO);
                        inputs.available_space =
                            inputs.available_space.maybe_min(max_available_space);
                    }

                    let SpecialElementData::TableRoot(context) = &self.nodes[dom_node_id(node_id)]
                        .data
                        .downcast_element()
                        .unwrap()
                        .special_data
                    else {
                        panic!("Node marked as table root but doesn't have TableContext");
                    };
                    let context = Arc::clone(context);

                    let flex_item_style = flex_item_measure.then(|| taffy::Style {
                        size: taffy::Size {
                            width: taffy::Dimension::auto(),
                            height: taffy::Dimension::auto(),
                        },
                        ..context.style.clone()
                    });
                    let mut table_wrapper = TableTreeWrapper {
                        doc: self,
                        ctx: context,
                        flex_item_style,
                    };
                    let mut output = compute_grid_layout(&mut table_wrapper, node_id, inputs);

                    // Absolutely positioned children take no part in the table grid. Their
                    // static position is the top-left of the table's content box.
                    let context = table_wrapper.ctx;
                    if inputs.run_mode == RunMode::PerformLayout && !context.oof_children.is_empty()
                    {
                        let style = &context.style;
                        let parent_width = inputs.parent_size.width;
                        let padding = style
                            .padding
                            .resolve_or_zero(parent_width, resolve_calc_value);
                        let border = style
                            .border
                            .resolve_or_zero(parent_width, resolve_calc_value);
                        let static_position = taffy::Point {
                            x: padding.left + border.left,
                            y: padding.top + border.top,
                        }
                        .map(|pos| AxisStaticPosition::from_edge(pos, AxisStaticEdge::Start));
                        let in_flow_count = context.cells.len();
                        for (idx, (child_id, position)) in context.oof_children.iter().enumerate() {
                            output.oof_candidates.push(OofCandidate {
                                node: taffy_node_id(*child_id),
                                order: (in_flow_count + idx) as u32,
                                position: *position,
                                static_position,
                            });
                        }
                    }

                    // HACK: Cap scrollable overflow at node size to prevent scrolling
                    let overflow = output.scrollable_overflow_rect;
                    output.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
                        taffy::Rect {
                            left: 0.0,
                            top: 0.0,
                            right: overflow.right().min(output.size.width),
                            bottom: overflow.bottom().min(output.size.height),
                        },
                        output.scrollable_overflow_rect.is_reversed(),
                    );

                    return output;
                }

                if node.flags.is_inline_root() {
                    return self.compute_inline_layout(dom_node_id(node_id), inputs, block_ctx);
                }

                // The default CSS file will set
                match node.taffy_display() {
                    display @ (Display::Block | Display::FlowRoot) => {
                        if self.is_multicol_container(node_id) {
                            compute_multicol_layout(self, node_id, inputs)
                        } else {
                            // A flow-root does not participate in its parent's block context
                            let block_ctx = block_ctx.filter(|_| display == Display::Block);
                            compute_block_layout(self, node_id, inputs, block_ctx)
                        }
                    }
                    Display::Flex => {
                        #[cfg(feature = "writing-mode")]
                        {
                            self.current_align_axis_is_inline = node.is_column_flex_container();
                        }
                        compute_flexbox_layout(self, node_id, inputs)
                    }
                    Display::Grid => compute_grid_layout(self, node_id, inputs),
                    Display::GridLanes => compute_grid_lanes_layout(self, node_id, inputs),
                    Display::None => taffy::LayoutOutput::HIDDEN,
                }
            }
            NodeData::Document(_) => compute_block_layout(self, node_id, inputs, None),

            _ => taffy::LayoutOutput::HIDDEN,
        }
    }
}

fn replaced_context(element_data: &crate::node::ElementData, is_vertical: bool) -> ReplacedContext {
    // Width/height attributes are presentational hints mapped to the CSS
    // width/height properties by
    // `synthesize_presentational_hints_for_legacy_attributes`, so they
    // are already part of the style. They are only read here for the
    // elements whose attributes determine their *intrinsic* size
    // (canvas, and custom widgets on canvas tags).
    let attr_size = taffy::Size {
        width: element_data
            .attr(local_name!("width"))
            .and_then(|val| val.parse::<f32>().ok()),
        height: element_data
            .attr(local_name!("height"))
            .and_then(|val| val.parse::<f32>().ok()),
    };

    // Get the element's intrinsic dimensions and default object size
    let (intrinsic_sizes, default_object_size) = match &element_data.special_data {
        SpecialElementData::Image(image_data) => match &**image_data {
            ImageData::Raster(image) => {
                let (width, height) = (image.width as f32, image.height as f32);
                (
                    IntrinsicSizes {
                        width: Some(width),
                        height: Some(height),
                        ratio: Some(width / height),
                    },
                    DEFAULT_OBJECT_SIZE,
                )
            }
            #[cfg(feature = "svg")]
            ImageData::Svg(svg) => {
                let mut width = svg.intrinsic_width();
                let mut height = svg.intrinsic_height();
                // An SVG with no declared dimensions and no viewBox has no
                // intrinsic dimensions per CSS, but usvg still resolves a
                // concrete size; use it in place of the default object size.
                if width.is_none() && height.is_none() && svg.viewbox_aspect_ratio().is_none() {
                    let size = svg.tree.size();
                    width = Some(size.width());
                    height = Some(size.height());
                }
                (
                    IntrinsicSizes {
                        width,
                        height,
                        ratio: Some(svg.aspect_ratio()),
                    },
                    DEFAULT_OBJECT_SIZE,
                )
            }
            ImageData::None => (IntrinsicSizes::default(), taffy::Size::ZERO),
        },
        SpecialElementData::Canvas(_)
        | SpecialElementData::SubDocument(_)
        | SpecialElementData::None => tag_intrinsic_sizes(&element_data.name.local, attr_size),
        #[cfg(feature = "custom-widget")]
        SpecialElementData::CustomWidget(widget_data) => {
            let (fallback, default_object_size) =
                tag_intrinsic_sizes(&element_data.name.local, attr_size);
            // A canvas's content attributes determine its intrinsic size,
            // overriding the widget-reported one; the widget-reported size
            // in turn overrides the tag's fallback.
            let attr_intrinsic = if *element_data.name.local == local_name!("canvas") {
                attr_size
            } else {
                taffy::Size::NONE
            };
            let attr_ratio = match (attr_intrinsic.width, attr_intrinsic.height) {
                (Some(w), Some(h)) => Some(w / h),
                _ => None,
            };
            let widget_sizes = widget_data.widget.intrinsic_sizes();
            (
                IntrinsicSizes {
                    width: attr_intrinsic
                        .width
                        .or(widget_sizes.width)
                        .or(fallback.width),
                    height: attr_intrinsic
                        .height
                        .or(widget_sizes.height)
                        .or(fallback.height),
                    ratio: attr_ratio.or(widget_sizes.ratio).or(fallback.ratio),
                },
                default_object_size,
            )
        }
        _ => unreachable!(),
    };

    let (intrinsic_sizes, default_object_size) = if is_vertical {
        // Intrinsic sizes are physical; the element's algorithm runs in its own writing mode
        (
            crate::layout::replaced::IntrinsicSizes {
                width: intrinsic_sizes.height,
                height: intrinsic_sizes.width,
                ratio: intrinsic_sizes.ratio.map(|ratio| 1.0 / ratio),
            },
            default_object_size.transpose(),
        )
    } else {
        (intrinsic_sizes, default_object_size)
    };

    ReplacedContext {
        intrinsic_sizes,
        default_object_size,
    }
}

impl TraversePartialTree for LayoutPassState<'_> {
    type ChildIter<'a>
        = RefCellChildIter<'a>
    where
        Self: 'a;

    fn child_ids(&self, node_id: NodeId) -> Self::ChildIter<'_> {
        let layout_children = self.node_from_id(node_id).layout_children.borrow(); //.unwrap().as_ref();
        RefCellChildIter::new(Ref::map(layout_children, |children| {
            children.as_ref().map(|c| c.as_slice()).unwrap_or(&[])
        }))
    }

    fn child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id)
            .layout_children
            .borrow()
            .as_ref()
            .map(|c| c.len())
            .unwrap_or(0)
    }

    fn get_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(
            self.node_from_id(node_id)
                .layout_children
                .borrow()
                .as_ref()
                .unwrap()[index],
        )
    }
}
impl TraverseTree for LayoutPassState<'_> {}

impl LayoutPassState<'_> {
    fn dispatch_intrinsic_widths(
        &mut self,
        node_id: NodeId,
        inputs: IntrinsicWidthsInput,
    ) -> IntrinsicWidthsOutput {
        let id = dom_node_id(node_id);
        let node = &self.nodes[id];
        match &node.data {
            NodeData::Element(element) | NodeData::AnonymousBlock(element) => {
                if node.layout_style().box_generation_mode() == BoxGenerationMode::None {
                    return IntrinsicWidthsOutput::default();
                }
                let min_max = |min, max| IntrinsicWidthsOutput {
                    sizes: taffy::IntrinsicSizes {
                        min_content: min,
                        max_content: max,
                    },
                    depends_on_block_constraints: false,
                };
                if element.name.local == local_name!("textarea") {
                    let width = element
                        .attr(local_name!("cols"))
                        .and_then(|cols| cols.parse::<f32>().ok())
                        .map_or(300.0, |cols| {
                            let font_size = node.primary_styles().map_or(16.0, |style| {
                                style.slow_clone_font_size().used_size().px()
                            });
                            cols * font_size * 0.6
                        });
                    return min_max(width, width);
                }
                if element.name.local == local_name!("input") {
                    match element.attr(local_name!("type")) {
                        Some("hidden" | "checkbox") => return min_max(0.0, 0.0),
                        None
                        | Some(
                            "text" | "password" | "email" | "number" | "tel" | "url" | "search",
                        ) => {
                            return min_max(0.0, 300.0);
                        }
                        _ => {}
                    }
                }
                if is_replaced_element(&element.name.local) {
                    #[cfg(feature = "writing-mode")]
                    let is_vertical = node.writing_mode().is_vertical();
                    #[cfg(not(feature = "writing-mode"))]
                    let is_vertical = false;
                    return replaced::compute_replaced_intrinsic_widths(
                        inputs,
                        &replaced_context(element, is_vertical),
                    );
                }
                if node.flags.is_table_root() {
                    let SpecialElementData::TableRoot(context) = &element.special_data else {
                        panic!("Node marked as table root but doesn't have TableContext");
                    };
                    let mut table = TableTreeWrapper {
                        ctx: Arc::clone(context),
                        doc: self,
                        flex_item_style: None,
                    };
                    return taffy::compute_grid_intrinsic_widths(&mut table, node_id, inputs);
                }
                if node.flags.is_inline_root() {
                    return self.compute_inline_intrinsic_widths(id, inputs);
                }
                match node.taffy_display() {
                    Display::Block | Display::FlowRoot if self.is_multicol_container(node_id) => {
                        multicol::compute_multicol_intrinsic_widths(self, node_id, inputs)
                    }
                    Display::Block | Display::FlowRoot => {
                        taffy::compute_block_intrinsic_widths(self, node_id, inputs)
                    }
                    Display::Flex => {
                        #[cfg(feature = "writing-mode")]
                        {
                            self.current_align_axis_is_inline = node.is_column_flex_container();
                        }
                        taffy::compute_flexbox_intrinsic_widths(self, node_id, inputs)
                    }
                    Display::Grid => taffy::compute_grid_intrinsic_widths(self, node_id, inputs),
                    Display::GridLanes => {
                        taffy::compute_grid_lanes_intrinsic_widths(self, node_id, inputs)
                    }
                    Display::None => IntrinsicWidthsOutput::default(),
                }
            }
            NodeData::Document(_) => taffy::compute_block_intrinsic_widths(self, node_id, inputs),
            _ => IntrinsicWidthsOutput::default(),
        }
    }
}

impl LayoutPartialTree for LayoutPassState<'_> {
    type CoreContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type CustomIdent = Atom;

    fn get_core_container_style(&self, node_id: NodeId) -> Self::CoreContainerStyle<'_> {
        #[cfg(feature = "writing-mode")]
        let mut style = {
            // Container styles are read by the node's own algorithm (or, for the containing block
            // of an out-of-flow box, by that box's algorithm) and are expressed in the node's writing mode.
            let dom_id = dom_node_id(node_id);
            let mut style = self.nodes[dom_id].layout_style_in(self.layout_wm_of(dom_id));
            style.set_percent_basis(self.orthogonal_percent_basis_of(dom_id));
            style
        };
        #[cfg(not(feature = "writing-mode"))]
        let mut style = self.node_from_id(node_id).layout_style();

        style.flags.set(
            stylo_taffy::StyleFlags::FLEX_ITEM_MEASURE,
            self.flex_item_measure == Some(node_id),
        );
        style
    }

    fn set_unrounded_layout(&mut self, node_id: NodeId, layout: &Layout) {
        *self.node_from_id_mut(node_id).unrounded_layout_mut() = *layout;
    }

    fn resolve_calc_value(&self, calc: CalcHandle, parent_size: f32) -> f32 {
        resolve_calc_value(calc, parent_size)
    }

    #[inline(always)]
    fn compute_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> taffy::LayoutOutput {
        compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| {
            tree.compute_child_layout_internal(node_id, inputs, None)
        })
    }

    fn compute_intrinsic_widths(
        &mut self,
        node_id: NodeId,
        inputs: IntrinsicWidthsInput,
    ) -> IntrinsicWidthsOutput {
        if !matches!(
            self.node_from_id(node_id).data,
            NodeData::Document(_) | NodeData::Element(_) | NodeData::AnonymousBlock(_)
        ) {
            return IntrinsicWidthsOutput::default();
        }
        #[cfg(feature = "writing-mode")]
        {
            self.compute_intrinsic_widths_in_own_wm(node_id, inputs)
        }
        #[cfg(not(feature = "writing-mode"))]
        taffy::compute_cached_intrinsic_widths(
            self,
            node_id,
            inputs,
            Self::dispatch_intrinsic_widths,
        )
    }
}

impl LayoutContainingBlock for LayoutPassState<'_> {
    type OofItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_oof_item_style(&self, node_id: NodeId) -> Self::OofItemStyle<'_> {
        self.child_layout_style(self.node_from_id(node_id))
    }

    fn clear_hoisted_children(&mut self, node_id: NodeId) {
        self.doc.clear_hoisted_children(self.node_from_id(node_id));
    }

    fn add_hoisted_children(&mut self, node_id: NodeId, hoisted: &[NodeId]) {
        let containing_block = dom_node_id(node_id);
        let node = self.node_from_id(node_id);
        node.hoisted_children
            .borrow_mut()
            .extend(hoisted.iter().copied().map(dom_node_id));
        for &hoisted_id in hoisted {
            self.node_from_id(hoisted_id)
                .oof_containing_block
                .set(Some(containing_block));
        }
    }

    fn get_detailed_layout_info(&self, node_id: NodeId) -> &DetailedLayoutInfo<Atom> {
        self.node_from_id(node_id)
            .element_data()
            .map(|element| &element.detailed_layout_info)
            .unwrap_or(&DetailedLayoutInfo::None)
    }
}

impl taffy::CacheTree for LayoutPassState<'_> {
    fn cache_get_intrinsic_widths(&self, node_id: NodeId) -> Option<taffy::IntrinsicSizes> {
        self.node_from_id(node_id)
            .try_layout_data()?
            .cache
            .get_intrinsic_widths()
    }

    fn cache_store_intrinsic_widths(&mut self, node_id: NodeId, sizes: taffy::IntrinsicSizes) {
        self.node_from_id_mut(node_id)
            .cache_mut()
            .store_intrinsic_widths(sizes);
    }

    #[inline]
    fn cache_get(
        &self,
        node_id: NodeId,
        inputs: &taffy::LayoutInput,
    ) -> Option<taffy::LayoutOutput> {
        self.node_from_id(node_id)
            .try_layout_data()?
            .cache
            .get(inputs)
    }

    #[inline]
    fn cache_store(
        &mut self,
        node_id: NodeId,
        inputs: &taffy::LayoutInput,
        layout_output: taffy::LayoutOutput,
    ) {
        self.node_from_id_mut(node_id)
            .cache_mut()
            .store(inputs, layout_output);
    }

    #[inline]
    fn cache_clear(&mut self, node_id: NodeId) {
        self.node_from_id_mut(node_id).clear_layout_cache();
    }
}

impl taffy::LayoutBlockContainer for LayoutPassState<'_> {
    type BlockContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type BlockItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_block_container_style(&self, node_id: NodeId) -> Self::BlockContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_block_child_style(&self, child_node_id: NodeId) -> Self::BlockItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    #[inline(always)]
    fn compute_block_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| {
            tree.compute_child_layout_internal(node_id, inputs, block_ctx)
        })
    }
}

impl MulticolContainerStyle for TaffyStyloStyle<ComputedStyleRef<'_>> {
    fn column_count(&self) -> Option<u16> {
        match self.style.get_column().column_count {
            ColumnCount::Integer(count) => Some(count.0.clamp(1, u16::MAX as i32) as u16),
            ColumnCount::Auto => None,
        }
    }

    fn column_width(&self) -> Option<f32> {
        match self.style.get_column().column_width {
            StyloLengthPercentageOrAuto::LengthPercentage(width) => Some(width.0.px()),
            StyloLengthPercentageOrAuto::Auto => None,
        }
    }

    fn column_gap(&self) -> taffy::LengthPercentage {
        match &self.style.get_position().column_gap {
            LengthPercentageOrNormal::LengthPercentage(gap) => {
                stylo_taffy::convert::length_percentage(&gap.0)
            }
            // The used value of `column-gap: normal` is `1em` in multi-column layout
            LengthPercentageOrNormal::Normal => taffy::LengthPercentage::length(
                self.style.get_font().font_size.computed_size().px(),
            ),
        }
    }
}

impl LayoutMulticolContainer for LayoutPassState<'_> {
    type MulticolContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_multicol_container_style(&self, node_id: NodeId) -> Self::MulticolContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.node_from_id(node_id).unrounded_layout()
    }
}

impl LayoutPassState<'_> {
    /// Whether a block container is laid out as a multi-column container. Containers with a
    /// `column-span: all` child are not, as spanners are not supported: laying them out as a
    /// single column keeps the spanner at its full width.
    fn is_multicol_container(&self, node_id: NodeId) -> bool {
        let node = self.node_from_id(node_id);
        let is_multicol = node
            .primary_styles()
            .is_some_and(|styles| styles.get_column().is_multicol());
        is_multicol
            && !node.layout_children.borrow().iter().flatten().any(|id| {
                self.nodes[*id]
                    .primary_styles()
                    .is_some_and(|styles| styles.get_column().column_span == ColumnSpan::All)
            })
    }
}

impl taffy::LayoutFlexboxContainer for LayoutPassState<'_> {
    type FlexboxContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type FlexboxItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, node_id: NodeId) -> Self::FlexboxContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_flexbox_child_style(&self, child_node_id: NodeId) -> Self::FlexboxItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    fn compute_flex_item_layout(
        &mut self,
        child_node_id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> taffy::LayoutOutput {
        let known = inputs.known_dimensions;
        let definite = inputs.known_dimensions_are_definite;
        if known.width.is_some() && known.height.is_some() && definite.width && definite.height {
            return self.compute_child_layout(child_node_id, inputs);
        }
        let needs_parent_sizing = {
            let style = self.get_core_container_style(child_node_id);
            let size = style.size();
            !size.width.is_auto() || !size.height.is_auto() || style.is_replaced()
        };
        if !needs_parent_sizing {
            return self.compute_child_layout(child_node_id, inputs);
        }
        // The standalone layout cache doesn't distinguish probes whose preferred size is
        // applied by the flex parent from those whose preferred size is applied by the child.
        let previous = self.flex_item_measure.replace(child_node_id);
        let output = self.compute_child_layout_internal(child_node_id, inputs, None);
        self.flex_item_measure = previous;
        output
    }
}

impl taffy::LayoutGridContainer for LayoutPassState<'_> {
    type GridContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type GridItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_grid_container_style(&self, node_id: NodeId) -> Self::GridContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: NodeId) -> Self::GridItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    fn set_detailed_grid_info(
        &mut self,
        node_id: NodeId,
        detailed_grid_info: taffy::DetailedGridInfo<Atom>,
    ) {
        let node = self.node_from_id_mut(node_id);
        if let Some(element) = node.element_data_mut() {
            element.detailed_layout_info = DetailedLayoutInfo::Grid(Box::new(detailed_grid_info));
        }
    }

    fn set_detailed_grid_lanes_info(
        &mut self,
        node_id: NodeId,
        detailed_grid_lanes_info: taffy::DetailedGridLanesInfo<Atom>,
    ) {
        let node = self.node_from_id_mut(node_id);
        if let Some(element) = node.element_data_mut() {
            element.detailed_layout_info =
                DetailedLayoutInfo::GridLanes(Box::new(detailed_grid_lanes_info));
        }
    }
}

impl RoundTree for LayoutPassState<'_> {
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.node_from_id(node_id).unrounded_layout()
    }

    fn set_final_layout(&mut self, node_id: NodeId, layout: &Layout) {
        *self.node_from_id_mut(node_id).final_layout_mut() = *layout;
        self.clamp_node_scroll_offset(dom_node_id(node_id));
    }

    fn is_out_of_flow(&self, node_id: NodeId) -> bool {
        self.node_from_id(node_id)
            .out_of_flow
            .load(core::sync::atomic::Ordering::Relaxed)
    }

    fn hoisted_child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id).hoisted_children.borrow().len()
    }

    fn get_hoisted_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(self.node_from_id(node_id).hoisted_children.borrow()[index])
    }
}

pub(crate) struct TaffyDebugTree<'doc>(pub(crate) &'doc BaseDocument);

impl TaffyDebugTree<'_> {
    fn node_from_id(&self, node_id: NodeId) -> &Node {
        &self.0.nodes[dom_node_id(node_id)]
    }
}

impl TraversePartialTree for TaffyDebugTree<'_> {
    type ChildIter<'a>
        = RefCellChildIter<'a>
    where
        Self: 'a;

    fn child_ids(&self, node_id: NodeId) -> Self::ChildIter<'_> {
        let layout_children = self.node_from_id(node_id).layout_children.borrow();
        RefCellChildIter::new(Ref::map(layout_children, |children| {
            children.as_ref().map(|c| c.as_slice()).unwrap_or(&[])
        }))
    }

    fn child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id)
            .layout_children
            .borrow()
            .as_ref()
            .map(|c| c.len())
            .unwrap_or(0)
    }

    fn get_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(
            self.node_from_id(node_id)
                .layout_children
                .borrow()
                .as_ref()
                .unwrap()[index],
        )
    }
}

impl TraverseTree for TaffyDebugTree<'_> {}

impl PrintTree for TaffyDebugTree<'_> {
    fn get_debug_label(&self, node_id: NodeId) -> &'static str {
        let node = &self.node_from_id(node_id);

        match node.data {
            NodeData::Document(_) => "DOCUMENT",
            // NodeData::Doctype { .. } => return "DOCTYPE",
            NodeData::Text { .. } => node.node_debug_str().leak(),
            NodeData::Comment { .. } => "COMMENT",
            NodeData::AnonymousBlock(_) => "ANONYMOUS BLOCK",
            NodeData::Element(_) => {
                let style = node.layout_style();
                let display = match node.taffy_display() {
                    Display::Flex => match taffy::FlexboxContainerStyle::flex_direction(&style) {
                        FlexDirection::Row | FlexDirection::RowReverse => "FLEX ROW",
                        FlexDirection::Column | FlexDirection::ColumnReverse => "FLEX COL",
                    },
                    Display::Grid => "GRID",
                    Display::GridLanes => "GRID LANES",
                    Display::Block => "BLOCK",
                    Display::FlowRoot => "FLOW ROOT",
                    Display::None => "NONE",
                };
                format!("{} ({})", node.node_debug_str(), display).leak()
            } // NodeData::ProcessingInstruction { .. } => return "PROCESSING INSTRUCTION",
        }
    }

    fn get_final_layout(&self, node_id: NodeId) -> Layout {
        *self.node_from_id(node_id).final_layout()
    }
}

// pub struct ChildIter<'a>(std::slice::Iter<'a, usize>);
// impl<'a> Iterator for ChildIter<'a> {
//     type Item = NodeId;
//     fn next(&mut self) -> Option<Self::Item> {
//         self.0.next().copied().map(NodeId::from)
//     }
// }

pub struct RefCellChildIter<'a> {
    items: Ref<'a, [crate::NodeId]>,
    idx: usize,
}
impl<'a> RefCellChildIter<'a> {
    fn new(items: Ref<'a, [crate::NodeId]>) -> RefCellChildIter<'a> {
        RefCellChildIter { items, idx: 0 }
    }
}

impl Iterator for RefCellChildIter<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<Self::Item> {
        self.items.get(self.idx).map(|id| {
            self.idx += 1;
            taffy_node_id(*id)
        })
    }
}
