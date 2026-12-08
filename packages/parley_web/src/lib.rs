#![warn(missing_docs)]

//! CSS text processing for Parley: `text-transform`, white space collapsing, and a map between
//! offsets in the source text nodes and offsets in the laid out text.
//!
//! [`InlineBuilder`] builds an inline formatting context from a tree of styled spans, in place
//! of Parley's `TreeBuilder`: push spans with [`InlineBuilder::push_span`], push each text node,
//! inline box and line break into the current span, and pop spans as their elements end. It
//! applies each span's [`CaseTransform`], collapses white space as the span's style says, emits
//! style runs into Parley's [`StyleRunBuilder`](parley::StyleRunBuilder), and records the
//! [`TextOffsetMap`] as it goes. [`InlineBuilder::build_into`] builds the layout and returns the
//! layout text and the map.
//!
//! The parts it is built from can also be used directly:
//!
//! 1. [`TextTransformer::transform`] applies a [`CaseTransform`] to a text node's content and
//!    reports where the output's length differs from its source as [`TextChange`]s.
//! 2. [`WhiteSpaceCollapser::push_text`] collapses the transformed text's white space, pushes
//!    style runs to the `StyleRunBuilder` and records where each part of the source ended up.
//!    Inline boxes, `<br>`s and generated text (e.g. list markers) have their own `push_*`
//!    methods.
//! 3. [`WhiteSpaceCollapser::finish`] returns the collapsed text (to pass to
//!    [`StyleRunBuilder::build_into`](parley::StyleRunBuilder::build_into)) and the
//!    [`TextOffsetMap`], which maps source offsets to layout offsets and back.
//!
//! Text nodes are identified by a generic `Id`, so this works with any document tree. The
//! text transforms and white space handling are CSS values, which callers convert from their
//! own style system.

mod builder;
mod collapse;
mod offset_map;
mod text_transform;

pub use builder::InlineBuilder;
pub use collapse::{TextChange, WhiteSpace, WhiteSpaceCollapser};
pub use offset_map::{Affinity, TextOffsetMap};
pub use text_transform::{
    CaseTransform, TextCase, TextTransform, TextTransformer, full_size_kana, full_width,
};

/// The character Parley places in the text for each in-flow inline box.
pub const INLINE_BOX_CHAR: char = '\u{FFFC}';
