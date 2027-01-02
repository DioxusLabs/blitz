//! Event dispatch, window listeners, and uncaught exception reporting.

use blitz_dom::{BaseDocument, Node, NodeId, local_name};
use blitz_traits::events::{DomEvent, EventDispatchSource, EventState};
use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsError, JsNativeError, JsResult, JsString, JsValue, js_string};
use keyboard_types::Modifiers;

use super::ScriptRuntime;
use crate::dom::event::{EventRef, create_event, create_event_for_dom_event};
use crate::dom::node::listener_options;
use crate::dom::{
    dom_ctx, dom_exception, js_str, node_wrapper, reflects_window_handler, this_node_id,
};
use crate::state::{DomCtx, Listener};

/// Report an unhandled JavaScript error: record it in the runtime state for the
/// embedder to collect via
/// [`ScriptDocument::take_js_errors`](crate::ScriptDocument::take_js_errors),
/// then fire an `error` event at the window (the HTML "report an exception"
/// steps) so that `window.onerror` / `addEventListener("error")` handlers
/// observe it.
pub(super) fn report_js_error(ctx: &DomCtx, context: &mut Context, what: &str, error: &JsError) {
    #[cfg(feature = "tracing")]
    tracing::error!("Uncaught JS error in {what}: {error}");
    let already_dispatching = {
        let mut state = ctx.state.borrow_mut();
        state.record_error(format!("Uncaught JS error in {what}: {error}"));
        std::mem::replace(&mut state.dispatching_error_event, true)
    };
    if already_dispatching {
        return;
    }
    dispatch_error_event(ctx, context, error);
    ctx.state.borrow_mut().dispatching_error_event = false;
}

/// Fire an `ErrorEvent`-shaped `error` event at the window for an uncaught
/// exception. Exceptions thrown by the handlers themselves are recorded (via
/// [`report_js_error`]) but do not fire further `error` events.
fn dispatch_error_event(ctx: &DomCtx, context: &mut Context, error: &JsError) {
    let listeners: Vec<Listener> = {
        let mut state = ctx.state.borrow_mut();
        match state.window_listeners.get_mut("error") {
            Some(listeners) => {
                let cloned = listeners.clone();
                listeners.retain(|l| !l.once);
                cloned
            }
            None => Vec::new(),
        }
    };
    let onerror = context
        .global_object()
        .get(js_string!("onerror"), context)
        .ok()
        .and_then(|handler| handler.as_object().filter(|h| h.is_callable()));
    if listeners.is_empty() && onerror.is_none() {
        return;
    }

    let global: JsValue = context.global_object().into();
    let event_obj = create_event(ctx, "error", false, true, &global, context);
    crate::dom::define_value(&event_obj, "currentTarget", global.clone(), context);
    let error_value = error
        .clone()
        .into_opaque(context)
        .unwrap_or_else(|_| js_str(&error.to_string()));
    let message = error_value
        .as_object()
        .and_then(|obj| obj.get(js_string!("message"), context).ok())
        .filter(|message| message.is_string())
        .unwrap_or_else(|| js_str(&error.to_string()));
    crate::dom::define_value(&event_obj, "message", message.clone(), context);
    crate::dom::define_value(&event_obj, "filename", js_str(""), context);
    crate::dom::define_value(&event_obj, "lineno", JsValue::from(0), context);
    crate::dom::define_value(&event_obj, "colno", JsValue::from(0), context);
    crate::dom::define_value(&event_obj, "error", error_value.clone(), context);

    for listener in listeners {
        if let Err(error) = listener
            .callback
            .call(&global, &[event_obj.clone().into()], context)
        {
            report_js_error(ctx, context, "error event listener", &error);
        }
    }
    // `window.onerror(message, source, lineno, colno, error)`
    if let Some(handler) = onerror {
        let args = [
            message,
            js_str(""),
            JsValue::from(0),
            JsValue::from(0),
            error_value,
        ];
        if let Err(error) = handler.call(&global, &args, context) {
            report_js_error(ctx, context, "error event listener", &error);
        }
    }
}

fn event_flag(event: &JsObject, flag: impl FnOnce(&EventRef) -> bool) -> bool {
    event
        .downcast_ref::<EventRef>()
        .is_some_and(|event| flag(&event))
}

