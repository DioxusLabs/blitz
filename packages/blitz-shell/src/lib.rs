#![cfg_attr(docsrs, feature(doc_cfg))]

//! Event loop, windowing and system integration.
//!
//! ## Feature flags
//!  - `default`: Enables the features listed below.
//!  - `winit`: Enables `winit` integration (default event loop, Android activity helpers, X11 drag-and-drop workaround, and WASM canvas sizing fallback). Disable to depend only on `winit-core`.
//!  - `accessibility`: Enables `accesskit` accessibility support.
//!  - `file-dialog`: Enables native file dialogs.
//!  - `tracing`: Enables tracing support.

mod application;
mod convert_events;
mod dnd;
mod event;
mod input;
mod platform_prefs;
mod window;

#[cfg(feature = "accessibility")]
mod accessibility;
#[cfg(feature = "devtools")]
mod devtools;

pub use crate::application::BlitzApplication;
pub use crate::event::{BlitzShellEvent, BlitzShellProxy};
pub use crate::input::ViewInputState;
pub use crate::window::{View, WindowConfig};

#[cfg(all(
    feature = "file-dialog",
    any(
        target_os = "windows",
        target_os = "macos",
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )
))]
use blitz_traits::shell::FileDialogFilter;
use blitz_traits::shell::{CursorGrabError, CursorGrabMode, ShellProvider};
use dpi::{LogicalPosition, LogicalSize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
#[cfg(feature = "winit")]
#[cfg_attr(docsrs, doc(cfg(feature = "winit")))]
pub use winit::event_loop::EventLoop;
use winit_core::cursor::{Cursor, CursorIcon};
use winit_core::error::RequestError;
pub use winit_core::event_loop::{ControlFlow, EventLoopProxy};
pub use winit_core::window::Window;
use winit_core::window::{
    CursorGrabMode as WinitCursorGrabMode, ImeCapabilities, ImeEnableRequest, ImeRequest,
    ImeRequestData,
};

#[derive(Default)]
pub struct Config {
    pub stylesheets: Vec<String>,
    pub base_url: Option<String>,
}

#[cfg(feature = "winit")]
#[cfg_attr(docsrs, doc(cfg(feature = "winit")))]
/// Build an event loop for the application
pub fn create_default_event_loop() -> EventLoop {
    let mut ev_builder = EventLoop::builder();
    #[cfg(target_os = "android")]
    {
        use winit::platform::android::EventLoopBuilderExtAndroid;
        ev_builder.with_android_app(current_android_app());
    }

    let event_loop = ev_builder.build().unwrap();
    event_loop.set_control_flow(ControlFlow::Wait);

    event_loop
}

#[cfg(all(
    target_os = "android",
    any(feature = "winit", feature = "accessibility")
))]
static ANDROID_APP: std::sync::OnceLock<android_activity::AndroidApp> = std::sync::OnceLock::new();

#[cfg(all(
    target_os = "android",
    any(feature = "winit", feature = "accessibility")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        target_os = "android",
        any(feature = "winit", feature = "accessibility")
    )))
)]
/// Set the current [`AndroidApp`](android_activity::AndroidApp).
pub fn set_android_app(app: android_activity::AndroidApp) {
    ANDROID_APP.set(app).unwrap()
}

#[cfg(all(
    target_os = "android",
    any(feature = "winit", feature = "accessibility")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        target_os = "android",
        any(feature = "winit", feature = "accessibility")
    )))
)]
/// Get the current [`AndroidApp`](android_activity::AndroidApp).
/// This will panic if the android activity has not been setup with [`set_android_app`].
pub fn current_android_app() -> android_activity::AndroidApp {
    ANDROID_APP.get().unwrap().clone()
}

const CURSOR_CSS_VISIBLE: u8 = 1 << 0;
const CURSOR_EXPLICIT_VISIBLE: u8 = 1 << 1;
const CURSOR_BOTH_VISIBLE: u8 = CURSOR_CSS_VISIBLE | CURSOR_EXPLICIT_VISIBLE;

pub struct BlitzShellProvider {
    window: Arc<dyn Window>,
    proxy: BlitzShellProxy,
    doc_id: usize,
    /// Two-bit visibility mask (`CURSOR_CSS_VISIBLE | CURSOR_EXPLICIT_VISIBLE`).
    ///
    /// Mutated on the UI thread alongside OS window cursor calls so CSS `cursor` updates and
    /// explicit [`ShellProvider::set_cursor_visible`] requests remain coherent with window state.
    cursor_visibility: AtomicU8,
    /// Tracks whether a non-`None` cursor grab is currently held on `self.window`.
    ///
    /// Mutated on the UI thread in lockstep with `self.window.set_cursor_grab(...)` so focus loss,
    /// document replacement, and window drop release only active grabs.
    cursor_grab_active: AtomicBool,
}
impl BlitzShellProvider {
    pub fn new(window: Arc<dyn Window>, proxy: BlitzShellProxy, doc_id: usize) -> Self {
        Self {
            window,
            proxy,
            doc_id,
            cursor_visibility: AtomicU8::new(CURSOR_BOTH_VISIBLE),
            cursor_grab_active: AtomicBool::new(false),
        }
    }

