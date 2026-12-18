#![warn(missing_docs)]

//! CSS text processing for Parley: `text-transform`, `text-overflow`, white space collapsing,
//! and a map between offsets in the source text nodes and offsets in the laid out text.
//!
//! [`InlineBuilder`] builds an inline formatting context from a tree of styled spans: push spans
//! with [`InlineBuilder::push_span`], push each text node, inline box and line break into the
//! current span, and pop spans as their elements end. It applies each span's [`CaseTransform`],
//! collapses white space as the span's style says, and records the [`TextOffsetMap`] as it goes.
//! [`InlineBuilder::build_into`] builds the layout and returns the layout text and the map.
//!
//! [`TextTransformer::transform`] can also be used on its own: it applies a [`CaseTransform`]
//! to a text node's content and reports where the output's length differs from its source as
//! [`TextChange`]s.
//!
//! [`TextEditor`] is the editor of a form control: it wraps Parley's `PlainEditor` so that the
//! text and selection it reports are those of the field's value, which it can mask as a password
//! field does.
//!
//! For `text-overflow`, use [`overflowing_lines`] after layout and [`Marker::shape`] to prepare an
//! ellipsis or custom string. [`TextOverflowLayout::resolve`] gives the cut and marker position
//! for an overflowing line at paint time, accounting for the current horizontal scroll offset.
//!
//! Callers identify text nodes by `u64` ids from their own document tree. The
//! text transforms and white space handling are CSS values, which callers convert from their
//! own style system.

mod builder;
mod collapse;
mod editor;
mod offset_map;
mod text_overflow;
mod text_transform;

pub use builder::{InlineBuilder, InlineBuilderScratch};
pub use collapse::TextChange;
pub use editor::{TextEditor, TextEditorDriver};
pub use offset_map::{Affinity, TextOffsetMap};
pub use text_overflow::{
    Cut, Marker, MarkerRun, OVERFLOW_SLACK, TextOverflowLayout, TruncatedLine, overflowing_lines,
    resolve,
};
pub use text_transform::{
    CaseTransform, TextCase, TextTransform, TextTransformer, full_size_kana, full_width,
};

/// The character Parley places in the text for each in-flow inline box.
pub const INLINE_BOX_CHAR: char = '\u{FFFC}';
