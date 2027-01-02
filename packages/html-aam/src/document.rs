use markup5ever::{LocalName, QualName, local_name, ns};
use std::{borrow::Cow, collections::HashMap, ops::Deref};

/// The ID of a node in a [`Document`] snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub u64);

impl NodeId {
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

impl From<NodeId> for u64 {
    fn from(id: NodeId) -> Self {
        id.0
    }
}

/// The outside display category, which determines the box's relation to its siblings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayOutside {
    None,
    Block,
    TableCaption,
    InternalTable,
    Inline,
    InternalRuby,
}

/// Whether the inside display is plain flow or establishes another formatting context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayInside {
    Flow,
    Other,
}

/// The computed display categories which affect accessibility and text alternative spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub outside: DisplayOutside,
    pub inside: DisplayInside,
}

impl Display {
    pub const NONE: Self = Self::new(DisplayOutside::None, DisplayInside::Flow);
    pub const BLOCK: Self = Self::new(DisplayOutside::Block, DisplayInside::Flow);
    pub const TABLE_CAPTION: Self = Self::new(DisplayOutside::TableCaption, DisplayInside::Flow);
    pub const INTERNAL_TABLE: Self = Self::new(DisplayOutside::InternalTable, DisplayInside::Other);
    pub const INLINE: Self = Self::new(DisplayOutside::Inline, DisplayInside::Flow);
    pub const ATOMIC_INLINE: Self = Self::new(DisplayOutside::Inline, DisplayInside::Other);
    pub const INTERNAL_RUBY: Self = Self::new(DisplayOutside::InternalRuby, DisplayInside::Other);
    pub const OTHER: Self = Self::INLINE;

    pub const fn new(outside: DisplayOutside, inside: DisplayInside) -> Self {
        Self { outside, inside }
    }

    /// Classifies a serialized CSS `display` value for text alternative spacing.
    pub fn from_css(display: &str) -> Self {
        let mut parts = display.split_ascii_whitespace();
        let Some(first) = parts.next() else {
            return Self::OTHER;
        };
        if parts.next().is_some() {
            return Self::from_multi_keyword_css(display).unwrap_or(Self::OTHER);
        }
        match first {
            "none" => Self::NONE,
            "contents" => Self::OTHER,
            "inline" => Self::INLINE,
            "block" | "flow" | "list-item" => Self::BLOCK,
            "inline-block" | "inline-flex" | "inline-grid" | "inline-grid-lanes"
            | "inline-table" | "-webkit-inline-box" => Self::ATOMIC_INLINE,
            "flow-root" | "flex" | "-webkit-flex" | "grid" | "grid-lanes" | "table"
            | "-webkit-box" => Self::new(DisplayOutside::Block, DisplayInside::Other),
            "table-caption" => Self::TABLE_CAPTION,
            "table-row" | "table-cell" | "table-column" | "table-column-group"
            | "table-row-group" | "table-header-group" | "table-footer-group" => {
                Self::INTERNAL_TABLE
            }
            "ruby" => Self::new(DisplayOutside::Inline, DisplayInside::Other),
            "ruby-base" | "ruby-text" | "ruby-base-container" | "ruby-text-container" => {
                Self::INTERNAL_RUBY
            }
            _ => Self::OTHER,
        }
    }

    /// Parses the multi-keyword form accepted by stylo: outside `block` or `inline`, an optional
    /// inside formatting context, and optional `list-item`. Ruby defaults to outside `inline`;
    /// other inside types default to outside `block`.
    fn from_multi_keyword_css(display: &str) -> Option<Self> {
        let mut outside = None;
        let mut inside = DisplayInside::Flow;
        let mut ruby = false;
        for token in display.split_ascii_whitespace() {
            match token {
                "block" => outside = Some(DisplayOutside::Block),
                "inline" => outside = Some(DisplayOutside::Inline),
                "flow" => inside = DisplayInside::Flow,
                "flow-root" | "flex" | "grid" | "grid-lanes" | "table" => {
                    inside = DisplayInside::Other;
                }
                "ruby" => {
                    inside = DisplayInside::Other;
                    ruby = true;
                }
                "list-item" => {}
                _ => return None,
            }
        }
        let outside = outside.unwrap_or(if ruby {
            DisplayOutside::Inline
        } else {
            DisplayOutside::Block
        });
        Some(Self::new(outside, inside))
    }
}

