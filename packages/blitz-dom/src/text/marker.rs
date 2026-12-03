//! Outside list markers.

use blitz_traits::node_id::NodeId;

use super::{Backend, TextBackend};

/// An outside list marker, as the text backend lays it out.
pub type MarkerLayout = <Backend as TextBackend>::MarkerLayout;

/// Laying out an outside list marker.
pub trait MarkerText: Sized {
    /// What the marker is laid out with: the document's text context.
    type Context;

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