    pub(crate) fn on_focus_lost(&self) {
        if self.cursor_grab_active.swap(false, Ordering::AcqRel) {
            let _ = self.window.set_cursor_grab(WinitCursorGrabMode::None);
            self.set_cursor_visible(true);
        }
    }
}

impl ShellProvider for BlitzShellProvider {
    fn request_redraw(&self) {
        self.proxy.send_event(BlitzShellEvent::RequestRedraw {
            doc_id: self.doc_id,
        });
    }
    fn set_cursor(&self, icon: Option<CursorIcon>) {
        match icon {
            Some(icon) => {
                let next = self
                    .cursor_visibility
                    .fetch_or(CURSOR_CSS_VISIBLE, Ordering::AcqRel)
                    | CURSOR_CSS_VISIBLE;
                if next == CURSOR_BOTH_VISIBLE {
                    self.window.set_cursor_visible(true);
                }
                self.window.set_cursor(Cursor::Icon(icon));
            }
            None => {
                self.cursor_visibility
                    .fetch_and(!CURSOR_CSS_VISIBLE, Ordering::AcqRel);
                self.window.set_cursor(Cursor::Icon(CursorIcon::Default));
                self.window.set_cursor_visible(false);
            }
        }
    }
    fn set_cursor_visible(&self, visible: bool) {
        let next = if visible {
            self.cursor_visibility
                .fetch_or(CURSOR_EXPLICIT_VISIBLE, Ordering::AcqRel)
                | CURSOR_EXPLICIT_VISIBLE
        } else {
            self.cursor_visibility
                .fetch_and(!CURSOR_EXPLICIT_VISIBLE, Ordering::AcqRel)
                & !CURSOR_EXPLICIT_VISIBLE
        };
        self.window.set_cursor_visible(next == CURSOR_BOTH_VISIBLE);
    }
    fn set_cursor_grab(&self, mode: CursorGrabMode) -> Result<(), CursorGrabError> {
        let winit_mode = match mode {
            CursorGrabMode::None => WinitCursorGrabMode::None,
            CursorGrabMode::Confined => WinitCursorGrabMode::Confined,
            CursorGrabMode::Locked => WinitCursorGrabMode::Locked,
            _ => return Err(CursorGrabError::NotSupported),
        };
        match self.window.set_cursor_grab(winit_mode) {
            Ok(()) => {
                self.cursor_grab_active
                    .store(mode != CursorGrabMode::None, Ordering::Release);
                Ok(())
            }
            Err(RequestError::NotSupported(_)) => Err(CursorGrabError::NotSupported),
            Err(_) => Err(CursorGrabError::Failed),
        }
    }
    fn set_window_title(&self, title: String) {
        self.window.set_title(&title);
    }
    fn set_ime_enabled(&self, is_enabled: bool) {
        if is_enabled {
            let _ = self.window.request_ime_update(ImeRequest::Enable(
                ImeEnableRequest::new(ImeCapabilities::new(), ImeRequestData::default()).unwrap(),
            ));
        } else {
            let _ = self.window.request_ime_update(ImeRequest::Disable);
        }
    }
    fn set_ime_cursor_area(&self, x: f32, y: f32, width: f32, height: f32) {
        let _ = self.window.request_ime_update(ImeRequest::Update(
            ImeRequestData::default().with_cursor_area(
                LogicalPosition::new(x, y).into(),
                LogicalSize::new(width, height).into(),
            ),
        ));
    }

    fn request_window_close(&self) {
        self.proxy.send_event(BlitzShellEvent::CloseWindow {
            window_id: self.window.id(),
        });
    }
    fn set_window_minimized(&self, minimized: bool) {
        self.window.set_minimized(minimized);
    }
    fn set_window_maximized(&self, maximized: bool) {
        self.window.set_maximized(maximized);
    }
    fn is_window_maximized(&self) -> bool {
        self.window.is_maximized()
    }
    fn set_window_decorations(&self, decorations: bool) {
        self.window.set_decorations(decorations);
    }
    fn drag_window(&self) {
        let _ = self.window.drag_window();
    }

    #[cfg(feature = "devtools")]
    fn open_devtools(&self, doc_id: usize) {
        self.proxy
            .send_event(BlitzShellEvent::OpenDevtools { doc_id });
    }

    fn request_clipboard_text(&self) -> Result<(), blitz_traits::shell::ClipboardError> {
        self.proxy
            .send_event(BlitzShellEvent::RequestClipboardText {
                window_id: self.window.id(),
            });
        Ok(())
    }

    fn set_clipboard_text(&self, text: String) -> Result<(), blitz_traits::shell::ClipboardError> {
        self.proxy
            .send_event(BlitzShellEvent::SetClipboardText { text });
        Ok(())
    }

    #[cfg(all(
        feature = "file-dialog",
        any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        )
    ))]
    fn open_file_dialog(
        &self,
        multiple: bool,
        filter: Option<FileDialogFilter>,
    ) -> Vec<std::path::PathBuf> {
        let mut dialog = rfd::FileDialog::new();
        if let Some(FileDialogFilter { name, extensions }) = filter {
            dialog = dialog.add_filter(&name, &extensions);
        }
        let files = if multiple {
            dialog.pick_files()
        } else {
            dialog.pick_file().map(|file| vec![file])
        };
        files.unwrap_or_default()
    }
}
