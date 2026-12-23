//! Text layout, text editing and fonts.
//!
//! - [`FontFaceOverrides`] and [`FaceDescriptors`]: an `@font-face` rule's family name and
//!   descriptors, which a backend registers a web font by, in [`parlance`]'s font value types.

mod fonts;

pub use parlance;

pub use fonts::{FaceDescriptors, FontFaceOverrides};

pub(crate) mod parley;
#[cfg(feature = "svg-usvg")]
pub(crate) mod svg_fonts;
