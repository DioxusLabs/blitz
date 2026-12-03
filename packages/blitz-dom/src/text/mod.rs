//! Text layout, text editing and fonts, behind one interface for every text backend.
//!
//! Blitz lays out text with one backend, a module here that [`backend`] names. Each backend
//! module exports its types under the names below, each implementing the trait beside it, and
//! a type implementing [`TextBackend`] that checks they do. The rest of Blitz names the types
//! through [`backend`] and is written against the traits.
//!
//! - `backend::FontContext` ([`Fonts`]): the fonts documents lay out text with.
//! - `backend::TextContext` ([`DocumentText`]): a document's fonts and the contexts it builds
//!   text in.
//! - `backend::TextEditor` ([`Editor`]): the text of an `<input>` or `<textarea>`, and its
//!   editing.
//! - `backend::TextLayout` ([`InlineLayout`]): an inline formatting context, read back for hit
//!   testing, selection and `innerText`.
//! - `backend::MarkerLayout` ([`MarkerText`]): an outside list marker.
//! - [`FontFaceOverrides`] and [`FaceDescriptors`]: an `@font-face` rule's family name and
//!   descriptors, which a backend registers a web font by, in [`parlance`]'s font value types.
//!
//! Painting is the renderer's part: blitz-paint paints the backend's types in a module of its own.

mod document;
mod editing;
mod fonts;
mod layout;
mod marker;

pub use parlance;

pub use document::{DocumentText, Fonts, build_single_font_ctx};
pub use editing::{Edit, Editor, EditorMetrics, Motion, TextInputDriver};
pub use fonts::{FaceDescriptors, FontFaceOverrides};
pub use layout::InlineLayout;
pub use marker::MarkerText;

/// A text backend: the types it lays out and edits text with.
pub trait TextBackend {
    /// The fonts documents lay out text with. Clones share their fonts.
    type FontContext: Fonts;
    /// What a document keeps for its text.
    type TextContext: DocumentText<Fonts = Self::FontContext>;
    /// The text of an `<input>` or `<textarea>`.
    type TextEditor: Editor<Context = Self::TextContext>;
    /// An inline formatting context.
    type TextLayout: InlineLayout;
    /// An outside list marker.
    type MarkerLayout: MarkerText<Context = Self::TextContext>;
}

pub mod parley;

/// The text backend in use.
pub use self::parley as backend;
