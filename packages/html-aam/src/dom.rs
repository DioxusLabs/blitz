//! DOM interfaces used by the HTML-AAM and AccName algorithms.
//!
//! The algorithms move through a document with cursors: a [DomNode] leads to its parent and its
//! children, which are again cursors. What a cursor is made of is up to the implementation. It can
//! be a plain reference into a document in memory, or an owned handle to a node in a browser.
//!
//! Implementations are statically dispatched, and the types they return decide what is borrowed.
//! An implementation which can lend its strings does so without any allocation.

use crate::Display;
use markup5ever::LocalName;
use std::{borrow::Cow, fmt::Debug, hash::Hash, ops::Deref};

/// A document which the accessibility algorithms can traverse.
pub trait DomDocument {
    type Id: DomId;
    type Node<'a>: DomNode<Id = Self::Id>
    where
        Self: 'a;

    fn root(&self) -> Self::Node<'_>;

    fn focus_id(&self) -> Option<Self::Id>;

    /// The node with the given ID, which comes from a [DomNode] of this document.
    fn node(&self, id: Self::Id) -> Self::Node<'_>;

    /// The first element in tree order with the given ID.
    fn find_by_id(&self, id: &str) -> Option<Self::Node<'_>>;
}

/// A cursor on a node of a document.
///
/// Cloning a cursor should be cheap, since the algorithms do so freely.
pub trait DomNode: Clone {
    type Id: DomId;
    type Element: DomElement;

    fn id(&self) -> Self::Id;

    fn kind(&self) -> NodeKind;

    /// The parent of this node. Generated content has the element which generates it as parent.
    /// The root has none.
    fn parent(&self) -> Option<Self>;

    /// The children of this node in tree order, without generated content.
    fn children(&self) -> impl Iterator<Item = Self>;

    /// The content which `::before` generates for this node.
    fn before(&self) -> Option<Self>;

    /// The content which `::after` generates for this node.
    fn after(&self) -> Option<Self>;

    /// The element data of this node if it is an element or an anonymous block.
    fn element(&self) -> Option<Self::Element>;

    /// The text of this node if it is a text node.
    fn text(&self) -> Option<<Self::Element as DomElement>::Str>;

    fn display_style(&self) -> Option<Display>;

    /// Whether this node itself, regardless of its ancestors, is hidden with CSS.
    fn hidden(&self) -> bool;

    fn is_focussable(&self) -> bool;

    /// The ID of the parent. Implement this if it can be found without visiting the parent.
    fn parent_id(&self) -> Option<Self::Id> {
        self.parent().map(|parent| parent.id())
    }

    /// The IDs of the children in tree order. Implement this if they can be found without visiting
    /// the children.
    fn child_ids(&self) -> impl DoubleEndedIterator<Item = Self::Id> {
        let ids: Vec<_> = self.children().map(|child| child.id()).collect();
        ids.into_iter()
    }

    fn attr(&self, name: LocalName) -> Option<<Self::Element as DomElement>::Str> {
        self.element()?.attr(name)
    }
}

/// The element inputs needed by HTML-AAM and AccName.
pub trait DomElement {
    /// An attribute value or the content of a text node: `&str` if the implementation can lend it,
    /// or `String` if not.
    type Str: Deref<Target = str>;

    fn local_name(&self) -> &LocalName;

    /// The value of the first attribute with the given local name, in any namespace.
    fn attr(&self, name: LocalName) -> Option<Self::Str>;

    /// The current value if this is a native text control.
    fn control_value(&self) -> Option<Cow<'_, str>>;
}

/// A stable node identity which can be represented in an AccessKit tree.
pub trait DomId: Copy + Debug + Eq + Hash + 'static {
    fn to_accesskit(self) -> accesskit::NodeId;
}

impl<T> DomId for T
where
    T: Copy + Debug + Eq + Hash + Into<u64> + 'static,
{
    fn to_accesskit(self) -> accesskit::NodeId {
        accesskit::NodeId(self.into())
    }
}

/// The node kinds distinguished by the accessibility algorithms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeKind {
    Document,
    Element,
    AnonymousBlock,
    Text,
    Comment,
}

/// Visits the nodes of `document` in pre-order.
///
/// The pending nodes are kept as IDs, so that each node is only looked up when it is its turn. In a
/// large document, looking up all children at once evicts the nodes in use from the processor
/// cache.
pub(crate) fn visit<'doc, D: DomDocument>(
    document: &'doc D,
    mut visitor: impl FnMut(D::Id, D::Node<'doc>),
) {
    let mut pending = Vec::with_capacity(32);
    pending.push(document.root().id());
    while let Some(id) = pending.pop() {
        let node = document.node(id);
        pending.extend(node.child_ids().rev());
        visitor(id, node);
    }
}
