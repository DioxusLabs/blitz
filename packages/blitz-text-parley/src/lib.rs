//! The Parley text backend.

mod context;
mod editing;
mod layout;
pub(crate) mod stylo_to_parley;

use std::borrow::Cow;

use blitz_traits::node_id::NodeId;

/// The Parley crate, for the renderer's Parley painter.
pub use ::parley;
pub use context::{ParleyFontContext, ParleyTextContext};
pub use editing::ParleyTextEditor;
pub use layout::{ParleyMarkerLayout, ParleyTextLayout, lines};

/// Parley Brush type for Blitz which contains the Blitz node id
/// The bullet font list markers are drawn with.
pub const BULLET_FONT: &[u8] = include_bytes!("../assets/moz-bullet-font.otf");

/// Maps DOM offsets in an inline formatting context to offsets in its layout text, and back.
pub type TextOffsetMap = parley_web::TextOffsetMap<NodeId>;

/// Decode raw font bytes, decompressing WOFF/WOFF2 if the `woff` feature is enabled.
/// Returns the original slice unchanged for TTF/OTF input, and also on decompression
/// failure. With the `woff` feature disabled, all input passes through unchanged.
pub fn decode_font_bytes(bytes: &[u8]) -> Cow<'_, [u8]> {
    if bytes.len() < 4 {
        return Cow::Borrowed(bytes);
    }
    match &bytes[0..4] {
        #[cfg(feature = "woff")]
        b"wOFF" => wuff::decompress_woff1(bytes)
            .map(Cow::Owned)
            .unwrap_or_else(|_| {
                #[cfg(feature = "tracing")]
                tracing::warn!("Failed to decompress woff1 font");
                Cow::Borrowed(bytes)
            }),
        #[cfg(feature = "woff")]
        b"wOF2" => wuff::decompress_woff2(bytes)
            .map(Cow::Owned)
            .unwrap_or_else(|_| {
                #[cfg(feature = "tracing")]
                tracing::warn!("Failed to decompress woff2 font");
                Cow::Borrowed(bytes)
            }),
        _ => Cow::Borrowed(bytes),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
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

impl blitz_text::TextBackend for ParleyTextBackend {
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
