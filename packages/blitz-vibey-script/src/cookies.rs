//! Storage behind `document.cookie`

use cookie_store::{CookieStore, RawCookie};
use url::Url;

/// Stores the cookies that scripts read and write through `document.cookie`.
///
/// The default provider keeps them in memory for the lifetime of the document and
/// does not share them with the network. Implement this trait to connect
/// `document.cookie` to the cookie jar used for requests, or to persist cookies.
///
/// `url` is the document's URL. It is always `http:` or `https:`, as other
/// documents have no cookies.
pub trait CookieProvider: 'static {
    /// The cookies visible to scripts at `url`, in the form `a=1; b=2`.
    /// Must leave out `HttpOnly` cookies.
    fn cookies(&self, url: &Url) -> String;

    /// Store one cookie. `cookie` is what the script assigned, in the syntax of a
    /// `Set-Cookie` header, and can be invalid. Must neither create nor replace
    /// `HttpOnly` cookies.
    fn set_cookie(&mut self, url: &Url, cookie: &str);
}

/// The default [`CookieProvider`]: keeps cookies in memory.
///
/// It has no public suffix list, so a page at `shop.co.uk` can set a cookie for
/// `co.uk`. That is harmless only as long as the provider is not shared between
/// documents.
#[derive(Default)]
pub struct MemoryCookieProvider(CookieStore);

impl CookieProvider for MemoryCookieProvider {
    fn cookies(&self, url: &Url) -> String {
        let mut cookies = self.0.matches(url);
        // Longest path first (RFC 6265 section 5.4). The store has no order of its
        // own, so sort by name as well to get a stable result.
        cookies.sort_by_key(|cookie| {
            let path: &str = cookie.path.as_ref();
            (std::cmp::Reverse(path.len()), cookie.name().to_string())
        });
        cookies
            .iter()
            .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn set_cookie(&mut self, url: &Url, cookie: &str) {
        let Ok(cookie) = RawCookie::parse(cookie) else {
            return;
        };
        // Only the network may set `HttpOnly` cookies, so the store never has any
        if cookie.http_only().unwrap_or(false) {
            return;
        }
        // An invalid cookie (e.g. for a foreign domain) is ignored, as in browsers
        let _ = self.0.insert_raw(&cookie, url);
    }
}
