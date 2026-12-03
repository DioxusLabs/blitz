//! The Parley text backend.

mod context;
mod editing;
pub(crate) mod inline;
pub(crate) mod stylo_to_parley;

use blitz_traits::node_id::NodeId;

/// The Parley crate, for the renderer's Parley painter.
pub use ::parley;
pub use context::{ParleyFontContext, ParleyTextContext};
pub use editing::ParleyTextEditor;
pub use inline::{INLINE_BOX_CHAR, ParleyTextLayout, TextOffsetMap};
pub(crate) use inline::{InlineLayoutBox, InlineLayoutBoxKind};
pub use inline::{ParleyMarkerLayout, lines};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
/// Parley Brush type for Blitz which contains the Blitz node id
pub struct TextBrush {
    /// The node id for the span
    pub id: NodeId,
}

/// The Parley text backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParleyTextBackend;

pub use {
    ParleyFontContext as FontContext, ParleyMarkerLayout as MarkerLayout,
    ParleyTextContext as TextContext, ParleyTextEditor as TextEditor,
    ParleyTextLayout as TextLayout,
};

impl crate::text::TextBackend for ParleyTextBackend {
    type FontContext = ParleyFontContext;
    type TextContext = ParleyTextContext;
    type TextEditor = ParleyTextEditor;
    type TextLayout = ParleyTextLayout;
    type MarkerLayout = ParleyMarkerLayout;
}

impl TextBrush {
    pub(crate) fn from_id(id: NodeId) -> Self {
        Self { id }
    }
}