/// An HTML attribute in a snapshot.
#[derive(Clone, Debug)]
pub struct Attribute {
    pub name: LocalName,
    pub namespace: Option<String>,
    pub value: String,
}

/// The value of a text control, used by the embedded-control rule of AccName.
#[derive(Clone, Debug)]
pub struct TextInputData {
    pub editor: TextEditor,
}

#[derive(Clone, Debug)]
pub struct TextEditor {
    text: String,
}

impl TextEditor {
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl TextInputData {
    pub fn new(value: String) -> Self {
        Self {
            editor: TextEditor { text: value },
        }
    }
}

/// The element inputs used by HTML-AAM and AccName.
#[derive(Clone, Debug)]
pub struct ElementData {
    pub name: QualName,
    pub attrs: Vec<Attribute>,
    pub before: Option<NodeId>,
    pub after: Option<NodeId>,
    pub focusable: bool,
    pub text_input: Option<TextInputData>,
}

impl ElementData {
    pub fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        self.attrs
            .iter()
            .find(|attribute| name == attribute.name)
            .map(|attribute| attribute.value.as_str())
    }

    pub fn text_input_data(&self) -> Option<&TextInputData> {
        self.text_input.as_ref()
    }
}

/// The kind-specific data of a snapshot node.
#[derive(Clone, Debug)]
pub enum NodeData {
    Document,
    Element(Box<ElementData>),
    AnonymousBlock(Box<ElementData>),
    Text(TextNodeData),
    Comment,
}

#[derive(Clone, Debug)]
pub struct TextNodeData {
    pub content: String,
}

/// A node in a [`Document`] snapshot.
#[derive(Clone, Debug)]
pub struct NodeEntry {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
    pub hidden: bool,
    pub display: Display,
}

impl NodeEntry {
    pub fn element(tag: &str, attributes: Vec<(String, String)>) -> Self {
        Self::element_with_namespaces(
            tag,
            attributes
                .into_iter()
                .map(|(name, value)| (name, None, value))
                .collect(),
        )
    }

    pub fn element_with_namespaces(
        tag: &str,
        attributes: Vec<(String, Option<String>, String)>,
    ) -> Self {
        Self::new(NodeData::Element(Box::new(ElementData {
            name: QualName::new(None, ns!(html), LocalName::from(tag)),
            attrs: attributes
                .into_iter()
                .map(|(name, namespace, value)| Attribute {
                    name: LocalName::from(name),
                    namespace,
                    value,
                })
                .collect(),
            before: None,
            after: None,
            focusable: false,
            text_input: None,
        })))
    }

    pub fn text(content: String) -> Self {
        Self::new(NodeData::Text(TextNodeData { content }))
    }

    pub fn new(data: NodeData) -> Self {
        Self {
            id: NodeId(0),
            parent: None,
            children: Vec::new(),
            data,
            hidden: false,
            display: Display::OTHER,
        }
    }

    /// Supplies the computed style inputs used by the accessibility algorithms.
    pub fn with_style(mut self, hidden: bool, display: Display) -> Self {
        self.hidden = hidden;
        self.display = display;
        self
    }

    /// Supplies whether this element is focusable according to the host language.
    pub fn with_focusable(mut self, focusable: bool) -> Self {
        if let Some(element) = self.element_data_mut() {
            element.focusable = focusable;
        }
        self
    }

    /// Supplies the current value of a text control.
    pub fn with_control_value(mut self, value: Option<String>) -> Self {
        if let Some(element) = self.element_data_mut() {
            element.text_input = value.map(TextInputData::new);
        }
        self
    }

