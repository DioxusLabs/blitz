//! The `@font-face` data a document hands its text backend to register web fonts by.

use std::ops::RangeInclusive;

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
    /// The `unicode-range` descriptor, if specified.
    pub unicode_range: Option<Vec<RangeInclusive<u32>>>,
}

impl FaceDescriptors {
    /// Reads the descriptors of an `@font-face` rule.
    pub(crate) fn from_rule(descriptors: &style::font_face::Descriptors) -> Self {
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
            unicode_range: descriptors
                .unicode_range
                .as_ref()
                .map(|ranges| ranges.iter().map(|range| range.start..=range.end).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use style::stylesheets::{CssRule, Origin, StylesheetInDocument as _};

    use parlance::{FontStyle, FontWeight};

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

    #[test]
    fn face_unicode_range_keeps_css_ranges() {
        assert_eq!(face("").unicode_range, None);
        assert_eq!(face("unicode-range: U+0042-0041").unicode_range, None);
        assert_eq!(
            face("unicode-range: U+0041, U+0061-007A, U+1F6??").unicode_range,
            Some(vec![0x41..=0x41, 0x61..=0x7A, 0x1F600..=0x1F6FF]),
        );
    }
}
