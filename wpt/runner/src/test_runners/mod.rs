use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;
use std::{fs, sync::Arc, time::Instant};

use blitz_dom::traversal::TreeTraverser;
use blitz_dom::{BaseDocument, Document as _, DocumentConfig};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::time::Timestamp;
use blitz_vibey_script::ScriptDocument;
use log::{debug, warn};
use regex::Regex;

use harness_test::WptScriptFetcher;

use crate::manifest::{TestType, is_xml};
use crate::{SubtestCounts, TestFlags, TestKind, TestStatus, ThreadCtx};

mod attr_test;
mod crash_test;
pub mod fuzzy;
mod harness_test;
mod js_wrapper;
mod ref_test;
mod resvg_test;

pub use attr_test::process_attr_test;
pub use crash_test::process_crash_test;
pub use harness_test::process_harness_test;
pub use js_wrapper::wrapper_html_for_js_test;
pub use ref_test::process_ref_test;
pub use resvg_test::process_resvg_test;

static TIMEOUT_QUARANTINE: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut tests = HashMap::new();
    for line in include_str!("../../timeout-quarantine.txt").lines() {
        let (path, reason) = line
            .split_once(' ')
            .expect("timeout quarantine entries must contain a path and reason");
        assert!(
            tests.insert(path, reason).is_none(),
            "duplicate timeout quarantine entry: {path}"
        );
    }
    tests
});

/// Is the node a `<script>` element whose `type` would execute as JavaScript?
/// Returns the node if so.
fn as_js_script_element(node: &blitz_dom::Node) -> Option<&blitz_dom::node::ElementData> {
    let element = node.element_data()?;
    if element.name.local != blitz_dom::local_name!("script") {
        return None;
    }

    // Skip non-JavaScript script types (e.g. JSON data blocks)
    let script_type = element
        .attr(blitz_dom::local_name!("type"))
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let is_js = matches!(
        script_type.as_str(),
        "" | "text/javascript" | "application/javascript" | "module"
    );
    is_js.then_some(element)
}

/// Does the parsed document contain any JavaScript which would execute:
/// either a JavaScript-typed `<script>` element with a `src` attribute or
/// inline content, or a `<body onload="...">` handler (which the script
/// runtime installs as the window's `load` handler)?
pub fn document_has_scripts(doc: &BaseDocument) -> bool {
    TreeTraverser::new(doc).any(|node_id| {
        let Some(node) = doc.get_node(node_id) else {
            return false;
        };
        if let Some(element) = node.element_data()
            && element.name.local == blitz_dom::local_name!("body")
            && element.attr(blitz_dom::local_name!("onload")).is_some()
        {
            return true;
        }
        let Some(element) = as_js_script_element(node) else {
            return false;
        };
        element.attr(blitz_dom::local_name!("src")).is_some()
            || !node.text_content().trim().is_empty()
    })
}

/// Matches inline-script statements which don't require script execution for a
/// checkLayout (attr) test: the `checkLayout()` call itself (re-implemented
/// natively by the attr test runner) and testharness `setup()` calls
static TRIVIAL_ATTR_SCRIPT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"checkLayout\(\s*['"][^'"]*['"]\s*(,\s*(true|false))?\s*\)\s*;?|setup\(\s*\{[^{}]*\}\s*\)\s*;?"#)
        .unwrap()
});

/// Does a checkLayout (attr) test's inline script do anything beyond calling
/// `checkLayout()` (e.g. generate the test DOM)? If so, scripts must be
/// executed before the native layout checks can see the full test DOM.
pub fn attr_test_needs_scripts(doc: &BaseDocument) -> bool {
    TreeTraverser::new(doc).any(|node_id| {
        let Some(node) = doc.get_node(node_id) else {
            return false;
        };
        let Some(element) = as_js_script_element(node) else {
            return false;
        };
        if element.attr(blitz_dom::local_name!("src")).is_some() {
            return false;
        }
        let body = node.text_content();
        !TRIVIAL_ATTR_SCRIPT_RE
            .replace_all(&body, "")
            .trim()
            .is_empty()
    })
}