/// A stop on the path of an event
#[derive(Clone, Copy)]
pub(crate) enum PathItem {
    Node(NodeId),
    Window,
}

impl PathItem {
    fn wrapper(self, ctx: &DomCtx, context: &mut Context) -> JsObject {
        match self {
            Self::Node(node_id) => node_wrapper(ctx, node_id, context),
            Self::Window => context.global_object(),
        }
    }

    /// The listeners for `name` that run in the capture phase, or those that do not.
    /// `once` listeners are removed.
    fn take_listeners(self, ctx: &DomCtx, name: &str, capture: bool) -> Vec<JsObject> {
        let mut state = ctx.state.borrow_mut();
        let listeners = match self {
            Self::Node(node_id) => state
                .node_listeners
                .get_mut(&node_id)
                .and_then(|map| map.get_mut(name)),
            Self::Window => state.window_listeners.get_mut(name),
        };
        let Some(listeners) = listeners else {
            return Vec::new();
        };
        let callbacks = listeners
            .iter()
            .filter(|listener| listener.capture == capture)
            .map(|listener| listener.callback.clone())
            .collect();
        listeners.retain(|listener| listener.capture != capture || !listener.once);
        callbacks
    }

    /// Whether there are listeners for `name`, or only capturing ones if `only_capture` is set
    fn has_listeners(self, ctx: &DomCtx, name: &str, only_capture: bool) -> bool {
        let state = ctx.state.borrow();
        let listeners = match self {
            Self::Node(node_id) => state
                .node_listeners
                .get(&node_id)
                .and_then(|map| map.get(name)),
            Self::Window => state.window_listeners.get(name),
        };
        listeners.is_some_and(|listeners| {
            listeners
                .iter()
                .any(|listener| listener.capture || !only_capture)
        })
    }

    /// The function in the `on<event>` property
    fn handler(self, ctx: &DomCtx, name: &str, context: &mut Context) -> Option<JsObject> {
        let object = match self {
            // The handler of the window, which runs when the event gets there
            Self::Node(node_id) if reflects_window_handler(ctx, node_id, name) => return None,
            // Only a node that script has touched can have a handler
            Self::Node(node_id) => ctx.state.borrow().node_wrappers.get(&node_id).cloned()?,
            Self::Window => context.global_object(),
        };
        let on_name = JsString::from(format!("on{name}"));
        let handler = object.get(on_name, context).ok()?.as_object()?;
        handler.is_callable().then_some(handler)
    }
}

/// The path of an event at `target`: the target, its ancestors, the document and the window.
/// It ends below the document if the target is not in it, and `load` skips the window.
fn event_path(ctx: &DomCtx, target: NodeId, name: &str) -> Vec<PathItem> {
    let doc = ctx.doc.borrow();
    let document_id = doc.root_node().id;
    let mut path = vec![PathItem::Node(target)];
    let mut node_id = target;
    while let Some(parent) = doc.get_node(node_id).and_then(|node| node.parent) {
        path.push(PathItem::Node(parent));
        node_id = parent;
    }
    if node_id == document_id && name != "load" {
        path.push(PathItem::Window);
    }
    path
}

/// Values of `Event.eventPhase`
const CAPTURING_PHASE: u32 = 1;
const AT_TARGET: u32 = 2;
const BUBBLING_PHASE: u32 = 3;

