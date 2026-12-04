//! Outside list markers laid out by Parley.

use blitz_traits::node_id::NodeId;
use parley::FontFamily;
use style::properties::ComputedValues;

use super::build::BULLET_FONT_FAMILY;
use crate::{ParleyTextContext, TextBrush, stylo_to_parley};
use blitz_text::{Marker, TMarkerLayout};

/// An outside list marker, laid out by Parley.
#[derive(Clone)]
pub struct ParleyMarkerLayout(parley::Layout<TextBrush>);

impl ParleyMarkerLayout {
    /// The marker's Parley layout, to paint.
    #[inline]
    pub fn parley_layout(&self) -> &parley::Layout<TextBrush> {
        &self.0
    }
}

impl TMarkerLayout for ParleyMarkerLayout {
    type Context = ParleyTextContext;

    fn build(
        cx: &mut ParleyTextContext,
        node: NodeId,
        style: &ComputedValues,
        marker: &Marker,
        bullet: bool,
        scale: f32,
    ) -> Self {
        let mut parley_style = stylo_to_parley::style(node, style);
        // The UA stylesheet gives `::marker` `white-space: pre` (CSS Lists 3
        // §3.1). Without it the tree builder collapses the trailing space of
        // "1. " away and an outside marker ends flush against the item text.
        parley_style.white_space_collapse = parley::WhiteSpaceCollapse::Preserve;

        // Override the font to our specific bullet font when rendering bullets
        if bullet {
            parley_style.font_family = FontFamily::from(BULLET_FONT_FAMILY);
        }

        // Create a parley tree builder
        let mut font_ctx = cx.font_ctx.lock().unwrap();
        let mut builder = cx
            .layout_ctx
            .tree_builder(&mut font_ctx, scale, true, &parley_style);

        match marker {
            Marker::Char(char) => {
                let mut buf = [0u8; 4];
                builder.push_text(char.encode_utf8(&mut buf));
            }
            Marker::String(str) => builder.push_text(str),
        };

        let mut layout = builder.build().0;
        let width = layout.calculate_content_widths().max;
        layout.break_all_lines(Some(width));
        Self(layout)
    }
}
