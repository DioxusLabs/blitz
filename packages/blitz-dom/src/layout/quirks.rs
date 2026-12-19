//! The quirks-mode rules for the root and the body of a quirks-mode document.
//!
//! In quirks mode the `html` element fills the viewport and the `body` element fills the
//! `html` element (the quirks standard, §3.6 and §3.7). Both rules are about the *used*
//! height of a box, and a used height is not something a stylesheet can say: the rule is a
//! border box of the viewport's height less the box's own margins, and no `height` or
//! `min-height` declaration can say that. The layout applies the rules here instead, as a
//! minimum height on the two boxes.
//!
//! A minimum is what the rules come to: they take the larger of the viewport's height and the
//! height the box would have anyway, so a document whose content is taller than the viewport
//! still grows with its content, and one whose content is shorter has the viewport's height.
//!
//! The rules are written in terms of the block axis, which for a horizontal writing mode is
//! the vertical one. A document with a vertical writing mode is laid out with the rules for
//! its horizontal axis, which the rules do not ask for.

use style::properties::ComputedValues;
use style::properties::generated::longhands::box_sizing::computed_value::T as BoxSizing;
use style::values::computed::length_percentage::Unpacked;
use style::values::computed::{BorderSideWidth, LengthPercentage};
use style::values::generics::NonNegative;
use style::values::generics::length::{GenericMargin, GenericSize};
use style::values::specified::border::BorderStyle;
use style::values::specified::box_::{Display, DisplayInside, DisplayOutside};

use blitz_traits::node_id::NodeId;
#[cfg(feature = "floats")]
use stylo_taffy::CopyStyleGetters;

use crate::document::BaseDocument;
use crate::node::Node;
use crate::quirks::QuirksMode;

/// A margin value: a length, a percentage, `auto`, or one of the anchor-sizing functions.
type MarginVal = GenericMargin<LengthPercentage>;
/// A `height` or `width` value.
type Size = GenericSize<NonNegative<LengthPercentage>>;

/// The minimum heights the quirks-mode rules give the root and the body of a document.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Floors {
    /// The document element and the minimum height the rules give it, in the terms of the box's
    /// own `box-sizing`.
    pub(crate) root: Option<(NodeId, f32)>,
    /// The body element and the minimum height the rules give it, in the terms of the box's own
    /// `box-sizing`.
    pub(crate) body: Option<(NodeId, f32)>,
}

/// The measurements the rules need from a box.
struct Edges {
    /// The used margins on the block axis, top and bottom together.
    block_margin: f32,
    /// The used padding and border on the block axis, top and bottom together.
    block_padding_border: f32,
    /// The used margins on the inline axis, left and right together.
    inline_margin: f32,
    /// The used padding and border on the inline axis, left and right together.
    inline_padding_border: f32,
    /// Whether the box's height is its border box rather than its content box.
    border_box: bool,
    /// The box's own `min-height`, in the terms of its `box-sizing`.
    min_height: Option<f32>,
}

/// The floors for a document, from the mode it is in.
pub(crate) fn floors_for(doc: &BaseDocument) -> Floors {
    let root = doc.try_root_element();
    let body = root.and_then(|root| body_of(doc, root));
    let viewport = doc.stylist.device().au_viewport_size();
    Floors::for_document(
        doc.quirks_mode(),
        root,
        body,
        (viewport.width.to_f32_px(), viewport.height.to_f32_px()),
    )
}

/// The document's body element, if it has one.
fn body_of<'doc>(doc: &'doc BaseDocument, root: &Node) -> Option<&'doc Node> {
    root.children.iter().find_map(|id| {
        let node = doc.get_node(*id)?;
        node.data
            .downcast_element()
            .is_some_and(|element| element.name.local == markup5ever::local_name!("body"))
            .then_some(node)
    })
}

impl Floors {
    /// The floors for a document in `mode`.
    ///
    /// `root` is the document element and `body` the document's body element; `viewport` is
    /// the size of the initial containing block in CSS pixels.
    pub(crate) fn for_document(
        mode: QuirksMode,
        root: Option<&Node>,
        body: Option<&Node>,
        viewport: (f32, f32),
    ) -> Floors {
        let mut floors = Floors::default();
        // The rules apply to quirks-mode documents only: a limited-quirks document is laid out
        // by the CSS rules alone.
        if mode != QuirksMode::Quirks {
            return floors;
        }
        let (width, height) = viewport;
        let Some(root) = root else {
            return floors;
        };
        let Some(root_style) = root.primary_styles() else {
            return floors;
        };
        // The rules apply to a root element whose height is not set: a root element with a
        // height of its own is laid out by the CSS rules alone.
        if !height_is_auto(&root_style) {
            return floors;
        }
        let Some(root_edges) = edges(&root_style, width, height) else {
            return floors;
        };

        // The root element fills the viewport: its border box is the viewport's height less its
        // own margins (§3.6).
        let root_border_box = height - root_edges.block_margin;
        let root_content_box = root_border_box - root_edges.block_padding_border;
        floors.root = Some((
            root.id,
            minimum(
                root_border_box,
                root_content_box,
                root_edges.border_box,
                root_edges.min_height,
            ),
        ));

        // The body fills the html element: its border box is the html element's content box
        // less its own margins (§3.7).
        let Some(body) = body else {
            return floors;
        };
        let Some(body_style) = body.primary_styles() else {
            return floors;
        };
        if !height_is_auto(&body_style) || !body_is_in_flow(&body_style) {
            return floors;
        }
        // The body's margins and padding resolve against the html element's content width.
        let containing_width = width - root_edges.inline_margin - root_edges.inline_padding_border;
        let Some(body_edges) = edges(&body_style, containing_width, root_content_box) else {
            return floors;
        };
        let body_border_box = root_content_box - body_edges.block_margin;
        let body_content_box = body_border_box - body_edges.block_padding_border;
        floors.body = Some((
            body.id,
            minimum(
                body_border_box,
                body_content_box,
                body_edges.border_box,
                body_edges.min_height,
            ),
        ));
        floors
    }
}