/// Call the listeners for `event_obj` along `path`, which starts with the target: first the
/// capturing ones from the end of the path down to the target, then the others from the
/// target up. Returns `true` if any listener was invoked.
fn call_listeners(
    ctx: &DomCtx,
    path: &[PathItem],
    event_obj: &JsObject,
    context: &mut Context,
) -> bool {
    let Some((name, bubbles)) = event_obj
        .downcast_ref::<EventRef>()
        .map(|event| (event.event_type.clone(), event.bubbles))
    else {
        return false;
    };

    // `window.event`: the event being dispatched is readable from the global
    // object for the duration of the dispatch, for listeners written against
    // the old IE-style API (`window.event.keyCode`) rather than the argument.
    let window = context.global_object();
    let previous_event = window
        .get(JsString::from("event"), context)
        .unwrap_or(JsValue::undefined());
    crate::dom::define_value(&window, "event", event_obj.clone().into(), context);
    if let Some(event) = event_obj.downcast_ref::<EventRef>() {
        event.path.replace(path.to_vec());
        event.dispatching.set(true);
    }

    let capturing = (0..path.len()).rev().map(|index| (index, true));
    let end = if bubbles { path.len() } else { 1 };
    let bubbling = (0..end).map(|index| (index, false));
    let mut any_called = false;

    'path: for (index, capture) in capturing.chain(bubbling) {
        let item = path[index];
        let mut callbacks = item.take_listeners(ctx, &name, capture);
        if !capture {
            callbacks.extend(item.handler(ctx, &name, context));
        }
        if callbacks.is_empty() {
            continue;
        }

        let current_target: JsValue = item.wrapper(ctx, context).into();
        crate::dom::define_value(event_obj, "currentTarget", current_target.clone(), context);
        let phase = match (index, capture) {
            (0, _) => AT_TARGET,
            (_, true) => CAPTURING_PHASE,
            (_, false) => BUBBLING_PHASE,
        };
        crate::dom::define_value(event_obj, "eventPhase", JsValue::from(phase), context);

        for callback in callbacks {
            any_called = true;
            if let Err(error) = callback.call(&current_target, &[event_obj.clone().into()], context)
            {
                report_js_error(ctx, context, "event listener", &error);
            }
            if event_flag(event_obj, |event| event.stopped_immediate.get()) {
                break 'path;
            }
        }
        if event_flag(event_obj, |event| event.stopped.get()) {
            break;
        }
    }

    if let Some(event) = event_obj.downcast_ref::<EventRef>() {
        event.path.take();
        event.dispatching.set(false);
    }
    crate::dom::define_value(event_obj, "currentTarget", JsValue::null(), context);
    crate::dom::define_value(event_obj, "eventPhase", JsValue::from(0), context);
    crate::dom::define_value(&window, "event", previous_event, context);
    any_called
}

/// `Event.composedPath()`
pub(crate) fn composed_path(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let path = this
        .as_object()
        .and_then(|event| {
            event
                .downcast_ref::<EventRef>()
                .map(|e| e.path.borrow().clone())
        })
        .unwrap_or_default();
    let targets: Vec<JsValue> = path
        .into_iter()
        .map(|item| item.wrapper(&ctx, context).into())
        .collect();
    Ok(JsArray::from_iter(targets, context).into())
}

/// How many events from script may be dispatched inside each other. Every level uses native stack,
/// so a listener that dispatches its own event again must not go on without an end.
const MAX_DISPATCH_DEPTH: usize = 64;

/// `Node.dispatchEvent(event)`
pub(crate) fn node_dispatch_event(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let path = |name: &str| event_path(&ctx, node_id, name);
    let click = args.first().and_then(|event| event.as_object());
    let Some(click) = click.filter(|event| is_mouse_click(event, context)) else {
        return dispatch_script_event(&ctx, path, this, args, context);
    };
    let bubbles = event_flag(&click, |event| event.bubbles);
    dispatch_click(&ctx, node_id, bubbles, context, |context| {
        dispatch_script_event(&ctx, path, this, args, context)
    })
}

/// Whether the event has a default action when script dispatches it: only a `MouseEvent` of
/// type `click` does
fn is_mouse_click(event: &JsObject, context: &mut Context) -> bool {
    if !event_flag(event, |event| event.event_type == "click") {
        return false;
    }
    let mouse_event = context
        .global_object()
        .get(js_string!("MouseEvent"), context);
    mouse_event
        .and_then(|constructor| JsValue::from(event.clone()).instance_of(&constructor, context))
        .unwrap_or(false)
}

fn synthetic_click(ctx: &DomCtx, node_id: NodeId) -> Option<DomEvent> {
    let doc = ctx.doc.borrow();
    let data = doc
        .get_node(node_id)?
        .synthetic_click_event(Modifiers::empty());
    let source = EventDispatchSource::Script;
    Some(DomEvent::new(node_id, data, source, doc.frame_time()))
}

