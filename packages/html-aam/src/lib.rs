//! HTML-AAM role mapping and AccName computation over borrowed DOM implementations.
//!
//! The algorithms are adapted from Blitz's `blitz-dom` accessibility implementation. Blitz supplies
//! borrowed node cursors and computed inputs directly. Browser adapters may cache owned JavaScript
//! values. The snapshot types remain available as a reference implementation and for tests.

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
