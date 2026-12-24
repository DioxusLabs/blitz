use crate::{BaseDocument, ElementData, Node, NodeData};
use accesskit::TreeUpdate;
use blitz_traits::NodeId;
use html_aam::{
    Display, DisplayInside, DisplayOutside, DomDocument, DomElement, DomNode, NodeKind,
    build_accessibility_tree,
};
use markup5ever::{LocalName, QualName};
use std::borrow::Cow;
use style::{
    properties::longhands::visibility,
    values::{
        computed::Display as StyloDisplay,
        specified::box_::{
            DisplayInside as StyloDisplayInside, DisplayOutside as StyloDisplayOutside,
        },
    },
};
use stylo_taffy::CopyStyleGetters as _;

impl BaseDocument {
    /// Builds the AccessKit tree of this document.
    ///
    /// The root is a window node with the ID `u64::MAX`, whose only child is the document node.
    /// The other node IDs are the raw IDs of the DOM nodes. Nodes hidden with CSS, by
    /// `display: none` or `visibility: hidden`, are left out along with their descendants. Nodes
    /// with `aria-hidden="true"` are included and flagged as hidden.
    ///
    /// The label and description of a node are its accessible name and description as computed by
    /// the W3C specification, except that `title` only provides the description and never the
    /// name.
    ///
    /// <https://www.w3.org/TR/accname-1.2/>
    pub fn build_accessibility_tree(&self) -> TreeUpdate {
        build_accessibility_tree(self)
    }
}

impl DomDocument for BaseDocument {
    type Id = NodeId;
    type Node<'a> = &'a Node;

    #[inline]
    fn root_id(&self) -> Self::Id {
        self.root_node().id
    }

    #[inline]
    fn focus_id(&self) -> Option<Self::Id> {
        self.focus_node_id
    }

    #[inline]
    fn node(&self, id: Self::Id) -> Self::Node<'_> {
        &self.nodes[id]
    }

    #[inline]
    fn find_by_id(&self, id: &str) -> Option<Self::Id> {
        self.get_element_by_id(id)
    }
}

impl DomElement for ElementData {
    #[inline]
    fn name(&self) -> &QualName {
        &self.name
    }

    #[inline]
    fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        ElementData::attr(self, name)
    }

    #[inline]
    fn control_value(&self) -> Option<Cow<'_, str>> {
        self.text_input_data().map(|input| input.editor.text())
    }
}

impl DomNode for &Node {
    type Id = NodeId;
    type Element = ElementData;

    #[inline]
    fn id(&self) -> Self::Id {
        self.id
    }

    #[inline]
    fn with(&self, id: Self::Id) -> Self {
        Node::with(self, id)
    }

    #[inline]
    fn parent(&self) -> Option<Self::Id> {
        self.parent
    }

    #[inline]
    fn children(&self) -> &[Self::Id] {
        self.children.as_slice()
    }

    #[inline]
    fn before(&self) -> Option<Self::Id> {
        Node::before(self)
    }

    #[inline]
    fn after(&self) -> Option<Self::Id> {
        Node::after(self)
    }

    #[inline]
    fn kind(&self) -> NodeKind {
        match &self.data {
            NodeData::Document(_) => NodeKind::Document,
            NodeData::Element(_) => NodeKind::Element,
            NodeData::AnonymousBlock(_) => NodeKind::AnonymousBlock,
            NodeData::Text(_) => NodeKind::Text,
            NodeData::Comment { .. } => NodeKind::Comment,
        }
    }

    #[inline]
    fn element_data(&self) -> Option<&Self::Element> {
        self.data.downcast_element()
    }

    #[inline]
    fn text(&self) -> Option<&str> {
        match &self.data {
            NodeData::Text(data) => Some(data.content.as_str()),
            _ => None,
        }
    }

    #[inline]
    fn display_style(&self) -> Option<Display> {
        Node::display_style(self).map(display_from_stylo)
    }

    #[inline]
    fn hidden(&self) -> bool {
        is_hidden(self)
    }

    #[inline]
    fn is_focussable(&self) -> bool {
        Node::is_focussable(self)
    }
}

#[inline]
fn is_hidden(node: &Node) -> bool {
    node.try_stylo_element_data()
        .and_then(|s| s.get())
        .and_then(|s| {
            let style = s.styles.get_primary()?;
            Some(
                style.get_box().get_display().is_none()
                    || style.clone_visibility() != visibility::computed_value::T::Visible,
            )
        })
        .unwrap_or(false)
}

fn display_from_stylo(display: StyloDisplay) -> Display {
    let outside = match display.outside() {
        StyloDisplayOutside::None => DisplayOutside::None,
        StyloDisplayOutside::Inline => DisplayOutside::Inline,
        StyloDisplayOutside::Block => DisplayOutside::Block,
        StyloDisplayOutside::TableCaption => DisplayOutside::TableCaption,
        StyloDisplayOutside::InternalTable => DisplayOutside::InternalTable,
        StyloDisplayOutside::InternalRuby => DisplayOutside::InternalRuby,
    };
    let inside = match display.inside() {
        StyloDisplayInside::Flow => DisplayInside::Flow,
        _ => DisplayInside::Other,
    };
    Display::new(outside, inside)
}
