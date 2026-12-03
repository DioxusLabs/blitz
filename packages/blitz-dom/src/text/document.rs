//! Document-wide text contexts and fonts.

use blitz_traits::net::Bytes;

use super::{Backend, TextBackend};

/// The fonts documents lay out text with. Clones share their fonts.
///
/// This is the text backend's own type, [`ParleyFontContext`](super::parley::ParleyFontContext)
/// under Parley, which derefs to Parley's `FontContext`, and its methods
/// beyond [`Fonts`] are the backend's.
pub type FontContext = <Backend as TextBackend>::FontContext;

/// What a document keeps for its text: its fonts, and the backend's contexts.
pub(crate) type TextContext = <Backend as TextBackend>::TextContext;

/// The fonts documents lay out text with. Clones share their fonts.
pub trait Fonts: Clone + Default {
    /// Fonts with only the fonts in `font_data`, decoded from WOFF or WOFF2 where it is, which
    /// every generic family resolves to, and no platform fonts: the setup for WASM, where browsers
    /// do not expose them.
    fn with_single_font(font_data: &[u8]) -> Self;

    /// Adds the fonts in `font_data`, decoded from WOFF or WOFF2 where it is, under the family
    /// names they declare. Fonts that need no decoding are kept without a copy.
    fn add_fonts(&mut self, font_data: impl Into<Bytes>);
}

/// What a document keeps for its text: its fonts, and the contexts the backend builds and
/// breaks text in.
pub trait DocumentText: Sized {
    /// The fonts documents lay out text with.
    type Fonts: Fonts;

    /// The context for a document handed `fonts`, or the default fonts.
    fn new(fonts: Option<Self::Fonts>) -> Self;

    /// The fonts the document was handed, as it hands them to its iframes.
    fn fonts(&self) -> Self::Fonts;

    /// Adds a web font that has loaded, under its `@font-face` rule's descriptors.
    fn add_web_font(&mut self, bytes: Bytes, overrides: &super::FontFaceOverrides);

    /// What Stylo measures font-relative units (`ex`, `ch`, `cap`, `ic`) with.
    fn font_metrics_provider(&self) -> Box<dyn style::device::servo::FontMetricsProvider>;
}

/// Fonts with only the fonts in `font_data`, which every generic family resolves to, and no
/// platform fonts: the standard setup for WASM, where browsers do not expose them. WOFF and WOFF2
/// are decoded.
pub fn build_single_font_ctx(font_data: &[u8]) -> FontContext {
    FontContext::with_single_font(font_data)
}
