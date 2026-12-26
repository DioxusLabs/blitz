//! The native side of `matchMedia()`: parsing, evaluation, and change reports.

use blitz_dom::{ParsedMediaQuery, parse_media_query};
use boa_engine::object::JsObject;
use boa_engine::{
    Context, Finalize, JsData, JsError, JsNativeError, JsResult, JsString, JsValue, Trace,
};

use super::ScriptRuntime;
use super::events::report_js_error;
use crate::dom::{dom_ctx, to_rust_string};

/// Native data of the query objects handed to the bootstrap's `MediaQueryList`
#[derive(Trace, Finalize, JsData)]
struct MediaQueryRef {
    #[unsafe_ignore_trace]
    query: ParsedMediaQuery,
}

impl ScriptRuntime {
    /// Fire `change` events at the `MediaQueryList`s that have listeners and whose
    /// result changed since the last call. Returns `true` if any event was fired.
    pub fn report_media_query_changes(&mut self) -> bool {
        let Some(reporter) = self.ctx.state.borrow().media_query_reporter.clone() else {
            return false;
        };
        let changed = match reporter.call(&JsValue::undefined(), &[], &mut self.context) {
            Ok(changed) => changed.to_boolean(),
            Err(error) => {
                report_js_error(&self.ctx, &mut self.context, "media query report", &error);
                false
            }
        };
        if changed {
            self.run_jobs("event microtasks");
        }
        changed
    }
}

fn parsed_query(args: &[JsValue]) -> JsResult<ParsedMediaQuery> {
    args.first()
        .and_then(JsValue::as_object)
        .and_then(|obj| {
            obj.downcast_ref::<MediaQueryRef>()
                .map(|query| query.query.clone())
        })
        .ok_or_else(|| {
            JsNativeError::typ()
                .with_message("not a media query")
                .into()
        })
}

pub(super) fn parse_query(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let text = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let query = parse_media_query(&text);
    Ok(JsObject::from_proto_and_data(None, MediaQueryRef { query }).into())
}

pub(super) fn query_text(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(JsString::from(parsed_query(args)?.css_text()).into())
}

pub(super) fn query_matches(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let query = parsed_query(args)?;
    let ctx = dom_ctx(context)?;
    let matches = query.matches(&mut ctx.doc.borrow_mut());
    Ok(JsValue::from(matches))
}

/// Set the function that [`ScriptRuntime::report_media_query_changes`] calls, or
/// clear it while no list has a listener.
pub(super) fn set_reporter(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let reporter = args.first().and_then(JsValue::as_object);
    dom_ctx(context)?.state.borrow_mut().media_query_reporter = reporter;
    Ok(JsValue::undefined())
}

/// Report an exception caught by bootstrap code that dispatches events itself
pub(super) fn report_exception(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let error = JsError::from_opaque(args.first().cloned().unwrap_or_default());
    report_js_error(&ctx, context, "event listener", &error);
    Ok(JsValue::undefined())
}