/// Wrap a parsed document in a [`ScriptDocument`] with the WPT script fetcher
/// and execute its scripts
pub fn run_document_scripts(ctx: &ThreadCtx, document: BaseDocument) -> ScriptDocument {
    // The runner drives timers manually via `pump_timers`, so the background
    // timer wakeup thread is unnecessary. Timers run on virtual time: there is
    // no external event source, so `pump_timers` fast-forwards the clock to
    // each timer deadline instead of sleeping until it.
    let mut script_document = ScriptDocument::from_base_document(document)
        .without_timer_thread()
        .with_virtual_time()
        .with_fetcher(WptScriptFetcher::new(ctx.wpt_dir.clone()));
    script_document.execute_scripts();
    script_document
}

/// Pump the document's pending JS timers until `check` produces a result or
/// there are no more timers due within `budget`. `check` runs once before any
/// timer fires and again after each timer poll.
///
/// The document runs on virtual time (see [`run_document_scripts`]): instead
/// of sleeping until the next timer deadline, the clock is fast-forwarded to
/// it, so timers fire in deadline order without wall-clock waiting. `budget`
/// bounds both virtual time and (as a backstop for timer callbacks which
/// reschedule themselves indefinitely, e.g. rAF loops) real time.
pub fn pump_timers<T>(
    document: &mut ScriptDocument,
    budget: Duration,
    check: impl FnMut(&mut ScriptDocument) -> Option<T>,
) -> Option<T> {
    pump(document, budget, ScriptDocument::next_timer_deadline, check)
}

/// Like [`pump_timers`], but `check` is expected to resolve a frame of the document, and the
/// pump also keeps going while the document needs frames (see
/// [`ScriptDocument::next_frame_deadline`]) even if it has no timers.
pub fn pump_timers_and_frames<T>(
    document: &mut ScriptDocument,
    budget: Duration,
    check: impl FnMut(&mut ScriptDocument) -> Option<T>,
) -> Option<T> {
    pump(document, budget, ScriptDocument::next_deadline, check)
}

fn pump<T>(
    document: &mut ScriptDocument,
    budget: Duration,
    next_deadline: impl Fn(&ScriptDocument) -> Option<Timestamp>,
    mut check: impl FnMut(&mut ScriptDocument) -> Option<T>,
) -> Option<T> {
    let real_deadline = Instant::now() + budget;
    let virtual_deadline = document.clock_now() + budget;
    loop {
        if let Some(result) = check(document) {
            return Some(result);
        }
        match next_deadline(document) {
            Some(deadline) if deadline <= virtual_deadline && Instant::now() < real_deadline => {
                document.advance_clock_to(deadline);
                document.poll(None);
            }
            // Budget expired, or nothing pending
            _ => return None,
        }
    }
}

pub struct SubtestResult {
    pub name: String,
    pub status: TestStatus,
    pub errors: Vec<String>,
}

