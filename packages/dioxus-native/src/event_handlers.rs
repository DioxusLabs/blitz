use slotmap::{DefaultKey, Key, KeyData, SlotMap};
use std::cell::RefCell;
use std::rc::Rc;
use winit_core::{
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::ActiveEventLoop,
    window::WindowId,
};

/// The unique identifier of a window event handler. This can be used to later remove the handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WinitEventHandlerId(pub(crate) u64);

impl WinitEventHandlerId {
    /// Unregister this event handler from the window
    pub fn remove(&self) {
        let handlers: Rc<WindowEventHandlers> = dioxus_vdom::consume_context();
        handlers.remove(*self);
    }
}

/// The unique identifier of a device event handler. This can be used to later remove the handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceEventHandlerId(pub(crate) u64);

impl DeviceEventHandlerId {
    /// Unregister this device event handler from the application.
    pub fn remove(&self) {
        if let Some(handlers) = dioxus_vdom::try_consume_context::<Rc<DeviceEventHandlers>>() {
            handlers.remove(*self);
        }
    }
}

struct WinitWindowEventHandlerInner {
    window_id: WindowId,

    #[allow(clippy::type_complexity)]
    handler: Box<dyn FnMut(&WindowEvent, &dyn ActiveEventLoop) + 'static>,
}

#[derive(Default)]
pub(crate) struct WindowEventHandlers {
    handlers: RefCell<SlotMap<DefaultKey, WinitWindowEventHandlerInner>>,
}

impl WindowEventHandlers {
    pub(crate) fn add(
        &self,
        window_id: WindowId,
        handler: impl FnMut(&WindowEvent, &dyn ActiveEventLoop) + 'static,
    ) -> WinitEventHandlerId {
        let key = self
            .handlers
            .borrow_mut()
            .insert(WinitWindowEventHandlerInner {
                window_id,
                handler: Box::new(handler),
            });
        WinitEventHandlerId(key.data().as_ffi())
    }

    pub(crate) fn remove(&self, id: WinitEventHandlerId) {
        let key = DefaultKey::from(KeyData::from_ffi(id.0));
        self.handlers.borrow_mut().remove(key);
    }

    pub fn apply_event(
        &self,
        window_id: WindowId,
        event: &WindowEvent,
        target: &dyn ActiveEventLoop,
    ) {
        for (_, handler) in self.handlers.borrow_mut().iter_mut() {
            if handler.window_id != window_id {
                continue;
            }
            (handler.handler)(event, target)
        }
    }
}

#[allow(clippy::type_complexity)]
type DeviceEventHandlerFn =
    Rc<RefCell<Box<dyn FnMut(Option<DeviceId>, &DeviceEvent, &dyn ActiveEventLoop) + 'static>>>;

#[derive(Default)]
pub(crate) struct DeviceEventHandlers {
    handlers: RefCell<SlotMap<DefaultKey, DeviceEventHandlerFn>>,
}

impl DeviceEventHandlers {
    pub(crate) fn add(
        &self,
        handler: impl FnMut(Option<DeviceId>, &DeviceEvent, &dyn ActiveEventLoop) + 'static,
    ) -> DeviceEventHandlerId {
        let key = self
            .handlers
            .borrow_mut()
            .insert(Rc::new(RefCell::new(Box::new(handler))));
        DeviceEventHandlerId(key.data().as_ffi())
    }

    pub(crate) fn remove(&self, id: DeviceEventHandlerId) {
        let key = DefaultKey::from(KeyData::from_ffi(id.0));
        self.handlers.borrow_mut().remove(key);
    }

    pub fn apply_event(
        &self,
        device_id: Option<DeviceId>,
        event: &DeviceEvent,
        target: &dyn ActiveEventLoop,
    ) -> bool {
        let snapshot: Vec<(DefaultKey, DeviceEventHandlerFn)> = self
            .handlers
            .borrow()
            .iter()
            .map(|(key, handler)| (key, Rc::clone(handler)))
            .collect();

        let mut invoked = false;
        for (key, handler) in snapshot {
            if !self.handlers.borrow().contains_key(key) {
                continue;
            }
            if let Ok(mut f) = handler.try_borrow_mut() {
                (f)(device_id, event, target);
                invoked = true;
            }
        }
        invoked
    }
}
