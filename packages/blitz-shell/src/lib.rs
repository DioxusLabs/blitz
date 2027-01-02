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

use blitz_traits::geometry::BoundingRect;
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
use blitz_traits::shell::{ImePurpose, ShellProvider};
use dpi::{LogicalPosition, LogicalSize};
use std::sync::Arc;
#[cfg(feature = "winit")]
#[cfg_attr(docsrs, doc(cfg(feature = "winit")))]
pub use winit::event_loop::EventLoop;
#[cfg(all(target_os = "android", feature = "android-view"))]
pub use winit_android_view;
#[cfg(all(
    target_os = "android",
    feature = "android-view",
    not(feature = "winit")
))]
pub use winit_android_view::EventLoop;
use winit_core::cursor::{Cursor, CursorIcon};
pub use winit_core::event_loop::{ControlFlow, EventLoopProxy};
pub use winit_core::window::Window;
use winit_core::window::{
    ImeCapabilities, ImeEnableRequest, ImeHint, ImePurpose as WinitImePurpose, ImeRequest,
    ImeRequestData,
};

#[derive(Default)]
pub struct Config {
    pub stylesheets: Vec<String>,
    pub base_url: Option<String>,
}

/// Take the event loop of the Android `View` that the application is being created for.
///
/// The event loop does not block: `run_app` registers the application and returns, and the
/// application is then driven by the view's callbacks on Android's UI thread.
#[cfg(all(
    target_os = "android",
    feature = "android-view",
    not(feature = "winit")
))]
pub fn create_default_event_loop() -> EventLoop {
    let event_loop = EventLoop::current()
        .expect("must be called from within `winit_android_view::EventLoop::with_current`");
    event_loop.set_control_flow(ControlFlow::Wait);
    event_loop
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

pub struct BlitzShellProvider {
    window: Arc<dyn Window>,
    proxy: BlitzShellProxy,
    doc_id: usize,
}
impl BlitzShellProvider {
    pub fn new(window: Arc<dyn Window>, proxy: BlitzShellProxy, doc_id: usize) -> Self {
        Self {
            window,
            proxy,
            doc_id,
        }
    }
}

fn ime_cursor_area_request(area: BoundingRect) -> ImeRequestData {
    let position = LogicalPosition::new(area.x, area.y);
    let size = LogicalSize::new(area.width, area.height);
    ImeRequestData::default().with_cursor_area(position.into(), size.into())
}

fn winit_ime_hint_and_purpose(purpose: ImePurpose) -> (ImeHint, WinitImePurpose) {
    match purpose {
        ImePurpose::MultilineText => (ImeHint::MULTILINE, WinitImePurpose::Normal),
        ImePurpose::Password => (
            ImeHint::HIDDEN_TEXT | ImeHint::SENSITIVE_DATA,
            WinitImePurpose::Password,
        ),
        ImePurpose::Number => (ImeHint::NONE, WinitImePurpose::Number),
        ImePurpose::Phone => (ImeHint::NONE, WinitImePurpose::Phone),
        ImePurpose::Url => (ImeHint::NONE, WinitImePurpose::Url),
        ImePurpose::Email => (ImeHint::NONE, WinitImePurpose::Email),
        _ => (ImeHint::NONE, WinitImePurpose::Normal),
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
                self.window.set_cursor_visible(true);
                self.window.set_cursor(Cursor::Icon(icon));
            }
            None => {
                self.window.set_cursor(Cursor::Icon(CursorIcon::Default));
                self.window.set_cursor_visible(false)
            }
        }
    }
    fn set_window_title(&self, title: String) {
        self.window.set_title(&title);
    }
    fn set_ime_enabled(
        &self,
        is_enabled: bool,
        purpose: ImePurpose,
        cursor_area: Option<BoundingRect>,
    ) {
        if is_enabled {
            let (hint, purpose) = winit_ime_hint_and_purpose(purpose);
            // Winit requires an initial area when enabling with the `cursor_area` capability.
            let request_data = ime_cursor_area_request(cursor_area.unwrap_or_default())
                .with_hint_and_purpose(hint, purpose);
            let _ = self.window.request_ime_update(ImeRequest::Enable(
                ImeEnableRequest::new(
                    ImeCapabilities::new()
                        .with_cursor_area()
                        .with_hint_and_purpose(),
                    request_data,
                )
                .unwrap(),
            ));
        } else {
            let _ = self.window.request_ime_update(ImeRequest::Disable);
        }
    }
    fn set_ime_cursor_area(&self, area: BoundingRect) {
        let _ = self
            .window
            .request_ime_update(ImeRequest::Update(ime_cursor_area_request(area)));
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