/// Run the listeners of a click with `dispatch`, which returns whether none of them prevented
/// the default action, and then do what the click does. A checkbox or radio button toggles
/// before that, and back if it is prevented.
fn dispatch_click(
    ctx: &DomCtx,
    node_id: NodeId,
    bubbles: bool,
    context: &mut Context,
    dispatch: impl FnOnce(&mut Context) -> JsResult<JsValue>,
) -> JsResult<JsValue> {
    let toggled = if is_disabled(ctx, node_id) {
        None
    } else {
        ctx.doc.borrow_mut().toggle_for_click(node_id)
    };
    let not_prevented = dispatch(context);
    let is_prevented = !matches!(&not_prevented, Ok(value) if value.to_boolean());
    if let Some(toggled) = toggled {
        dispatch_caused_events(ctx, context, |doc| {
            let timestamp = doc.frame_time();
            doc.finish_toggle(toggled, is_prevented, false, timestamp);
        });
    } else if !is_prevented {
        run_click_default_action(ctx, node_id, bubbles, context);
    }
    not_prevented
}

/// What a click does: follow a link, toggle a checkbox, submit a form and so on. The events
/// that this causes (such as `change` and `submit`) are dispatched before this returns.
fn run_click_default_action(ctx: &DomCtx, node_id: NodeId, bubbles: bool, context: &mut Context) {
    // Text and comments do nothing themselves
    let element_id = {
        let doc = ctx.doc.borrow();
        doc.get_node(node_id).and_then(|node| match node.parent {
            _ if node.is_element() => Some(node_id),
            parent if bubbles => {
                parent.filter(|id| doc.get_node(*id).is_some_and(Node::is_element))
            }
            _ => None,
        })
    };
    let Some(node_id) = element_id.filter(|node_id| !is_disabled(ctx, *node_id)) else {
        return;
    };
    let Some(mut click) = synthetic_click(ctx, node_id) else {
        return;
    };
    click.bubbles = bubbles;
    dispatch_caused_events(ctx, context, |doc| doc.handle_dom_event(&mut click, false));
}

/// Dispatch the events that `action` queues before returning
fn dispatch_caused_events(
    ctx: &DomCtx,
    context: &mut Context,
    action: impl FnOnce(&mut BaseDocument),
) {
    let events = ctx.doc.borrow_mut().collect_events(action);
    ctx.state.borrow_mut().dispatch_depth += 1;
    for mut event in events {
        let mut event_state = EventState::default();
        dispatch_dom_event_to_listeners(ctx, &event, &mut event_state, context);
        let prevented = event.cancelable && event_state.is_cancelled();
        // A listener may have dropped the target
        let mut doc = ctx.doc.borrow_mut();
        if doc.get_node(event.target).is_some() {
            doc.handle_dom_event(&mut event, prevented);
        }
    }
    ctx.state.borrow_mut().dispatch_depth -= 1;
}

/// Whether the element is a form control that is disabled, by itself or by a `<fieldset>`
fn is_disabled(ctx: &DomCtx, node_id: NodeId) -> bool {
    let doc = ctx.doc.borrow();
    let element = |node_id| doc.get_node(node_id).and_then(|node| node.element_data());
    if !element(node_id).is_some_and(|element| element.can_be_disabled()) {
        return false;
    }
    if element(node_id).is_some_and(|element| element.has_attr(local_name!("disabled"))) {
        return true;
    }
    let mut child_id = node_id;
    while let Some(parent) = doc
        .get_node(child_id)
        .and_then(|node| doc.get_node(node.parent?))
    {
        let is_disabled_fieldset = parent.element_data().is_some_and(|element| {
            element.name.local == local_name!("fieldset")
                && element.has_attr(local_name!("disabled"))
        });
        // What is in the first `<legend>` stays enabled
        let mut legends = parent.children.iter().filter(|&&id| {
            element(id).is_some_and(|element| element.name.local == local_name!("legend"))
        });
        if is_disabled_fieldset && legends.next() != Some(&child_id) {
            return true;
        }
        child_id = parent.id;
    }
    false
}

/// `element.click()`
pub(crate) fn element_click(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let Some(event) = synthetic_click(&ctx, node_id).filter(|_| !is_disabled(&ctx, node_id)) else {
        return Ok(JsValue::undefined());
    };
    if !ctx.state.borrow_mut().clicking.insert(node_id) {
        return Ok(JsValue::undefined());
    }

    let event_obj = create_event_for_dom_event(&ctx, &event, this, context);
    let path = |name: &str| event_path(&ctx, node_id, name);
    let not_prevented = dispatch_click(&ctx, node_id, true, context, |context| {
        dispatch_script_event(&ctx, path, this, &[event_obj.into()], context)
    });
    ctx.state.borrow_mut().clicking.remove(&node_id);
    not_prevented?;
    Ok(JsValue::undefined())
}