    pub fn element_data(&self) -> Option<&ElementData> {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => Some(data),
            _ => None,
        }
    }

    fn element_data_mut(&mut self) -> Option<&mut ElementData> {
        match &mut self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => Some(data),
            _ => None,
        }
    }

    pub fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        self.element_data()?.attr(name)
    }

    pub fn is_text_node(&self) -> bool {
        matches!(self.data, NodeData::Text(_))
    }

    pub fn text_content(&self) -> String {
        match &self.data {
            NodeData::Text(data) => data.content.clone(),
            _ => String::new(),
        }
    }
}

/// A DOM snapshot. Nodes are stored in insertion order and visited in tree order.
pub struct Document {
    pub(crate) nodes: Vec<NodeEntry>,
    pub(crate) indices: HashMap<NodeId, usize>,
    pub(crate) root_node_id: NodeId,
    pub(crate) focus_node_id: Option<NodeId>,
    next_id: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::with_root_entry(NodeId(0), NodeEntry::new(NodeData::Document))
    }
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a snapshot whose root uses an ID supplied by the host document.
    pub fn with_root_entry(id: NodeId, mut entry: NodeEntry) -> Self {
        entry.id = id;
        entry.parent = None;
        entry.children.clear();
        let mut indices = HashMap::new();
        indices.insert(id, 0);
        Self {
            nodes: vec![entry],
            indices,
            root_node_id: id,
            focus_node_id: None,
            next_id: id.0.saturating_add(1),
        }
    }

    pub fn root_node_id(&self) -> NodeId {
        self.root_node_id
    }

    pub fn set_focus(&mut self, focus: Option<NodeId>) {
        self.focus_node_id = focus;
    }

    fn index(&self, id: NodeId) -> usize {
        self.indices[&id]
    }

    fn allocate_id(&mut self) -> NodeId {
        loop {
            let id = NodeId(self.next_id);
            self.next_id = self
                .next_id
                .checked_add(1)
                .expect("snapshot node ID space exhausted");
            if !self.indices.contains_key(&id) {
                return id;
            }
        }
    }

    /// Appends a child in document order and returns its ID.
    pub fn push_child(&mut self, parent: NodeId, entry: NodeEntry) -> NodeId {
        let id = self.allocate_id();
        self.push_child_with_id(parent, id, entry)
    }

    /// Appends a child while preserving the host document's node ID.
    pub fn push_child_with_id(
        &mut self,
        parent: NodeId,
        id: NodeId,
        mut entry: NodeEntry,
    ) -> NodeId {
        assert!(
            !self.indices.contains_key(&id),
            "duplicate snapshot node ID"
        );
        let parent_index = self.index(parent);
        let index = self.nodes.len();
        entry.id = id;
        entry.parent = Some(parent);
        self.nodes.push(entry);
        self.indices.insert(id, index);
        self.nodes[parent_index].children.push(id);
        id
    }

    /// Appends generated content without adding it to the DOM child list.
    pub fn push_generated(&mut self, owner: NodeId, entry: NodeEntry, before: bool) -> NodeId {
        let id = self.allocate_id();
        self.push_generated_with_id(owner, id, entry, before)
    }

    /// Appends generated content while preserving the host document's node ID.
    pub fn push_generated_with_id(
        &mut self,
        owner: NodeId,
        id: NodeId,
        mut entry: NodeEntry,
        before: bool,
    ) -> NodeId {
        assert!(
            !self.indices.contains_key(&id),
            "duplicate snapshot node ID"
        );
        let owner_index = self.index(owner);
        let index = self.nodes.len();
        entry.id = id;
        entry.parent = Some(owner);
        self.nodes.push(entry);
        self.indices.insert(id, index);
        let element = self.nodes[owner_index]
            .element_data_mut()
            .expect("generated content belongs to an element");
        if before {
            element.before = Some(id);
        } else {
            element.after = Some(id);
        }
        id
    }

    pub fn node(&self, id: NodeId) -> Node<'_> {
        Node { document: self, id }
    }

    pub(crate) fn get_element_by_id(&self, id: &str) -> Option<NodeId> {
        if id.is_empty() {
            return None;
        }
        self.nodes.iter().find_map(|node| {
            node.element_data()?
                .attrs
                .iter()
                .any(|attribute| {
                    attribute.name == local_name!("id")
                        && attribute.namespace.is_none()
                        && attribute.value == id
                })
                .then_some(node.id)
        })
    }
}

