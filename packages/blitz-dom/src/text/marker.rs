//! Outside list markers.

use blitz_traits::node_id::NodeId;

/// Laying out an outside list marker.
pub trait TMarkerLayout: Sized {
    /// What the marker is laid out with: the document's text context.
    type Context: super::TTextContext;

    /// Lays out `marker` for `node`, set in its computed style `style`, in the bullet font where
    /// `bullet`.
    fn build(
        cx: &mut Self::Context,
        node: NodeId,
        style: &style::properties::ComputedValues,
        marker: &crate::node::Marker,
        bullet: bool,
        scale: f32,
    ) -> Self;
}