/// `window.dispatchEvent(event)`
pub(super) fn window_dispatch_event(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let window = context.global_object().into();
    dispatch_script_event(&ctx, |_| vec![PathItem::Window], &window, args, context)
}

/// Run the listeners for an event from script before returning. Returns `false` if a listener
/// cancelled the event.
fn dispatch_script_event(
    ctx: &DomCtx,
    path: impl FnOnce(&str) -> Vec<PathItem>,
    target: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let Some(event_obj) = args
        .first()
        .and_then(|event| event.as_object())
        .filter(|event| event.is::<EventRef>())
    else {
        return Err(JsNativeError::typ()
            .with_message("dispatchEvent: the argument is not an Event")
            .into());
    };
    if event_flag(&event_obj, |event| event.dispatching.get()) {
        let message = "The event is already being dispatched";
        return Err(dom_exception(context, "InvalidStateError", message));
    }
    if ctx.state.borrow().dispatch_depth >= MAX_DISPATCH_DEPTH {
        return Err(JsNativeError::range()
            .with_message("Too many nested events")
            .into());
    }

    let path = event_obj
        .downcast_ref::<EventRef>()
        .map(|event| path(&event.event_type))
        .unwrap_or_default();
    crate::dom::define_value(&event_obj, "isTrusted", JsValue::from(false), context);
    crate::dom::define_value(&event_obj, "target", target.clone(), context);
    crate::dom::define_value(&event_obj, "srcElement", target.clone(), context);

    ctx.state.borrow_mut().dispatch_depth += 1;
    if !event_flag(&event_obj, |event| event.stopped.get()) {
        call_listeners(ctx, &path, &event_obj, context);
    }
    ctx.state.borrow_mut().dispatch_depth -= 1;

    if let Some(event) = event_obj.downcast_ref::<EventRef>() {
        event.stopped.set(false);
        event.stopped_immediate.set(false);
    }
    let prevented = event_flag(&event_obj, |event| event.prevented.get());
    Ok(JsValue::from(!prevented))
}

/// Dispatch a Blitz DOM event to the listeners on the path from its target up to the window.
/// Returns `true` if any listener was invoked.
fn dispatch_dom_event_to_listeners(
    ctx: &DomCtx,
    event: &DomEvent,
    event_state: &mut EventState,
    context: &mut Context,
) -> bool {
    dispatch_to_listeners(
        ctx,
        event.target,
        event.name(),
        event.bubbles,
        |ctx, target, context| create_event_for_dom_event(ctx, event, target, context),
        event_state,
        context,
    )
}

/// Dispatch an event named `name` at `target`, using `make_event` to lazily
/// construct the JS event object. Returns `true` if any listener was invoked.
fn dispatch_to_listeners(
    ctx: &DomCtx,
    target: NodeId,
    name: &str,
    bubbles: bool,
    make_event: impl FnOnce(&DomCtx, &JsValue, &mut Context) -> JsObject,
    event_state: &mut EventState,
    context: &mut Context,
) -> bool {
    let path = event_path(ctx, target, name);

    // Fast path: bail before creating an event that nothing listens to
    let may_have_listeners = path.iter().enumerate().any(|(index, item)| {
        let only_capture = index > 0 && !bubbles;
        item.has_listeners(ctx, name, only_capture)
            || (!only_capture && item.handler(ctx, name, context).is_some())
    });
    if !may_have_listeners {
        return false;
    }

    let target: JsValue = node_wrapper(ctx, target, context).into();
    let event_obj = make_event(ctx, &target, context);
    let any_called = call_listeners(ctx, &path, &event_obj, context);

    // Feed `preventDefault` / `stopPropagation` back into Blitz
    if event_flag(&event_obj, |event| event.prevented.get()) {
        event_state.prevent_default();
    }
    if event_flag(&event_obj, |event| event.stopped.get()) {
        event_state.stop_propagation();
    }
    if any_called {
        event_state.request_redraw();
    }

    any_called
}

