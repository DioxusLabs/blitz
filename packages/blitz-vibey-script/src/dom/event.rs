//! JS `Event` objects dispatched to script event listeners.

use std::cell::{Cell, RefCell};

use blitz_traits::events::{
    BlitzDataTransferArc, BlitzKeyEvent, BlitzPointerEvent, BlitzWheelDelta, DomEvent, DomEventData,
};
use blitz_traits::time::Timestamp;
use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsArray;
use boa_engine::value::JsValue;
use boa_engine::{Context, Finalize, JsData, JsNativeError, JsResult, Trace};
use keyboard_types::Modifiers;

use super::{define_accessor, define_method, define_value, dom_ctx, js_str, to_rust_string};
use crate::runtime::{PathItem, composed_path};
use crate::state::DomCtx;

/// Native data attached to JS `Event` objects. Tracks the flags set by
/// `preventDefault` / `stopPropagation` so they can be read back after dispatch.
#[derive(Trace, Finalize, JsData)]
pub(crate) struct EventRef {
    #[unsafe_ignore_trace]
    pub event_type: String,
    #[unsafe_ignore_trace]
    pub bubbles: bool,
    #[unsafe_ignore_trace]
    cancelable: bool,
    /// Set while listeners are running, except for the window's `error` event
    #[unsafe_ignore_trace]
    pub dispatching: Cell<bool>,
    #[unsafe_ignore_trace]
    pub prevented: Cell<bool>,
    #[unsafe_ignore_trace]
    pub stopped: Cell<bool>,
    #[unsafe_ignore_trace]
    pub stopped_immediate: Cell<bool>,
    /// What `composedPath` returns while listeners are running. Stays empty for the
    /// window's `error` event.
    #[unsafe_ignore_trace]
    pub path: RefCell<Vec<PathItem>>,
}

pub(crate) fn init_event_proto(proto: &JsObject, context: &mut Context) {
    define_method(proto, "preventDefault", 0, prevent_default, context);
    define_method(proto, "stopPropagation", 0, stop_propagation, context);
    define_method(proto, "composedPath", 0, composed_path, context);
    define_method(
        proto,
        "stopImmediatePropagation",
        0,
        stop_immediate_propagation,
        context,
    );
    define_accessor(
        proto,
        "defaultPrevented",
        Some(default_prevented),
        None,
        context,
    );
    // `Event.getModifierState(key)`. React's synthetic keyboard/mouse events
    // call `nativeEvent.getModifierState(...)`; without it, dispatching a
    // key/mouse event into React throws "not a callable function". Reads back
    // the event's own `ctrlKey`/`shiftKey`/`altKey`/`metaKey` fields.
    define_method(proto, "getModifierState", 1, get_modifier_state, context);
}

fn get_modifier_state(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let key = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let prop = match key.as_str() {
        "Control" => "ctrlKey",
        "Shift" => "shiftKey",
        "Alt" => "altKey",
        "Meta" => "metaKey",
        _ => return Ok(JsValue::from(false)),
    };
    let state = this
        .as_object()
        .and_then(|obj| obj.get(boa_engine::JsString::from(prop), context).ok())
        .map(|value| value.to_boolean())
        .unwrap_or(false);
    Ok(JsValue::from(state))
}

fn event_ref<T>(this: &JsValue, f: impl FnOnce(&EventRef) -> T) -> Option<T> {
    this.as_object()
        .and_then(|obj| obj.downcast_ref::<EventRef>().map(|event| f(&event)))
}

fn prevent_default(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    event_ref(this, |event| {
        if event.cancelable {
            event.prevented.set(true);
        }
    });
    Ok(JsValue::undefined())
}

fn stop_propagation(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    event_ref(this, |event| event.stopped.set(true));
    Ok(JsValue::undefined())
}

fn stop_immediate_propagation(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    event_ref(this, |event| {
        event.stopped.set(true);
        event.stopped_immediate.set(true);
    });
    Ok(JsValue::undefined())
}

fn default_prevented(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(JsValue::from(
        event_ref(this, |event| event.prevented.get()).unwrap_or(false),
    ))
}

/// Create a JS event object with the standard `Event` fields
pub(crate) fn create_event(
    ctx: &DomCtx,
    event_type: &str,
    bubbles: bool,
    cancelable: bool,
    target: &JsValue,
    context: &mut Context,
) -> JsObject {
    let timestamp = ctx.doc.borrow().frame_time();
    create_event_at(
        ctx, event_type, bubbles, cancelable, target, timestamp, context,
    )
}

