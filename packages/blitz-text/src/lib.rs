//! The interface Blitz lays out, edits and reads back text through, which each text backend
//! implements for its own types.
//!
//! A backend crate exports its types under the same five names, each implementing the trait
//! beside it, and a type implementing [`TextBackend`] that checks they do:
//!
//! - `FontContext` ([`TFontContext`]): the fonts documents lay out text with.
//! - `TextContext` ([`TTextContext`]): a document's fonts and the contexts it builds text in.
//! - `TextEditor` ([`TTextEditor`]): the text of an `<input>` or `<textarea>`, and its editing.
//! - `TextLayout` ([`TTextLayout`]): an inline formatting context's lines, built from the content
//!   an [`InlineContentSource`] pushes, broken into lines around the [`LineExclusions`] of
//!   floats, and read back for hit testing, selection and `innerText`.
//! - `MarkerLayout` ([`TMarkerLayout`]): an outside list marker.
//!
//! [`FontFaceOverrides`] and [`FaceDescriptors`] are an `@font-face` rule's family name and
//! descriptors, which a backend registers a web font by, in [`parlance`]'s font value types.

mod context;
mod editing;
mod fonts;
mod layout;
mod marker;

pub use parlance;

pub use context::{TFontContext, TTextContext};
pub use editing::{Edit, EditorMetrics, Motion, TTextEditor, TextInputDriver};
pub use fonts::{FaceDescriptors, FontFaceOverrides};
pub use layout::{
    BoxMeasure, ContentWidths, DeviceExclusions, FloatClear, FloatRequest, FloatSide, Glyph,
    GlyphRun, GlyphRunMetrics, InlineBoxKind, InlineBuilder, InlineContent, InlineContentSource,
    InlineTextHit, LineExclusions, LineSlot, LinesExtent, NoLineExclusions, PlacedFloat, Placement,
    SlotSearch, SpanKind, TTextLayout, TextLine,
};
pub use marker::{Marker, TMarkerLayout};

/// A text backend: the types it lays out and edits text with.
pub trait TextBackend {
    /// The fonts documents lay out text with. Clones share their fonts.
    type FontContext: TFontContext;
    /// What a document keeps for its text.
    type TextContext: TTextContext<FontContext = Self::FontContext>;
    /// The text of an `<input>` or `<textarea>`.
    type TextEditor: TTextEditor<Context = Self::TextContext>;
    /// An inline formatting context.
    type TextLayout: TTextLayout<Context = Self::TextContext>;
    /// An outside list marker.
    type MarkerLayout: TMarkerLayout<Context = Self::TextContext>;
}