/// The minimum height a box gets, in the terms of its own `box-sizing`.
fn minimum(
    border_box: f32,
    content_box: f32,
    sizes_with_border_box: bool,
    own_min_height: Option<f32>,
) -> f32 {
    let floor = if sizes_with_border_box {
        border_box
    } else {
        content_box
    };
    // The box's own `min-height` is a floor as well, and the larger of the two wins.
    own_min_height.map_or(floor, |own| own.max(floor))
}

/// Whether the box's height is not set, which is when the quirks-mode rules apply to it.
fn height_is_auto(style: &ComputedValues) -> bool {
    matches!(style.get_position().height, Size::Auto)
}

/// Whether the body is laid out in flow, which the quirks-mode rules ask for.
fn body_is_in_flow(style: &ComputedValues) -> bool {
    let position = stylo_taffy::convert::position(style.get_box().position);
    if matches!(position, taffy::Position::Absolute | taffy::Position::Fixed) {
        return false;
    }
    #[cfg(feature = "floats")]
    if !matches!(style.clone_float(), style::values::computed::Float::None) {
        return false;
    }
    !is_inline_level(&style.get_box().display)
}

/// Whether the box is inline-level, which the quirks-mode rules exclude.
fn is_inline_level(display: &Display) -> bool {
    match (display.outside(), display.inside()) {
        (DisplayOutside::Inline, _) => true,
        // An inline block is a flow root inside a block, as a flow root is.
        (DisplayOutside::Block, DisplayInside::FlowRoot) => true,
        _ => false,
    }
}

/// The measurements the rules need from a box, or `None` when one of them cannot be known
/// without laying the box out.
fn edges(style: &ComputedValues, containing_width: f32, containing_height: f32) -> Option<Edges> {
    let margin = style.get_margin();
    let block_margin = used_margin(&margin.margin_top, containing_width)?
        + used_margin(&margin.margin_bottom, containing_width)?;
    let inline_margin = used_margin(&margin.margin_left, containing_width)?
        + used_margin(&margin.margin_right, containing_width)?;

    let padding = style.get_padding();
    let block_padding = used_length(&padding.padding_top.0, containing_width)?
        + used_length(&padding.padding_bottom.0, containing_width)?;
    let inline_padding = used_length(&padding.padding_left.0, containing_width)?
        + used_length(&padding.padding_right.0, containing_width)?;

    let border = style.get_border();
    let block_border = border_width(&border.border_top_width, border.border_top_style)
        + border_width(&border.border_bottom_width, border.border_bottom_style);
    let inline_border = border_width(&border.border_left_width, border.border_left_style)
        + border_width(&border.border_right_width, border.border_right_style);

    let min_height = match &style.get_position().height {
        Size::Auto => None,
        Size::LengthPercentage(length) => Some(used_length(&length.0, containing_height)?),
        // The sizing keywords are not lengths.
        _ => return None,
    };

    Some(Edges {
        block_margin,
        block_padding_border: block_padding + block_border,
        inline_margin,
        inline_padding_border: inline_padding + inline_border,
        border_box: matches!(style.get_position().box_sizing, BoxSizing::BorderBox),
        min_height,
    })
}

/// The used width of a border side, in pixels. A border with no style has no width.
fn border_width(width: &BorderSideWidth, style: BorderStyle) -> f32 {
    if style.none_or_hidden() {
        return 0.0;
    }
    width.0.to_f32_px()
}

/// The used value of a margin, in pixels. A percentage resolves against the containing block's
/// width.
fn used_margin(value: &MarginVal, containing_width: f32) -> Option<f32> {
    match value {
        MarginVal::Auto => Some(0.0),
        MarginVal::LengthPercentage(length) => used_length(length, containing_width),
        // The anchor-sizing functions need the anchor, which the layout has not found yet.
        _ => None,
    }
}

/// The used value of a length or percentage, in pixels, or `None` when it is a `calc()`, which
/// the layout resolves itself.
fn used_length(value: &LengthPercentage, basis: f32) -> Option<f32> {
    match value.unpack() {
        Unpacked::Length(length) => Some(length.px()),
        Unpacked::Percentage(percentage) => Some(percentage.0 * basis),
        Unpacked::Calc(_) => None,
    }
}
