//! Enable the dom to participate in styling by servo
//!

mod animations;
mod device;
mod dom;
mod prefs;
mod presentational_hints;
#[cfg(feature = "svg")]
mod svg_attrs;
mod traversal;
mod user_agent;

pub(crate) use device::{DeviceChanges, make_device, make_media_data};
pub(crate) use dom::BlitzNode;
pub(crate) use prefs::init_stylo_prefs;
pub(crate) use presentational_hints::PresentationalHints;
pub(crate) use traversal::{content_image, content_image_url, is_content_image_set};
pub use user_agent::UserAgentStylesheet;

use crate::BaseDocument;
use selectors::matching::QuirksMode;
use style::parser::ParserContext;
use style::stylesheets::{CssRuleType, Origin, UrlExtraData};
use style_traits::ParsingMode;

/// A `ParserContext` for parsing author CSS outside of a stylesheet (style
/// attributes, CSSOM setters, `media` attributes, ...).
pub(crate) fn author_parser_context(
    url_data: &UrlExtraData,
    rule_type: CssRuleType,
    quirks_mode: QuirksMode,
) -> ParserContext<'_> {
    ParserContext::new(
        Origin::Author,
        url_data,
        Some(rule_type),
        ParsingMode::DEFAULT,
        quirks_mode,
        /* namespaces = */ Default::default(),
        /* error_reporter = */ None,
        /* use_counters = */ None,
        /* attr_taint = */ Default::default(),
    )
}

impl BaseDocument {
    /// A `ParserContext` for parsing author CSS against this document's URL
    /// and quirks mode.
    pub(crate) fn stylo_parser_context(&self, rule_type: CssRuleType) -> ParserContext<'_> {
        author_parser_context(self.url.url_data(), rule_type, self.stylist.quirks_mode())
    }
}