pub fn process_test_file(
    ctx: &mut ThreadCtx,
    relative_path: &str,
    test_url: &str,
    test_type: &TestType,
) -> (
    TestKind,
    TestFlags,
    TestStatus,
    SubtestCounts,
    Vec<SubtestResult>,
) {
    debug!("Processing test file: {relative_path}");

    if !ctx.run_quarantined
        && let Some(reason) = TIMEOUT_QUARANTINE.get(relative_path)
    {
        debug!("Skipping quarantined test {relative_path}: {reason}");
        return (
            TestKind::TestHarness,
            TestFlags::empty(),
            TestStatus::Skip,
            SubtestCounts::ZERO_OF_ZERO,
            Vec::new(),
        );
    }

    let file_bytes = fs::read(ctx.wpt_dir.join(relative_path))
        .unwrap_or_else(|err| panic!("Failed to read {relative_path}: {err}"));
    let Some(file_contents) = decode_test_file(&file_bytes) else {
        // Tests that aren't valid in their encoding are not supported: skip them.
        warn!("Skipping {relative_path}: not valid in its encoding");
        return (
            TestKind::Unknown,
            TestFlags::empty(),
            TestStatus::Skip,
            SubtestCounts::ZERO_OF_ZERO,
            Vec::new(),
        );
    };

    // Compute flags
    let mut flags = TestFlags::empty();
    if ctx.intrinsic_re.is_match(&file_contents) {
        flags |= TestFlags::USES_INTRINSIC_SIZE;
    }
    if ctx.writing_mode_re.is_match(&file_contents) {
        flags |= TestFlags::USES_WRITING_MODE;
    }
    if ctx.subgrid_re.is_match(&file_contents) {
        flags |= TestFlags::USES_SUBGRID;
    }
    if ctx.grid_lanes_re.is_match(&file_contents) {
        flags |= TestFlags::USES_GRID_LANES;
    }
    if ctx.script_re.is_match(&file_contents) {
        flags |= TestFlags::USES_SCRIPT;
    }

    match test_type {
        TestType::Crash => {
            let counts = process_crash_test(ctx, test_url, &file_contents, flags);
            let status = counts.as_status();
            (TestKind::Crash, flags, status, counts, Vec::new())
        }
        TestType::Ref {
            match_references,
            mismatch_references,
            fuzzy,
        } => {
            let counts = process_ref_test(
                ctx,
                test_url,
                &file_contents,
                match_references,
                mismatch_references,
                fuzzy,
                &mut flags,
            );
            let status = counts.as_status();
            (TestKind::Ref, flags, status, counts, Vec::new())
        }
        TestType::TestHarness => {
            // JS-file (`.any.js` / `.window.js`) test: synthesize the wrapper HTML which
            // wptserve would serve and run it as a harness test
            if relative_path.ends_with(".any.js") || relative_path.ends_with(".window.js") {
                flags |= TestFlags::USES_SCRIPT;
                let html = wrapper_html_for_js_test(relative_path, &file_contents);
                let (status, counts, results) = process_harness_test(ctx, &html, test_url);
                return (TestKind::TestHarness, flags, status, counts, results);
            }

            // Attr Test
            let mut matches = ctx.attrtest_re.captures_iter(&file_contents);
            let first = matches.next();
            let second = matches.next();
            if first.is_some() && second.is_none() {
                // TODO: handle tests with multiple calls to checkLayout.
                #[allow(clippy::unnecessary_unwrap)]
                let captures = first.unwrap();
                let selector = captures.get(1).unwrap().as_str().to_string();
                drop(matches);

                debug!("{selector}");

                let (status, counts, results) =
                    process_attr_test(ctx, &selector, &file_contents, test_url);

                return (TestKind::Attr, flags, status, counts, results);
            }
            drop(matches);

            let (status, counts, results) = process_harness_test(ctx, &file_contents, test_url);
            (TestKind::TestHarness, flags, status, counts, results)
        }
        TestType::Resvg(mode) => {
            let counts = process_resvg_test(ctx, relative_path, test_url, &file_contents, *mode);
            let status = counts.as_status();
            (TestKind::Ref, flags, status, counts, Vec::new())
        }
    }
}