pub(crate) fn create_event_at(
    ctx: &DomCtx,
    event_type: &str,
    bubbles: bool,
    cancelable: bool,
    target: &JsValue,
    timestamp: Timestamp,
    context: &mut Context,
) -> JsObject {
    let proto = ctx.state.borrow().protos().event.clone();
    let event = JsObject::from_proto_and_data(
        Some(proto),
        EventRef {
            event_type: event_type.to_string(),
            bubbles,
            cancelable,
            dispatching: Cell::default(),
            prevented: Cell::default(),
            stopped: Cell::default(),
            stopped_immediate: Cell::default(),
            path: RefCell::default(),
        },
    );
    define_value(&event, "type", js_str(event_type), context);
    define_value(&event, "target", target.clone(), context);
    define_value(&event, "srcElement", target.clone(), context);
    define_value(&event, "currentTarget", JsValue::null(), context);
    define_value(&event, "bubbles", JsValue::from(bubbles), context);
    define_value(&event, "cancelable", JsValue::from(cancelable), context);
    define_value(&event, "composed", JsValue::from(false), context);
    define_value(&event, "isTrusted", JsValue::from(true), context);
    define_value(&event, "eventPhase", JsValue::from(2), context);
    let elapsed = timestamp - ctx.doc.borrow().time_origin();
    define_value(
        &event,
        "timeStamp",
        JsValue::from(elapsed.as_secs_f64() * 1000.0),
        context,
    );
    event
}

/// `__blitz_create_event(type, bubbles, cancelable, composed)`: the native event object
/// behind the `Event` constructor in the bootstrap script.
pub(crate) fn create_script_event(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let event_type = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let flag = |index: usize| args.get(index).is_some_and(JsValue::to_boolean);
    let event = create_event(
        &ctx,
        &event_type,
        flag(1),
        flag(2),
        &JsValue::null(),
        context,
    );
    define_value(&event, "composed", JsValue::from(flag(3)), context);
    define_value(&event, "isTrusted", JsValue::from(false), context);
    define_value(&event, "eventPhase", JsValue::from(0), context);
    Ok(event.into())
}

/// Make `event` an instance of the interface `name` (a global defined by the bootstrap
/// script).
fn set_event_interface(event: &JsObject, name: &str, context: &mut Context) {
    if let Some(proto) = interface_prototype(name, context) {
        event.set_prototype(Some(proto));
    }
}

fn interface_prototype(name: &str, context: &mut Context) -> Option<JsObject> {
    let interface = context
        .global_object()
        .get(boa_engine::JsString::from(name), context)
        .ok()?
        .as_object()?;
    interface
        .get(boa_engine::js_string!("prototype"), context)
        .ok()?
        .as_object()
}

#[derive(Trace, Finalize, JsData)]
struct DataTransferRef {
    #[unsafe_ignore_trace]
    store: BlitzDataTransferArc,
}

impl DataTransferRef {
    fn wrap(store: BlitzDataTransferArc, context: &mut Context) -> JsObject {
        let proto = interface_prototype("DataTransfer", context);
        let object = JsObject::from_proto_and_data(proto, Self { store });
        define_method(&object, "getData", 1, Self::get_data, context);
        define_method(&object, "setData", 2, Self::set_data, context);
        define_method(&object, "clearData", 0, Self::clear_data, context);
        define_accessor(&object, "types", Some(Self::types), None, context);
        object
    }

    fn store(this: &JsValue) -> JsResult<BlitzDataTransferArc> {
        this.as_object()
            .and_then(|obj| obj.downcast_ref::<Self>().map(|data| data.store.clone()))
            .ok_or_else(|| {
                JsNativeError::typ()
                    .with_message("Expected a DataTransfer")
                    .into()
            })
    }

    fn get_data(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let format = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
        let text = Self::store(this)?.borrow().get_data(&format);
        Ok(js_str(text.as_deref().unwrap_or_default()))
    }

    fn set_data(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let format = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
        let data = to_rust_string(args.get(1).unwrap_or(&JsValue::undefined()), context)?;
        let _ = Self::store(this)?.borrow_mut().set_data(&format, &data);
        Ok(JsValue::undefined())
    }

    fn clear_data(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let format = args
            .first()
            .map(|arg| to_rust_string(arg, context))
            .transpose()?;
        let _ = Self::store(this)?
            .borrow_mut()
            .clear_data(format.as_deref());
        Ok(JsValue::undefined())
    }

    fn types(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let types = Self::store(this)?.borrow().types();
        Ok(JsArray::from_iter(types.iter().map(|name| js_str(name)), context).into())
    }
}

