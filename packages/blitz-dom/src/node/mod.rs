#![allow(clippy::module_inception)]

mod attributes;
mod element;
mod node;
pub(crate) mod scrollbar;
mod serialize;
mod stylo_data;
mod text;

pub use attributes::{Attribute, Attributes};
pub(crate) use element::parse_classes;
pub use element::{
    CanvasData, DocumentData, ElementData, ImageData, ImageResourceData, LayoutData,
    ListItemLayout, ListItemLayoutPosition, Marker, RasterImageData, SpecialElementData,
    SpecialElementType, Status,
};
pub use node::*;
pub use scrollbar::{ScrollbarColor, ScrollbarRef, ScrollbarWidth};
pub use stylo_data::ComputedStyleRef;
pub use text::{INLINE_BOX_CHAR, TextBrush, TextInputData, TextLayout};
