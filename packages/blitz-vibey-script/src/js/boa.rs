//! Boa-specific setup: the clock, module loader, console and `boa_runtime` web APIs.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Finalize, Source, Trace};
use boa_runtime::Console;
use boa_runtime::console::{ConsoleState, Logger};
use url::Url;

use super::{JsError, JsResult, JsValue};
use crate::clock::ScriptClock;
use crate::fetch::ScriptFetcher;

#[path = "boa_modules.rs"]
mod modules;
pub(crate) use modules::ModuleLoader;

pub(crate) type Types = js_engine::boa::BoaTypes;
pub(crate) type Context = js_engine::boa::BoaContext;

/// Console logger which routes all console output to the `log` crate at
/// `debug` level (target `js_console`), keeping stdout/stderr clean.
#[derive(Debug, Trace, Finalize)]
struct LogCrateLogger;

type BoaContext = boa_engine::Context;
type BoaResult = boa_engine::JsResult<()>;

impl Logger for LogCrateLogger {
    fn log(&self, msg: String, _: &ConsoleState, _: &mut BoaContext) -> BoaResult {
        log::debug!(target: "js_console", "{msg}");
        Ok(())
    }
    fn info(&self, msg: String, state: &ConsoleState, context: &mut BoaContext) -> BoaResult {
        self.log(msg, state, context)
    }
    fn warn(&self, msg: String, state: &ConsoleState, context: &mut BoaContext) -> BoaResult {
        self.log(msg, state, context)
    }
    fn error(&self, msg: String, state: &ConsoleState, context: &mut BoaContext) -> BoaResult {
        self.log(msg, state, context)
    }
}

pub(crate) fn new_context(
    clock: ScriptClock,
    fetcher: Rc<RefCell<Box<dyn ScriptFetcher>>>,
    base_url: Option<&Url>,
) -> (Context, ModuleLoader) {
    let loader = ModuleLoader::new(fetcher, base_url.cloned());
    // Share the runtime's clock with boa so that `Date` observes the same
    // (possibly virtual) time as timers
    let mut context = boa_engine::Context::builder()
        .module_loader(loader.0.clone())
        .clock(Rc::new(crate::clock::BoaClockAdapter::new(clock)))
        .build()
        .expect("failed to build JS context");

    Console::register_with_logger(LogCrateLogger, &mut context)
        .expect("failed to register console");

    // Register boa_runtime's web-API extensions: atob/btoa, TextEncoder/
    // TextDecoder, structuredClone, queueMicrotask and URL.
    //
    // Deliberately NOT registered:
    // - TimeoutExtension: blitz-vibey-script has its own setTimeout/setInterval/
    //   requestAnimationFrame implementation integrated with the document's
    //   event loop and timer thread
    // - FetchExtension/AbortControllerExtension: fetch should go through
    //   the embedder's net provider, not an internal HTTP client
    boa_runtime::register_extensions(
        (
            boa_runtime::extensions::Base64Extension,
            boa_runtime::extensions::EncodingExtension,
            boa_runtime::extensions::StructuredCloneExtension,
            boa_runtime::extensions::MicrotaskExtension,
            boa_runtime::extensions::UrlExtension,
        ),
        None,
        &mut context,
    )
    .expect("failed to register boa_runtime extensions");

    (Context::from_context(context), loader)
}

/// Evaluate a classic script. This bypasses `js_engine`, which drops the message of an
/// error that script cannot catch, such as an exceeded runtime limit.
pub(crate) fn evaluate(context: &mut Context, source: &str) -> JsResult<JsValue> {
    let context = context.context();
    match context.eval(Source::from_bytes(source)) {
        Ok(value) => Ok(JsValue::from_engine(value)),
        Err(error) => Err(convert_error(error, context)),
    }
}

fn convert_error(error: boa_engine::JsError, context: &mut BoaContext) -> JsError {
    let message = error.to_string();
    match error.into_opaque(context) {
        Ok(value) => JsError::from_engine(value),
        Err(_) => JsError::Uncatchable(message),
    }
}