impl ScriptRuntime {
    /// Install the `<body onload="...">` attribute (if any) as the window's
    /// `load` event handler, per the HTML spec (event handler attributes on
    /// `<body>` apply to the window). Handlers assigned to `window.onload` by
    /// scripts take precedence.
    pub fn install_body_onload_attribute(&mut self) {
        let code: Option<String> = {
            let doc = self.ctx.doc.borrow();
            let mut stack = vec![doc.root_node().id];
            let mut code = None;
            while let Some(node_id) = stack.pop() {
                let Some(node) = doc.get_node(node_id) else {
                    continue;
                };
                if let Some(element) = node.element_data() {
                    if element.name.local == blitz_dom::local_name!("body") {
                        code = element
                            .attr(blitz_dom::local_name!("onload"))
                            .map(str::to_string);
                        break;
                    }
                }
                stack.extend(node.children.iter().rev().copied());
            }
            code
        };
        let Some(code) = code else { return };

        // Don't override a handler assigned via `window.onload = ...`
        let already_set = self
            .context
            .global_object()
            .get(js_string!("onload"), &mut self.context)
            .ok()
            .and_then(|value| value.as_object())
            .is_some_and(|obj| obj.is_callable());
        if already_set {
            return;
        }

        let script = format!("window.onload = function (event) {{\n{code}\n}};");
        self.eval_internal(&script, "<body onload attribute>");
    }

    /// Dispatch a Blitz DOM event to JavaScript event listeners registered on
    /// the path from its target up to the window.
    ///
    /// Returns `true` if any listener was invoked.
    pub fn dispatch_dom_event(&mut self, event: &DomEvent, event_state: &mut EventState) -> bool {
        let any_called =
            dispatch_dom_event_to_listeners(&self.ctx, event, event_state, &mut self.context);

        if any_called {
            self.run_jobs("event microtasks");
        }

        any_called
    }

    /// Dispatch a simple event (e.g. `DOMContentLoaded`) targeting the document node
    pub fn dispatch_document_event(&mut self, name: &str) -> bool {
        let root_id = self.ctx.doc.borrow().root_node().id;
        let mut event_state = EventState::default();
        let ran = dispatch_to_listeners(
            &self.ctx,
            root_id,
            name,
            true,
            |ctx, target, context| create_event(ctx, name, true, false, target, context),
            &mut event_state,
            &mut self.context,
        );
        if ran {
            self.run_jobs("event microtasks");
        }
        ran
    }

    /// Dispatch a simple event (e.g. `load`) targeting the window
    pub fn dispatch_window_event(&mut self, name: &str) -> bool {
        let ctx = self.ctx.clone();
        let context = &mut self.context;

        let global: JsValue = context.global_object().into();
        let event_obj = create_event(&ctx, name, false, false, &global, context);
        let any_called = call_listeners(&ctx, &[PathItem::Window], &event_obj, context);

        if any_called {
            self.run_jobs("event microtasks");
        }
        any_called
    }
}

pub(super) fn window_add_event_listener(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let event_type =
        crate::dom::to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let Some(callback) = args
        .get(1)
        .and_then(|value| value.as_object())
        .filter(|obj| obj.is_callable())
    else {
        return Ok(JsValue::undefined());
    };

    let (capture, once) = listener_options(args.get(2), context)?;

    let mut state = ctx.state.borrow_mut();
    let listeners = state.window_listeners.entry(event_type).or_default();
    if !listeners
        .iter()
        .any(|l| JsObject::equals(&l.callback, &callback) && l.capture == capture)
    {
        listeners.push(Listener {
            callback,
            capture,
            once,
        });
    }
    Ok(JsValue::undefined())
}

pub(super) fn window_remove_event_listener(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let event_type =
        crate::dom::to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let Some(callback) = args.get(1).and_then(|value| value.as_object()) else {
        return Ok(JsValue::undefined());
    };

    let (capture, _) = listener_options(args.get(2), context)?;

    let mut state = ctx.state.borrow_mut();
    if let Some(listeners) = state.window_listeners.get_mut(&event_type) {
        listeners.retain(|l| !(JsObject::equals(&l.callback, &callback) && l.capture == capture));
    }
    Ok(JsValue::undefined())
}
