//! QuickJS-specific setup.

use std::cell::RefCell;
use std::rc::Rc;

use js_engine::{ExecutionContext, JsEngine};
use url::Url;

use super::{JsArray, JsError, JsResult, JsString, JsValue, js_string, native_function};
use crate::clock::ScriptClock;
use crate::fetch::ScriptFetcher;

pub(crate) type Types = js_engine::quickjs::QjsTypes;
pub(crate) type Context = js_engine::quickjs::QjsEngine;

/// `console`, `queueMicrotask` and `URL`, which `boa_runtime` provides on Boa.
const WEB_APIS_JS: &str = include_str!("quickjs_web_apis.js");

/// Evaluates module scripts. Imports are not supported.
pub(crate) struct ModuleLoader;

impl ModuleLoader {
    pub(crate) fn evaluate(
        &self,
        code: &str,
        _url: Option<&Url>,
        context: &mut Context,
    ) -> JsResult<()> {
        let realm = context.current_realm();
        JsEngine::evaluate_module(context, code, &realm).map_err(JsError::from_engine)?;
        super::ContextExt::run_microtasks(context)
    }
}

pub(crate) fn new_context(
    _clock: ScriptClock,
    _fetcher: Rc<RefCell<Box<dyn ScriptFetcher>>>,
    _base_url: Option<&Url>,
) -> (Context, ModuleLoader) {
    let mut context = Context::new();
    let log = native_function(
        js_string!("log"),
        1,
        |_, args, context| {
            let message = args.first().cloned().unwrap_or_default();
            let message = message.to_string(context)?.to_std_string_lossy();
            log::debug!(target: "js_console", "{message}");
            Ok(JsValue::undefined())
        },
        &mut context,
    );
    let parse_url = native_function(js_string!("parseUrl"), 2, parse_url, &mut context);
    let set_url = native_function(js_string!("setUrl"), 3, set_url, &mut context);
    let install = evaluate(&mut context, WEB_APIS_JS)
        .ok()
        .and_then(|install| install.as_object())
        .expect("the web API script evaluates to a function");
    if install
        .call(
            &JsValue::undefined(),
            &[log.into(), parse_url.into(), set_url.into()],
            &mut context,
        )
        .is_err()
    {
        panic!("failed to install web APIs");
    }
    (context, ModuleLoader)
}

pub(crate) fn evaluate(context: &mut Context, source: &str) -> JsResult<JsValue> {
    ExecutionContext::evaluate_script(context, source)
        .map(JsValue::from_engine)
        .map_err(JsError::from_engine)
}

/// The URL's components, in the order of `PARTS` in the web API script
fn url_parts(url: &Url, context: &mut Context) -> JsValue {
    use url::quirks;
    let parts = [
        quirks::href(url).to_string(),
        quirks::protocol(url).to_string(),
        quirks::username(url).to_string(),
        quirks::password(url).to_string(),
        quirks::host(url).to_string(),
        quirks::hostname(url).to_string(),
        quirks::port(url).to_string(),
        quirks::pathname(url).to_string(),
        quirks::search(url).to_string(),
        quirks::hash(url).to_string(),
        quirks::origin(url),
    ];
    JsArray::from_iter(parts.map(|part| JsString::from(part).into()), context).into()
}

fn string_arg(args: &[JsValue], index: usize, context: &mut Context) -> JsResult<String> {
    let value = args.get(index).cloned().unwrap_or_default();
    Ok(value.to_string(context)?.to_std_string_lossy())
}

fn parse_url(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let input = string_arg(args, 0, context)?;
    let url = match args.get(1) {
        Some(base) if !base.is_undefined() => {
            Url::parse(&string_arg(args, 1, context)?).and_then(|base| base.join(&input))
        }
        _ => Url::parse(&input),
    };
    Ok(url.map_or(JsValue::null(), |url| url_parts(&url, context)))
}

fn set_url(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    use url::quirks;
    let Ok(mut url) = Url::parse(&string_arg(args, 0, context)?) else {
        return Ok(JsValue::null());
    };
    let value = string_arg(args, 2, context)?;
    let result = match string_arg(args, 1, context)?.as_str() {
        "href" => quirks::set_href(&mut url, &value).map_err(|_| ()),
        "protocol" => quirks::set_protocol(&mut url, &value),
        "username" => quirks::set_username(&mut url, &value),
        "password" => quirks::set_password(&mut url, &value),
        "host" => quirks::set_host(&mut url, &value),
        "hostname" => quirks::set_hostname(&mut url, &value),
        "port" => quirks::set_port(&mut url, &value),
        "pathname" => {
            quirks::set_pathname(&mut url, &value);
            Ok(())
        }
        "search" => {
            quirks::set_search(&mut url, &value);
            Ok(())
        }
        "hash" => {
            quirks::set_hash(&mut url, &value);
            Ok(())
        }
        _ => Err(()),
    };
    match result {
        Ok(()) => Ok(url_parts(&url, context)),
        Err(()) => Ok(JsValue::null()),
    }
}