static XML_ENCODING_RE: LazyLock<regex::bytes::Regex> =
    LazyLock::new(|| regex::bytes::Regex::new(r#"^\s*<\?xml[^>]*encoding="([^"]+)""#).unwrap());

/// Decodes a test file using its BOM, else the encoding its XML declaration
/// names, else UTF-8. Returns `None` if it isn't valid in that encoding.
pub(crate) fn decode_test_file(data: &[u8]) -> Option<Cow<'_, str>> {
    let encoding = XML_ENCODING_RE
        .captures(data)
        .and_then(|caps| encoding_rs::Encoding::for_label(&caps[1]))
        .unwrap_or(encoding_rs::UTF_8);
    let (text, _, had_errors) = encoding.decode(data);
    (!had_errors).then_some(text)
}

fn parse_and_resolve_document(
    ctx: &mut ThreadCtx,
    html: &str,
    relative_path: &str,
) -> BaseDocument {
    ctx.net_provider.reset();
    let config = DocumentConfig {
        base_url: Some(ctx.dummy_base_url.join(relative_path).unwrap().to_string()),
        font_ctx: Some(ctx.font_ctx.clone()),
        net_provider: Some(Arc::clone(&ctx.net_provider) as _),
        navigation_provider: Some(Arc::clone(&ctx.navigation_provider)),
        // Required for `innerHTML` support when the document is upgraded to
        // a `ScriptDocument` (harness tests and ref tests with scripts)
        html_parser_provider: Some(Arc::new(HtmlProvider)),
        ..Default::default()
    };

    // Extensions which wptserve serves with an XML content type must be parsed
    // as XML: content sniffing cannot detect all XHTML documents (e.g. ones
    // with a plain `<!DOCTYPE html>`)
    let mut document = if is_xml(relative_path) {
        HtmlDocument::from_xml(html, config)
    } else {
        HtmlDocument::from_html(html, config)
    };

    document.as_mut().set_viewport(ctx.viewport.clone());
    document.as_mut().resolve_at_time_origin();
    pump_net_provider(ctx, document.as_mut());

    document.into()
}

/// Load pending resources (stylesheets, images, fonts), re-resolving the document
/// as they arrive. Loops because loading a resource may result in further
/// resources being requested.
pub fn pump_net_provider(ctx: &ThreadCtx, document: &mut BaseDocument) {
    let start = Instant::now();
    while ctx.net_provider.pending_item_count() > 0 {
        ctx.net_provider.for_each(|_| {});
        document.resolve_at_frame_time();
        if Instant::now().duration_since(start).as_millis() > 500 {
            ctx.net_provider.log_pending_items();
            panic!(
                "Timeout. {} pending items.",
                ctx.net_provider.pending_item_count()
            );
        }
    }

    document.resolve_at_frame_time();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_test_file_encoding() {
        let data = b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><svg>\xcf</svg>";
        assert_eq!(
            decode_test_file(data).unwrap(),
            "<?xml version=\"1.0\" encoding=\"windows-1251\"?><svg>\u{41f}</svg>"
        );
        assert_eq!(
            decode_test_file("<p>\u{e9}</p>".as_bytes()).unwrap(),
            "<p>\u{e9}</p>"
        );
        assert_eq!(decode_test_file(b"\xff\xfe<\0p\0>\0").unwrap(), "<p>");
        assert_eq!(decode_test_file(b"<p>\xcf</p>"), None);
    }

    #[test]
    fn timeout_quarantine_is_valid() {
        const KNOWN_REASONS: &[&str] = &[
            "animation-events",
            "content-visibility-events",
            "dynamic-load-events",
            "focus-events",
            "font-loading-events",
            "manual-interaction",
            "media-query-events",
            "no-tests-registered",
            "rendering-frame",
            "scroll-events",
            "testdriver",
            "transition-events",
            "unbounded-job-execution",
            "unsupported-async-browser-behavior",
        ];

        // Loading the map already rejects lines without a reason and duplicate paths
        assert!(!TIMEOUT_QUARANTINE.is_empty());
        for (path, reason) in TIMEOUT_QUARANTINE.iter() {
            assert!(
                !path.is_empty() && !path.contains(char::is_whitespace),
                "invalid quarantined test path: {path:?}"
            );
            assert!(
                KNOWN_REASONS.contains(reason),
                "unknown quarantine reason {reason:?} for {path} (add it to KNOWN_REASONS if intentional)"
            );
        }
        assert_eq!(
            TIMEOUT_QUARANTINE.get("css/selectors/focus-visible-001.html"),
            Some(&"testdriver")
        );
    }
}
