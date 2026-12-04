//! Text layout, text editing and fonts, behind one interface for every text backend.
//!
//! Blitz lays out text with one backend, a module here that [`backend`] names. Each backend
//! module exports its types under the names below, each implementing the trait beside it, and
//! a type implementing [`TextBackend`] that checks they do. The rest of Blitz names the types
//! through [`backend`] and is written against the traits.
//!
//! - `backend::FontContext` ([`TFontContext`]): the fonts documents lay out text with.
//! - `backend::TextContext` ([`TTextContext`]): a document's fonts and the contexts it builds
//!   text in.
//! - `backend::TextEditor` ([`TTextEditor`]): the text of an `<input>` or `<textarea>`, and its
//!   editing.
//! - `backend::TextLayout` ([`TTextLayout`]): an inline formatting context's lines, built from
//!   the DOM, measured and broken into lines, and read back for hit testing, selection and
//!   `innerText`. Blitz places them in the inline root as a [`TextLayout`].
//! - `backend::MarkerLayout` ([`TMarkerLayout`]): an outside list marker.
//! - [`FontFaceOverrides`] and [`FaceDescriptors`]: an `@font-face` rule's family name and
//!   descriptors, which a backend registers a web font by, in [`parlance`]'s font value types.
//!
//! Painting is the renderer's part: blitz-paint paints the backend's types in a module of its own.

mod context;
mod editing;
mod fonts;
mod layout;
mod marker;

pub use parlance;

pub use context::{TFontContext, TTextContext, build_single_font_ctx};
pub use editing::{Edit, EditorMetrics, Motion, TTextEditor, TextInputDriver};
pub use fonts::{FaceDescriptors, FontFaceOverrides};
pub(crate) use layout::DeviceExclusions;
#[cfg_attr(feature = "floats", allow(unused_imports))]
pub(crate) use layout::NoLineExclusions;
pub use layout::{
    BoxMeasure, ContentWidths, FloatClear, FloatRequest, FloatSide, InlineBoxKind, InlineBuilder,
    InlineContent, InlineContentSource, InlineTextHit, LineExclusions, LineSlot, LinesExtent,
    PlacedFloat, Placement, SlotSearch, SpanKind, TTextLayout, TextLayout, TextOffsetMap,
};
pub use layout::{Glyph, GlyphRun, GlyphRunMetrics, TextLine};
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

pub mod parley;

/// The text backend in use.
pub use self::parley as backend;
