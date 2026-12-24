mod node;
mod tree_builder;

use crate::{Document, DomDocument, DomId, DomNode};
use accesskit::TreeUpdate;
use markup5ever::local_name;

use self::{node::NodeExt, tree_builder::TreeBuilder};

impl Document {
    /// Builds an AccessKit tree from the reference snapshot.
    pub fn build_accessibility_tree(&self) -> TreeUpdate {
        build_accessibility_tree(self)
    }
}

/// Builds an AccessKit tree directly from a borrowed DOM implementation.
pub fn build_accessibility_tree<D: DomDocument>(document: &D) -> TreeUpdate {
    TreeBuilder::new(document).build()
}

pub(crate) trait DocumentExt: DomDocument {
    /// The elements whose IDs appear in `nodes_reference`, in that order.
    fn referenced_dom_ids_to_node_ids(&self, nodes_reference: &str) -> Vec<Self::Id> {
        nodes_reference
            .split_ascii_whitespace()
            .filter_map(|dom_id| self.find_by_id(dom_id))
            .collect()
    }

    /// The element labelled by the given `<label>` element, if any.
    fn label_control<N: DomNode<Id = Self::Id>>(&self, label: N) -> Option<Self::Id> {
        match label.attr(local_name!("for")) {
            // The first element with the ID wins even when it is not labelable.
            Some(for_id) => self
                .find_by_id(for_id)
                .filter(|&target| self.node(target).is_labelable()),
            None => label.first_labelable_descendant(),
        }
    }
}

impl<T: DomDocument> DocumentExt for T {}

/// Text which is collected piece by piece, with each run of ASCII whitespace collapsed to a single
/// space and no space at either end.
#[derive(Default)]
struct FlatText {
    text: String,
    pending_space: bool,
}

impl FlatText {
    /// Appends `text`. A space separates it from the earlier text if there is whitespace at the
    /// boundary or [FlatText::break_word] was called since.
    fn push(&mut self, text: &str) {
        for (i, word) in text.split(|c: char| c.is_ascii_whitespace()).enumerate() {
            self.pending_space |= i > 0;
            if word.is_empty() {
                continue;
            }
            if self.pending_space && !self.text.is_empty() {
                self.text.push(' ');
            }
            self.pending_space = false;
            self.text.push_str(word);
        }
    }

    /// Separates the next text pushed from the previous text by a space, even when there was no
    /// whitespace between them.
    fn break_word(&mut self) {
        self.pending_space = true;
    }
}

/// `text` with leading and trailing whitespace removed and each run of ASCII whitespace replaced
/// by a single space.
fn normalize(text: &str) -> Option<String> {
    let mut normalizer = FlatText::default();
    normalizer.push(text);
    (!normalizer.text.is_empty()).then_some(normalizer.text)
}

/// The AccessKit ID of the DOM node with the given ID.
fn to_accesskit_node_id<I: DomId>(node_id: I) -> accesskit::NodeId {
    node_id.to_accesskit()
}

/// The AccessKit IDs of the DOM nodes with the given IDs, in the same order.
fn to_accesskit_node_id_vec<'a, I: DomId>(
    node_ids: impl IntoIterator<Item = &'a I>,
) -> Vec<accesskit::NodeId> {
    node_ids
        .into_iter()
        .map(|node_id| to_accesskit_node_id(*node_id))
        .collect()
}
