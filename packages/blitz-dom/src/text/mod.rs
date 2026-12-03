//! Text layout, text editing and fonts, behind one interface for every text backend.
//!
//! Blitz lays out text with one backend. The backend is a module here with a type that
//! implements [`TextBackend`], whose associated types are the backend's own types, each
//! implementing the trait named beside it below. The type aliases name the types of the backend
//! in use, so the rest of Blitz is written against the aliases and the traits.
//!
//! - [`FontContext`] ([`Fonts`]): the fonts documents lay out text with.
//! - `TextContext` ([`DocumentText`]): a document's fonts and the contexts it builds text in.
//! - [`TextEditor`] ([`Editor`]): the text of an `<input>` or `<textarea>`, and its editing.
//! - [`TextLayout`] ([`InlineLayout`]): an inline formatting context, read back for hit testing,
//!   selection and `innerText`.
//! - [`MarkerLayout`] ([`MarkerText`]): an outside list marker.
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

pub(crate) use document::TextContext;
pub use document::{DocumentText, FontContext, Fonts, build_single_font_ctx};
pub use editing::{Edit, Editor, EditorMetrics, Motion, TextEditor, TextInputDriver};
pub use fonts::{FaceDescriptors, FontFaceOverrides};
pub use layout::{InlineLayout, TextLayout};
pub use marker::{MarkerLayout, MarkerText};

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
pub(crate) type Backend = parley::ParleyTextBackend;
