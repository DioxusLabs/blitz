//! The rendering mode a document is in.
//!
//! A document with no doctype, or with a doctype from before HTML 4, is a quirks-mode
//! document: browsers lay it out by the rules of the quirks standard
//! (<https://quirks.spec.whatwg.org/>) rather than by the CSS rules alone. The HTML parser
//! decides the mode from the doctype; this is where the mode is carried from the parser to
//! the layout, which is where the rules are applied.

pub use selectors::matching::QuirksMode;