fn add_modifiers(event: &JsObject, mods: Modifiers, context: &mut Context) {
    define_value(
        event,
        "ctrlKey",
        JsValue::from(mods.contains(Modifiers::CONTROL)),
        context,
    );
    define_value(
        event,
        "shiftKey",
        JsValue::from(mods.contains(Modifiers::SHIFT)),
        context,
    );
    define_value(
        event,
        "altKey",
        JsValue::from(mods.contains(Modifiers::ALT)),
        context,
    );
    define_value(
        event,
        "metaKey",
        JsValue::from(mods.contains(Modifiers::META)),
        context,
    );
}

fn add_pointer_fields(event: &JsObject, data: &BlitzPointerEvent, context: &mut Context) {
    define_value(
        event,
        "clientX",
        JsValue::from(data.client_x() as f64),
        context,
    );
    define_value(
        event,
        "clientY",
        JsValue::from(data.client_y() as f64),
        context,
    );
    define_value(event, "x", JsValue::from(data.client_x() as f64), context);
    define_value(event, "y", JsValue::from(data.client_y() as f64), context);
    define_value(event, "pageX", JsValue::from(data.page_x() as f64), context);
    define_value(event, "pageY", JsValue::from(data.page_y() as f64), context);
    define_value(
        event,
        "screenX",
        JsValue::from(data.screen_x() as f64),
        context,
    );
    define_value(
        event,
        "screenY",
        JsValue::from(data.screen_y() as f64),
        context,
    );
    define_value(
        event,
        "offsetX",
        JsValue::from(data.element_x() as f64),
        context,
    );
    define_value(
        event,
        "offsetY",
        JsValue::from(data.element_y() as f64),
        context,
    );
    define_value(event, "button", JsValue::from(data.button as u8), context);
    define_value(
        event,
        "buttons",
        JsValue::from(data.buttons.bits()),
        context,
    );
    define_value(event, "detail", JsValue::from(1), context);
    add_modifiers(event, data.mods, context);
}

fn add_key_fields(
    event: &JsObject,
    data: &BlitzKeyEvent,
    is_keypress: bool,
    context: &mut Context,
) {
    // Legacy fields: `keypress` reports the character, `keydown`/`keyup` the key
    let char_code = if is_keypress { data.char_code() } else { 0 };
    let key_code = if is_keypress {
        char_code
    } else {
        data.key_code()
    };
    define_value(event, "charCode", JsValue::from(char_code), context);
    define_value(event, "keyCode", JsValue::from(key_code), context);
    define_value(event, "which", JsValue::from(key_code), context);
    define_value(event, "key", js_str(&data.key.to_string()), context);
    define_value(event, "code", js_str(&data.code.to_string()), context);
    define_value(
        event,
        "location",
        JsValue::from(data.location as u32),
        context,
    );
    define_value(
        event,
        "repeat",
        JsValue::from(data.is_auto_repeating),
        context,
    );
    define_value(
        event,
        "isComposing",
        JsValue::from(data.is_composing),
        context,
    );
    add_modifiers(event, data.modifiers, context);
}

