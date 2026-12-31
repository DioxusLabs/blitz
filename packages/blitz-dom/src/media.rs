use crate::BaseDocument;
use crate::stylo::{author_parser_context, init_stylo_prefs};
use blitz_traits::node_id::NodeId;
use cssparser::Parser;
use selectors::matching::QuirksMode;
use std::sync::LazyLock;
use style::media_queries::MediaList;
use style::parser::ParserContext;
use style::stylesheets::{
    CssRuleType, CustomMediaEvaluator, DocumentStyleSheet, Origin, UrlExtraData,
};
use style_traits::ToCss;
use url::Url;

/// A parsed media query list that can be evaluated without reparsing.
#[derive(Clone, Debug)]
pub struct ParsedMediaQuery(MediaList);

impl ParsedMediaQuery {
    /// Serialize the list as CSSOM media text. Empty, whitespace-only, and
    /// comment-only input serialize to `""`. Invalid items serialize to `not all`
    /// without discarding valid siblings. Unknown `<general-enclosed>` conditions
    /// preserve their text and do not match on their own.
    pub fn css_text(&self) -> String {
        self.0.to_css_string()
    }

    /// Evaluate against the document's current device, flushing pending device
    /// changes without running layout. Does not resolve stylesheet-defined
    /// `@custom-media` aliases.
    pub fn matches(&self, doc: &mut BaseDocument) -> bool {
        let quirks_mode = doc.stylist.quirks_mode();
        self.0.evaluate(
            doc.stylist_device(),
            quirks_mode,
            &mut CustomMediaEvaluator::none(),
        )
    }
}

/// Parse an author media query list without a document.
pub fn parse_media_query(query: &str) -> ParsedMediaQuery {
    static URL_DATA: LazyLock<UrlExtraData> =
        LazyLock::new(|| UrlExtraData::from(Url::parse("about:blank").unwrap()));

    init_stylo_prefs();
    parse_media_list(
        query,
        &mut author_parser_context(&URL_DATA, CssRuleType::Media, QuirksMode::NoQuirks),
    )
}

fn parse_media_list(query: &str, context: &mut ParserContext<'_>) -> ParsedMediaQuery {
    ParsedMediaQuery(MediaList::parse(context, &mut Parser::new(query)))
}

impl BaseDocument {
    fn parse_media_attribute(&self, media: &str) -> ParsedMediaQuery {
        parse_media_list(media, &mut self.stylo_parser_context(CssRuleType::Media))
    }

    pub(crate) fn set_stylesheet_media(&self, stylesheet: &DocumentStyleSheet, media: &str) {
        let ParsedMediaQuery(list) = self.parse_media_attribute(media);
        *stylesheet.0.media.write_with(&mut self.guard.write()) = list;
    }

    /// Whether a `media` attribute value matches the current device
    pub(crate) fn media_matches(&mut self, media: &str) -> bool {
        self.parse_media_attribute(media).matches(self)
    }

    pub(crate) fn update_stylesheet_media(&mut self, node_id: NodeId, media: &str) {
        if let Some(sheet) = self.nodes_to_stylesheet.get(&node_id) {
            self.set_stylesheet_media(sheet, media);
            self.stylist
                .force_stylesheet_origins_dirty(Origin::Author.into());
        }
    }
}
