//! Font selection for SVG `<text>` from a document's Parley [`FontContext`].

use std::sync::Mutex;

use icu_properties::props::Script as IcuScript;
use icu_properties::{CodePointMapData, PropertyNamesShort};
use parley::FontContext;
use parley::fontique::{
    Attributes, FallbackKey, FontStyle, FontWeight, FontWidth, GenericFamily, QueryFamily,
    QueryFont, QueryStatus, Script,
};
use svgtypes::FontFamily;
use usvg::{Font, FontData, FontKey, FontResolver};

/// A [`FontResolver`] that selects the fonts of SVG `<text>` from a document's
/// [`FontContext`], so SVGs use the same system, bundled and `@font-face`
/// fonts as the document's HTML text.
///
/// A [`FontKey`] indexes the faces this resolver has selected, so each SVG is
/// parsed with a resolver of its own.
pub(crate) struct SvgFontResolver<'a> {
    font_ctx: &'a Mutex<FontContext>,
    fonts: Mutex<Vec<QueryFont>>,
}

impl<'a> SvgFontResolver<'a> {
    pub(crate) fn new(font_ctx: &'a Mutex<FontContext>) -> Self {
        Self {
            font_ctx,
            fonts: Mutex::new(Vec::new()),
        }
    }

    /// The key of `font`, which is selected now if it wasn't already.
    fn key_of(&self, font: QueryFont) -> FontKey {
        let mut fonts = self.fonts.lock().unwrap();
        let index = match fonts.iter().position(|f| f.family == font.family) {
            Some(index) => index,
            None => {
                fonts.push(font);
                fonts.len() - 1
            }
        };
        FontKey(index as u64)
    }

    /// Whether `font` is one of the `used` fonts.
    fn is_used(&self, font: &QueryFont, used: &[FontKey]) -> bool {
        let fonts = self.fonts.lock().unwrap();
        used.iter().any(|key| {
            usize::try_from(key.0)
                .ok()
                .and_then(|index| fonts.get(index))
                .is_some_and(|f| f.family == font.family)
        })
    }

    /// The first font matching `font` (falling back to fonts for the script
    /// of `fallback_char`, if given) that `accept` accepts.
    fn query(
        &self,
        font: &Font,
        fallback_char: Option<char>,
        mut accept: impl FnMut(&QueryFont) -> bool,
    ) -> Option<FontKey> {
        let attributes = attributes(font);
        let mut found = self.find(font, attributes, fallback_char, &mut accept);
        // usvg can't slant glyphs, so an oblique that Fontique would synthesize
        // by slanting an upright face uses the italic face, where there is one.
        if matches!(attributes.style, FontStyle::Oblique(_))
            && found.as_ref().is_some_and(|f| f.synthesis.skew().is_some())
        {
            let italic = Attributes {
                style: FontStyle::Italic,
                ..attributes
            };
            if let Some(f) = self
                .find(font, italic, fallback_char, &mut accept)
                .filter(|f| f.synthesis.skew().is_none())
            {
                found = Some(f);
            }
        }
        found.map(|found| self.key_of(found))
    }

    /// The first font matching `font` with `attributes` that `accept` accepts.
    fn find(
        &self,
        font: &Font,
        attributes: Attributes,
        fallback_char: Option<char>,
        accept: &mut impl FnMut(&QueryFont) -> bool,
    ) -> Option<QueryFont> {
        let mut font_ctx = self.font_ctx.lock().unwrap();
        let FontContext {
            collection,
            source_cache,
        } = &mut *font_ctx;
        let mut query = collection.query(source_cache);
        query.set_families(
            font.families()
                .iter()
                .map(|family| match family {
                    FontFamily::Serif => QueryFamily::Generic(GenericFamily::Serif),
                    FontFamily::SansSerif => QueryFamily::Generic(GenericFamily::SansSerif),
                    FontFamily::Cursive => QueryFamily::Generic(GenericFamily::Cursive),
                    FontFamily::Fantasy => QueryFamily::Generic(GenericFamily::Fantasy),
                    FontFamily::Monospace => QueryFamily::Generic(GenericFamily::Monospace),
                    FontFamily::Named(name) => QueryFamily::Named(name),
                })
                // Like browsers, SVG text defaults to the default (serif) font.
                .chain([QueryFamily::Generic(GenericFamily::Serif)]),
        );
        query.set_attributes(attributes);
        if let Some(c) = fallback_char {
            query.set_fallbacks(FallbackKey::new(script(c), None));
        }

        let mut found = None;
        query.matches_with(|candidate| {
            if accept(candidate) {
                found = Some(candidate.clone());
                QueryStatus::Stop
            } else {
                QueryStatus::Continue
            }
        });
        found
    }
}

impl FontResolver for SvgFontResolver<'_> {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        // The first available font, as in CSS.
        self.query(font, None, |candidate| candidate.in_unicode_range(' '))
    }

    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        self.query(font, Some(c), |candidate| {
            !self.is_used(candidate, used)
                && candidate.in_unicode_range(c)
                && candidate
                    .charmap()
                    .is_some_and(|charmap| charmap.map(c).is_some())
        })
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let fonts = self.fonts.lock().unwrap();
        let font = fonts.get(usize::try_from(key.0).ok()?)?;
        Some(FontData::new(font.blob.clone(), font.index))
    }
}

fn attributes(font: &Font) -> Attributes {
    let width = match font.stretch() {
        usvg::FontStretch::UltraCondensed => FontWidth::ULTRA_CONDENSED,
        usvg::FontStretch::ExtraCondensed => FontWidth::EXTRA_CONDENSED,
        usvg::FontStretch::Condensed => FontWidth::CONDENSED,
        usvg::FontStretch::SemiCondensed => FontWidth::SEMI_CONDENSED,
        usvg::FontStretch::Normal => FontWidth::NORMAL,
        usvg::FontStretch::SemiExpanded => FontWidth::SEMI_EXPANDED,
        usvg::FontStretch::Expanded => FontWidth::EXPANDED,
        usvg::FontStretch::ExtraExpanded => FontWidth::EXTRA_EXPANDED,
        usvg::FontStretch::UltraExpanded => FontWidth::ULTRA_EXPANDED,
    };
    let style = match font.style() {
        usvg::FontStyle::Normal => FontStyle::Normal,
        usvg::FontStyle::Italic => FontStyle::Italic,
        usvg::FontStyle::Oblique => FontStyle::Oblique(None),
    };
    Attributes::new(width, style, FontWeight::new(f32::from(font.weight())))
}

/// The Unicode script of `c`, which picks the fallback fonts for it.
fn script(c: char) -> Script {
    let script = CodePointMapData::<IcuScript>::new().get(c);
    PropertyNamesShort::<IcuScript>::new()
        .get(script)
        .and_then(|name| Script::parse(name).ok())
        .unwrap_or(Script::UNKNOWN)
}
