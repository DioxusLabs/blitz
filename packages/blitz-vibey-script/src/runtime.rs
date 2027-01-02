//! Runtime construction, script evaluation, and microtask execution.
//!
//! API installation lives in `bootstrap`; event dispatch, timers, module
//! loading, and window/CSS/fetch bindings have separate implementations.

use std::cell::RefCell;
use std::rc::Rc;

use blitz_dom::BaseDocument;
use url::Url;

use crate::fetch::ScriptFetcher;
use crate::js::{self, Context, ContextExt as _};
use crate::state::{DomCtx, ReadyState};
use bootstrap::{BOOTSTRAP_JS, GEOMETRY_JS};
use events::report_js_error;

mod bootstrap;
mod css;
mod events;
mod fetch;
mod timers;
pub(crate) use timers::FRAME_INTERVAL;
mod window;

pub(crate) struct ScriptRuntime {
    pub context: Context,
    pub ctx: DomCtx,
    module_loader: js::ModuleLoader,
}

impl ScriptRuntime {
    pub fn new(
        doc: Rc<RefCell<BaseDocument>>,
        base_url: Option<&Url>,
        fetcher: Rc<RefCell<Box<dyn ScriptFetcher>>>,
    ) -> Self {
        let ctx = DomCtx::new(doc);
        {
            let mut state = ctx.state.borrow_mut();
            state.base_url = base_url.cloned();
            state.fetcher = Some(fetcher.clone());
        }
        let clock = ctx.state.borrow().clock.clone();
        let (mut context, module_loader) = js::new_context(clock, fetcher, base_url);
        context.insert_data(ctx.clone());

        crate::dom::init_protos(&ctx, &mut context);

        bootstrap::register_globals(&ctx, base_url, &mut context);

        let mut runtime = Self {
            context,
            ctx,
            module_loader,
        };

        // Install JavaScript APIs after the native bindings.
        runtime.eval_internal(BOOTSTRAP_JS, "<blitz-bootstrap>");
        runtime.eval_internal(GEOMETRY_JS, "<blitz-geometry>");

        runtime
    }

    /// Evaluate a script, logging (but not propagating) any uncaught errors,
    /// then drain the microtask queue.
    pub fn eval(&mut self, code: &str, description: &str) {
        self.eval_internal(code, description);
        self.run_jobs(description);
    }

    fn eval_internal(&mut self, code: &str, description: &str) {
        if let Err(error) = self.context.evaluate(code) {
            report_js_error(&self.ctx, &mut self.context, description, &error);
        }
    }

    /// Evaluate an ES module script. Uncaught errors are logged (but not
    /// propagated), matching [`eval`](Self::eval).
    pub fn eval_module(&mut self, code: &str, url: Option<&Url>) {
        let description = url.map(Url::as_str).unwrap_or("<inline module>");
        if let Err(error) = self.module_loader.evaluate(code, url, &mut self.context) {
            report_js_error(&self.ctx, &mut self.context, description, &error);
        }
    }

    /// Run pending promise jobs (microtasks)
    pub fn run_jobs(&mut self, description: &str) {
        if let Err(error) = self.context.run_microtasks() {
            report_js_error(&self.ctx, &mut self.context, description, &error);
        }
    }

    /// Set the value exposed as `document.readyState`
    pub fn set_ready_state(&mut self, ready_state: ReadyState) {
        self.ctx.state.borrow_mut().ready_state = ready_state;
    }
}

impl Drop for ScriptRuntime {
    fn drop(&mut self) {
        // Release our JS handles before the engine is torn down. On QuickJS, every handle
        // dropped after its realm closes runs a full garbage collection.
        let state = std::mem::take(&mut *self.ctx.state.borrow_mut());
        drop(state);
    }
}
