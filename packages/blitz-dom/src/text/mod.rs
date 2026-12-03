//! Text layout, text editing and fonts, behind one interface for every text backend.
//!
//! Blitz lays out text with one backend, a module here that [`backend`] names. Each backend
//! module exports its types under the names below, each implementing the trait beside it, and
//! a type implementing [`TextBackend`] that checks they do. The rest of Blitz names the types
//! through [`backend`] and is written against the traits.
//!
//! - `backend::FontContext` ([`TFontContext`]): the fonts documents lay out text with.
//! - `backend::TextContext` ([`TTextContext`]): a document's fonts and the contexts it builds
//!   text in.
//! - `backend::TextEditor` ([`TTextEditor`]): the text of an `<input>` or `<textarea>`, and its
//!   editing.
//! - `backend::TextLayout` ([`TTextLayout`]): an inline formatting context's lines, built from
//!   the DOM, measured and broken into lines, and read back for hit testing, selection and
//!   `innerText`. Blitz places them in the inline root as a [`TextLayout`].
//! - `backend::MarkerLayout` ([`TMarkerLayout`]): an outside list marker.
//! - [`FontFaceOverrides`] and [`FaceDescriptors`]: an `@font-face` rule's family name and
//!   descriptors, which a backend registers a web font by, in [`parlance`]'s font value types.
//!
//! Painting is the renderer's part: blitz-paint paints the backend's types in a module of its own.

mod layout;

pub use blitz_text::{
    BoxMeasure, ContentWidths, Edit, EditorMetrics, FaceDescriptors, FloatClear, FloatRequest,
    FloatSide, FontFaceOverrides, Glyph, GlyphRun, GlyphRunMetrics, InlineBoxKind, InlineBuilder,
    InlineContent, InlineContentSource, InlineTextHit, LineExclusions, LineSlot, LinesExtent,
    Marker, Motion, NoLineExclusions, PlacedFloat, Placement, SlotSearch, SpanKind, TFontContext,
    TMarkerLayout, TTextContext, TTextEditor, TTextLayout, TextBackend, TextLine, parlance,
};
pub use layout::TextLayout;

/// An `<input>` or `<textarea>`'s editor with the document's text context, handed to
/// [`BaseDocument::with_text_input`](crate::BaseDocument::with_text_input).
pub type TextInputDriver<'a> = blitz_text::TextInputDriver<'a, backend::TextEditor>;

/// Fonts with only the fonts in `font_data`, which every generic family resolves to, and no
/// platform fonts: the standard setup for WASM, where browsers do not expose them. WOFF and WOFF2
/// are decoded.
pub fn build_single_font_ctx(font_data: &[u8]) -> backend::FontContext {
    backend::FontContext::with_single_font(font_data)
}

/// The Parley text backend.
#[cfg(feature = "parley")]
pub use blitz_text_parley as parley;

/// The text backend in use.
#[cfg(feature = "parley")]
pub use self::parley as backend;

#[cfg(not(feature = "parley"))]
compile_error!("blitz-dom needs a text backend: enable its `parley` feature");

#[cfg(test)]
mod tests {
    use style::stylesheets::{CssRule, Origin, StylesheetInDocument as _};

    use super::parlance::{FontStyle, FontWeight};

    use super::FaceDescriptors;
    use crate::{BaseDocument, DocumentConfig};

    /// The descriptors of an `@font-face` rule with `declarations`.
    fn face(declarations: &str) -> FaceDescriptors {
        let doc = BaseDocument::new(DocumentConfig::default());
        let css = format!("@font-face {{ font-family: face; {declarations} }}");
        let sheet = doc.make_stylesheet(css, Origin::Author);
        let guard = doc.guard.read();
        let rules = sheet.0.contents(&guard).rules(&guard);
        rules
            .iter()
            .find_map(|rule| match rule {
                CssRule::FontFace(face) => Some(FaceDescriptors::from_rule(
                    &face.read_with(&guard).descriptors,
                )),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn face_weight_is_a_value_or_a_range() {
        assert_eq!(face("").weight, None);
        let weight = |min, max| Some((FontWeight::new(min), FontWeight::new(max)));
        assert_eq!(face("font-weight: 700").weight, weight(700.0, 700.0));
        assert_eq!(face("font-weight: bold").weight, weight(700.0, 700.0));
        assert_eq!(face("font-weight: 300 600").weight, weight(300.0, 600.0));
    }

    #[test]
    fn face_style_is_normal_italic_or_oblique() {
        let style = |style| Some((style, style));
        assert_eq!(face("").style, None);
        assert_eq!(face("font-style: normal").style, style(FontStyle::Normal));
        assert_eq!(face("font-style: italic").style, style(FontStyle::Italic));
        assert_eq!(
            face("font-style: oblique").style,
            style(FontStyle::Oblique(Some(14.0)))
        );
        assert_eq!(
            face("font-style: oblique 10deg 20deg").style,
            Some((
                FontStyle::Oblique(Some(10.0)),
                FontStyle::Oblique(Some(20.0))
            ))
        );
    }
}