/// Create a JS event object for a Blitz [`DomEventData`], populating
/// type-specific fields (mouse coordinates, key names, etc)
pub(crate) fn create_event_for_dom_event(
    ctx: &DomCtx,
    dom_event: &DomEvent,
    target: &JsValue,
    context: &mut Context,
) -> JsObject {
    let event = create_event_at(
        ctx,
        dom_event.name(),
        dom_event.bubbles,
        dom_event.cancelable,
        target,
        dom_event.timestamp,
        context,
    );
    if !dom_event.is_trusted() {
        define_value(&event, "isTrusted", JsValue::from(false), context);
    }

    match &dom_event.data {
        DomEventData::PointerMove(pointer)
        | DomEventData::PointerDown(pointer)
        | DomEventData::PointerUp(pointer)
        | DomEventData::PointerCancel(pointer)
        | DomEventData::PointerEnter(pointer)
        | DomEventData::PointerLeave(pointer)
        | DomEventData::PointerOver(pointer)
        | DomEventData::PointerOut(pointer)
        | DomEventData::MouseMove(pointer)
        | DomEventData::MouseDown(pointer)
        | DomEventData::MouseUp(pointer)
        | DomEventData::MouseEnter(pointer)
        | DomEventData::MouseLeave(pointer)
        | DomEventData::MouseOver(pointer)
        | DomEventData::MouseOut(pointer)
        | DomEventData::TouchStart(pointer)
        | DomEventData::TouchMove(pointer)
        | DomEventData::TouchEnd(pointer)
        | DomEventData::TouchCancel(pointer)
        | DomEventData::Click(pointer)
        | DomEventData::AuxClick(pointer)
        | DomEventData::ContextMenu(pointer)
        | DomEventData::DoubleClick(pointer) => {
            add_pointer_fields(&event, pointer, context);
        }

        DomEventData::KeyPress(key) => {
            add_key_fields(&event, key, true, context);
        }
        DomEventData::KeyDown(key) | DomEventData::KeyUp(key) => {
            add_key_fields(&event, key, false, context);
        }

        DomEventData::Wheel(wheel) => {
            let (delta_x, delta_y, delta_mode) = match wheel.delta {
                BlitzWheelDelta::Lines(x, y) => (x, y, 1),
                BlitzWheelDelta::Pixels(x, y) => (x, y, 0),
            };
            define_value(&event, "deltaX", JsValue::from(delta_x), context);
            define_value(&event, "deltaY", JsValue::from(delta_y), context);
            define_value(&event, "deltaZ", JsValue::from(0.0), context);
            define_value(&event, "deltaMode", JsValue::from(delta_mode), context);
            add_modifiers(&event, wheel.mods, context);
        }

        DomEventData::AnimationStart(animation)
        | DomEventData::AnimationIteration(animation)
        | DomEventData::AnimationEnd(animation)
        | DomEventData::AnimationCancel(animation) => {
            let name = js_str(&animation.animation_name);
            define_value(&event, "animationName", name, context);
            let elapsed = JsValue::from(animation.elapsed_time);
            define_value(&event, "elapsedTime", elapsed, context);
            let pseudo = js_str(&animation.pseudo_element);
            define_value(&event, "pseudoElement", pseudo, context);
            set_event_interface(&event, "AnimationEvent", context);
        }

        DomEventData::TransitionRun(transition)
        | DomEventData::TransitionStart(transition)
        | DomEventData::TransitionEnd(transition)
        | DomEventData::TransitionCancel(transition) => {
            let name = js_str(&transition.property_name);
            define_value(&event, "propertyName", name, context);
            let elapsed = JsValue::from(transition.elapsed_time);
            define_value(&event, "elapsedTime", elapsed, context);
            let pseudo = js_str(&transition.pseudo_element);
            define_value(&event, "pseudoElement", pseudo, context);
            set_event_interface(&event, "TransitionEvent", context);
        }

        DomEventData::Copy(clipboard)
        | DomEventData::Cut(clipboard)
        | DomEventData::Paste(clipboard) => {
            if dom_event.is_trusted() {
                define_value(&event, "composed", JsValue::from(true), context);
            }
            let data = DataTransferRef::wrap(clipboard.clipboard_data.clone(), context);
            define_value(&event, "clipboardData", data.into(), context);
            set_event_interface(&event, "ClipboardEvent", context);
        }

        DomEventData::CompositionStart(composition)
        | DomEventData::CompositionUpdate(composition)
        | DomEventData::CompositionEnd(composition) => {
            define_value(&event, "data", js_str(&composition.data), context);
            set_event_interface(&event, "CompositionEvent", context);
        }

        DomEventData::BeforeInput(before_input) => {
            let data = match &before_input.data {
                Some(data) => js_str(data),
                None => JsValue::null(),
            };
            define_value(&event, "data", data, context);
            define_value(
                &event,
                "inputType",
                js_str(before_input.input_type.as_str()),
                context,
            );
            define_value(
                &event,
                "isComposing",
                JsValue::from(before_input.is_composing),
                context,
            );
            define_value(&event, "dataTransfer", JsValue::null(), context);
            define_method(
                &event,
                "getTargetRanges",
                0,
                |_this, _args, context| {
                    Ok(boa_engine::object::builtins::JsArray::new(context)?.into())
                },
                context,
            );
            set_event_interface(&event, "InputEvent", context);
        }

        DomEventData::Input(input) => {
            define_value(&event, "data", js_str(&input.value), context);
            define_value(&event, "inputType", js_str("insertText"), context);
        }

        DomEventData::Submit(submit) => {
            let submitter = match submit.submitter {
                Some(node_id) => super::node_wrapper(ctx, node_id, context).into(),
                None => JsValue::null(),
            };
            define_value(&event, "submitter", submitter, context);
            set_event_interface(&event, "SubmitEvent", context);
        }

        _ => {}
    }

    event
}
