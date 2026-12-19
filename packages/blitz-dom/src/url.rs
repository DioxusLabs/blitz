use std::ops::Deref;
use std::str::FromStr;

use style::servo_arc::Arc as ServoArc;
use style::stylesheets::UrlExtraData;
use url::{Position, Url};

#[derive(Clone)]
pub(crate) struct DocumentUrl {
    base_url: UrlExtraData,
}

impl DocumentUrl {
    /// Create a stylo `UrlExtraData` from the URL
    pub(crate) fn url_extra_data(&self) -> UrlExtraData {
        self.base_url.clone()
    }

    /// Borrow the URL as a stylo `UrlExtraData`
    pub(crate) fn url_data(&self) -> &UrlExtraData {
        &self.base_url
    }

    pub(crate) fn resolve_relative(&self, raw: &str) -> Option<url::Url> {
        Self::resolve_relative_to(&self.base_url.0, raw)
    }

    pub(crate) fn resolve_relative_to(base: &Url, raw: &str) -> Option<Url> {
        // Dioxus `asset!()` paths are absolute filesystem paths when not bundled. On Windows
        // these start with a drive letter (`C:\...`), which URL parsing reads as a `c:` scheme.
        if cfg!(windows)
            && let Some(path) = windows_absolute_path_as_url_path(raw)
        {
            return base.join(&path).ok();
        }
        base.join(raw).ok()
    }

    /// Returns `true` if `other` refers to the same document as this URL, i.e. it is
    /// identical to this URL except (possibly) for the fragment (`#...`) component.
    ///
    /// This is used to decide whether following a link should perform in-page fragment
    /// navigation (scrolling) rather than a full navigation.
    pub(crate) fn is_same_document(&self, other: &Url) -> bool {
        let this: &Url = &self.base_url.0;
        this[..Position::AfterQuery] == other[..Position::AfterQuery]
    }
}

impl Default for DocumentUrl {
    fn default() -> Self {
        Self::from_str("data:text/css;charset=utf-8;base64,").unwrap()
    }
}
impl FromStr for DocumentUrl {
    type Err = <Url as FromStr>::Err;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from(Url::parse(s)?))
    }
}
impl From<Url> for DocumentUrl {
    fn from(base_url: Url) -> Self {
        Self {
            base_url: UrlExtraData::from(base_url),
        }
    }
}
impl From<ServoArc<Url>> for DocumentUrl {
    fn from(base_url: ServoArc<Url>) -> Self {
        Self {
            base_url: UrlExtraData(base_url),
        }
    }
}
impl Deref for DocumentUrl {
    type Target = Url;
    fn deref(&self) -> &Self::Target {
        &self.base_url.0
    }
}

/// Converts a Windows absolute path (`C:\foo\bar` or `C:/foo/bar`) to an absolute URL path
/// (`/C:/foo/bar`), as used in `file:` URLs.
fn windows_absolute_path_as_url_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let is_windows_path = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    is_windows_path.then(|| format!("/{}", raw.replace('\\', "/")))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn resolves_windows_absolute_paths() {
        let dioxus: DocumentUrl = "dioxus://index.html".parse().unwrap();
        assert_eq!(
            dioxus
                .resolve_relative(r"C:\Users\me\My App\assets\style.css")
                .unwrap()
                .as_str(),
            "dioxus://index.html/C:/Users/me/My%20App/assets/style.css"
        );

        let file: DocumentUrl = "file:///C:/Users/me/page.html".parse().unwrap();
        assert_eq!(
            file.resolve_relative("D:/assets/style.css")
                .unwrap()
                .as_str(),
            "file:///D:/assets/style.css"
        );

        assert_eq!(
            dioxus
                .resolve_relative("mailto:me@example.com")
                .unwrap()
                .as_str(),
            "mailto:me@example.com"
        );
    }
}
