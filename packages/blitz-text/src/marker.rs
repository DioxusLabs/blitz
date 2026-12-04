//! Outside list markers.

use blitz_traits::node_id::NodeId;

use style::properties::ComputedValues;

/// A list item's marker.
//We seperate chars from strings in order to optimise rendering - ie not needing to
//construct a whole text layout for simple char markers
#[derive(Debug, PartialEq, Clone)]
pub enum Marker {
    Char(char),
    String(String),
}

/// Laying out an outside list marker.
pub trait TMarkerLayout: Sized {
    /// What the marker is laid out with: the document's text context.
    type Context: super::TTextContext;

    /// Lays out `marker` for `node`, set in its computed style `style`, in the bullet font where
    /// `bullet`.
    fn build(
        cx: &mut Self::Context,
        node: NodeId,
        style: &ComputedValues,
        marker: &Marker,
        bullet: bool,
        scale: f32,
    ) -> Self;
}