/// A node cursor which provides the same navigation operations as Blitz's DOM node.
#[derive(Clone, Copy)]
pub struct Node<'doc> {
    document: &'doc Document,
    id: NodeId,
}

impl<'doc> Node<'doc> {
    fn entry(&self) -> &'doc NodeEntry {
        &self.document.nodes[self.document.index(self.id)]
    }

    pub fn with(&self, id: NodeId) -> Node<'doc> {
        Node {
            document: self.document,
            id,
        }
    }

    pub fn before(&self) -> Option<NodeId> {
        self.element_data().and_then(|data| data.before)
    }

    pub fn after(&self) -> Option<NodeId> {
        self.element_data().and_then(|data| data.after)
    }

    pub fn display_style(&self) -> Option<Display> {
        Some(self.display)
    }

    pub fn is_focussable(&self) -> bool {
        self.element_data().is_some_and(|element| element.focusable)
    }
}

impl Deref for Node<'_> {
    type Target = NodeEntry;

    fn deref(&self) -> &Self::Target {
        self.entry()
    }
}

impl<'doc> crate::DomNode for Node<'doc> {
    type Id = NodeId;
    type Element = &'doc ElementData;

    fn id(&self) -> Self::Id {
        self.id
    }

    fn parent(&self) -> Option<Self> {
        self.parent.map(|id| self.with(id))
    }

    fn children(&self) -> impl Iterator<Item = Self> {
        self.children.iter().map(|&id| self.with(id))
    }

    fn before(&self) -> Option<Self> {
        Node::before(self).map(|id| self.with(id))
    }

    fn after(&self) -> Option<Self> {
        Node::after(self).map(|id| self.with(id))
    }

    fn kind(&self) -> crate::NodeKind {
        match &self.data {
            NodeData::Document => crate::NodeKind::Document,
            NodeData::Element(_) => crate::NodeKind::Element,
            NodeData::AnonymousBlock(_) => crate::NodeKind::AnonymousBlock,
            NodeData::Text(_) => crate::NodeKind::Text,
            NodeData::Comment => crate::NodeKind::Comment,
        }
    }

    fn element(&self) -> Option<Self::Element> {
        self.entry().element_data()
    }

    fn text(&self) -> Option<&'doc str> {
        match &self.entry().data {
            NodeData::Text(data) => Some(data.content.as_str()),
            _ => None,
        }
    }

    fn display_style(&self) -> Option<Display> {
        Some(self.display)
    }

    fn hidden(&self) -> bool {
        self.hidden || self.display == Display::NONE
    }

    fn is_focussable(&self) -> bool {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.focusable,
            _ => false,
        }
    }
}

impl<'doc> crate::DomElement for &'doc ElementData {
    type Str = &'doc str;

    fn local_name(&self) -> &LocalName {
        &self.name.local
    }

    fn attr(&self, name: LocalName) -> Option<&'doc str> {
        ElementData::attr(self, name)
    }

    fn control_value(&self) -> Option<Cow<'_, str>> {
        self.text_input_data()
            .map(|input| Cow::Borrowed(input.editor.text()))
    }
}

impl crate::DomDocument for Document {
    type Id = NodeId;
    type Node<'a> = Node<'a>;

    fn root(&self) -> Self::Node<'_> {
        self.node(self.root_node_id)
    }

    fn focus_id(&self) -> Option<Self::Id> {
        self.focus_node_id
    }

    fn node(&self, id: Self::Id) -> Self::Node<'_> {
        Document::node(self, id)
    }

    fn find_by_id(&self, id: &str) -> Option<Self::Node<'_>> {
        self.get_element_by_id(id).map(|id| self.node(id))
    }
}
