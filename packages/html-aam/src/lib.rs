//! [HTML-AAM 1.0](https://www.w3.org/TR/html-aam-1.0/) role mapping and
//! [AccName 1.2](https://www.w3.org/TR/accname-1.2/) computation over any DOM implementation.
//!
//! The algorithms are adapted from Blitz's `blitz-dom` accessibility implementation. A document
//! takes part by implementing [DomDocument], [DomNode] and [DomElement]. The snapshot types remain
//! available as a reference implementation and for tests.

mod accessibility;
mod document;
mod dom;

pub use accessibility::build_accessibility_tree;
pub use accesskit;
pub use document::{
    Attribute, Display, DisplayInside, DisplayOutside, Document, ElementData, Node, NodeData,
    NodeEntry, NodeId, TextEditor, TextInputData, TextNodeData,
};
pub use dom::{DomDocument, DomElement, DomId, DomNode, NodeKind};
