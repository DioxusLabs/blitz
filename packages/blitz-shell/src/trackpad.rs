//! Fill gaps in winit's desktop backends. The Forcepad winit adapter uses
//! winit 0.30's typed proxy, so use its native sources with our own proxy.

use crate::{BlitzShellEvent, BlitzShellProxy};
use forcepad::Phase;
use std::sync::Arc;
use winit_core::event::{TouchPhase, WindowEvent};
use winit_core::window::Window;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Trackpad;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
pub(crate) use x11::Trackpad;

pub(crate) fn attach(window: &Arc<dyn Window>, proxy: &BlitzShellProxy) -> Option<Trackpad> {
    let window_id = window.id();
    let sender = proxy.clone();
    let emit = move |event| {
        sender.send_event(BlitzShellEvent::Trackpad {
            window_id,
            event: Box::new(event),
        });
    };
    #[cfg(windows)]
    let result = Trackpad::attach(window.clone(), emit, proxy.clone());
    #[cfg(target_os = "linux")]
    let result = {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let id = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(handle) => handle.window as u32,
            RawWindowHandle::Xcb(handle) => handle.window.get(),
            // Wayland already delivers pinch, pan and rotation through winit.
            _ => return None,
        };
        Trackpad::attach(id, emit)
    };
    #[cfg(feature = "tracing")]
    if let Err(error) = &result {
        tracing::debug!("Using winit input without native trackpad gestures: {error}");
    }
    result.ok()
}

fn phase(phase: Phase) -> TouchPhase {
    match phase {
        Phase::Began => TouchPhase::Started,
        Phase::Changed | Phase::Discrete => TouchPhase::Moved,
        Phase::Ended => TouchPhase::Ended,
        Phase::Cancelled => TouchPhase::Cancelled,
    }
}

fn pinch(scale: f64, phase: TouchPhase) -> WindowEvent {
    WindowEvent::PinchGesture {
        device_id: None,
        delta: scale - 1.0,
        phase,
    }
}
