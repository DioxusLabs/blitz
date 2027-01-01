//! Which `<script>` elements run, and how: HTML's "prepare the script element" steps that turn the `type` and
//! `language` attributes into the script block's type string.

use blitz_dom::node::ElementData;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScriptKind {
    Classic,
    Module,
}

/// The JavaScript MIME type essences (HTML's "JavaScript MIME type" list).
const JAVASCRIPT_MIME_TYPES: [&str; 16] = [
    "application/ecmascript",
    "application/javascript",
    "application/x-ecmascript",
    "application/x-javascript",
    "text/ecmascript",
    "text/javascript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
    "text/jscript",
    "text/livescript",
    "text/x-ecmascript",
    "text/x-javascript",
];

/// What kind of script `element` (a `<script>`) is, or `None` for a data block or a type this engine doesn't run.
pub(crate) fn script_kind(element: &ElementData) -> Option<ScriptKind> {
    let type_attr = element.attr(blitz_dom::local_name!("type"));
    let language = element.attr(blitz_dom::local_name!("language"));
    let type_string = match (type_attr, language) {
        (Some(""), _) | (None, Some("")) | (None, None) => return Some(ScriptKind::Classic),
        (Some(value), _) => value.to_string(),
        (None, Some(language)) => format!("text/{language}"),
    };
    let type_string = type_string.trim_matches(|c: char| c.is_ascii_whitespace());
    if JAVASCRIPT_MIME_TYPES
        .iter()
        .any(|mime| mime.eq_ignore_ascii_case(type_string))
    {
        Some(ScriptKind::Classic)
    } else if type_string.eq_ignore_ascii_case("module") {
        Some(ScriptKind::Module)
    } else {
        None
    }
}
