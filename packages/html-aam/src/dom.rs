//! Borrowed DOM interfaces used by the HTML-AAM and AccName algorithms.
//!
//! Implementations are statically dispatched. A backend can borrow its native nodes directly;
//! no snapshot or dynamic dispatcher is required by this crate.

use crate::{Display, ElementData};
use markup5ever::{LocalName, QualName};
use std::{borrow::Cow, fmt::Debug, hash::Hash};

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

/// The element inputs needed by HTML-AAM and AccName.
///
/// This trait intentionally uses static generic methods. It is not object-safe, which keeps
/// backend access monomorphized rather than adding a vtable to production tree construction.
pub trait DomElement {
    fn name(&self) -> &QualName;
    fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str>;
    fn control_value(&self) -> Option<Cow<'_, str>>;
}

impl DomElement for ElementData {
    fn name(&self) -> &QualName {
        &self.name
    }

    fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        ElementData::attr(self, name)
    }

    fn control_value(&self) -> Option<Cow<'_, str>> {
        self.text_input
            .as_ref()
            .map(|input| Cow::Borrowed(input.editor.text()))
    }
}

/// A borrowed node cursor used by the accessibility algorithms.
pub trait DomNode: Copy + Sized {
    type Id: DomId;
    type Element: DomElement + 'static;

    fn id(&self) -> Self::Id;
    fn with(&self, id: Self::Id) -> Self;
    fn parent(&self) -> Option<Self::Id>;
    fn children(&self) -> &[Self::Id];
    fn before(&self) -> Option<Self::Id>;
    fn after(&self) -> Option<Self::Id>;
    fn kind(&self) -> NodeKind;
    fn element_data(&self) -> Option<&Self::Element>;
    fn text(&self) -> Option<&str>;
    fn display_style(&self) -> Option<Display>;
    fn hidden(&self) -> bool;
    fn is_focussable(&self) -> bool;

    fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        self.element_data()?.attr(name)
    }

    fn is_text_node(&self) -> bool {
        self.kind() == NodeKind::Text
    }

    fn text_content(&self) -> String {
        self.text().map(str::to_owned).unwrap_or_default()
    }
}

/// A document which can lend node cursors to the accessibility algorithms.
pub trait DomDocument {
    type Id: DomId;
    type Node<'a>: DomNode<Id = Self::Id> + 'a
    where
        Self: 'a;

    fn root_id(&self) -> Self::Id;
    fn focus_id(&self) -> Option<Self::Id>;
    fn node(&self, id: Self::Id) -> Self::Node<'_>;
    fn find_by_id(&self, id: &str) -> Option<Self::Id>;
}

/// Visit nodes in pre-order. Blitz borrows its child slices directly; browser adapters may cache
/// child IDs because `web_sys` returns owned handles.
pub(crate) fn visit<D: DomDocument>(document: &D, mut visitor: impl FnMut(D::Id, D::Node<'_>)) {
    let mut pending = Vec::with_capacity(32);
    pending.push(document.root_id());
    while let Some(id) = pending.pop() {
        let node = document.node(id);
        let children = node.children();
        pending.extend(children.iter().rev().copied());
        visitor(id, node);
    }
}
