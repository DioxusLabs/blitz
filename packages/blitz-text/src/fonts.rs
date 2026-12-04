//! The `@font-face` data a document hands its text backend to register web fonts by.

use parlance::{FontStyle, FontWeight, FontWidth};

/// Carries `@font-face` descriptors from CSS parsing through to font
/// registration so the text backend can register the bytes under the
/// `font-family` declared in CSS rather than whatever family name the TTF's
/// own `name` table reports.
///
/// Each descriptor is independently optional at the CSS level. Missing ones
/// fall back to the values the backend reads from the font's own metadata.
#[derive(Clone, Debug, Default)]
pub struct FontFaceOverrides {
    /// `font-family` descriptor (the alias the rest of the stylesheet uses).
    pub family_name: Option<String>,
    /// The other descriptors, as the text backend registers a face by them.
    pub descriptors: FaceDescriptors,
}

/// The descriptors of an `@font-face` rule that a text backend registers a face by, beyond its
/// family name, in the font value types the backends share.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceDescriptors {
    /// The `font-weight` descriptor, as its lowest and highest weight; a single weight is both.
    pub weight: Option<(FontWeight, FontWeight)>,
    /// The `font-style` descriptor, as its lowest and highest style; only an oblique's angle can
    /// differ between them.
    pub style: Option<(FontStyle, FontStyle)>,
    /// The `font-stretch` (`font-width`) descriptor, as its lowest and highest width.
    pub width: Option<(FontWidth, FontWidth)>,
}

impl FaceDescriptors {
    /// Reads the descriptors of an `@font-face` rule.
    pub fn from_rule(descriptors: &style::font_face::Descriptors) -> Self {
        use style::font_face::FontStyleRange;
        Self {
            weight: descriptors
                .font_weight
                .as_ref()
                .and_then(|range| range.compute())
                .map(|range| {
                    (
                        FontWeight::new(range.0.value()),
                        FontWeight::new(range.1.value()),
                    )
                }),
            style: descriptors.font_style.as_ref().map(|style| match style {
                FontStyleRange::Italic => (FontStyle::Italic, FontStyle::Italic),
                FontStyleRange::Oblique(min, max) => {
                    let (min, max) = (min.degrees(), max.degrees());
                    // Stylo parses `normal` as an oblique of no angle.
                    if min.is_none_or(|angle| angle == 0.0) && max.is_none_or(|angle| angle == 0.0)
                    {
                        (FontStyle::Normal, FontStyle::Normal)
                    } else {
                        (FontStyle::Oblique(min), FontStyle::Oblique(max.or(min)))
                    }
                }
            }),
            width: descriptors
                .font_width
                .as_ref()
                .and_then(|range| range.compute())
                .map(|range| {
                    (
                        FontWidth::from_percentage(range.0.0.to_float()),
                        FontWidth::from_percentage(range.1.0.to_float()),
                    )
                }),
        }
    }
}
