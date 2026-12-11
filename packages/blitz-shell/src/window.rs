use crate::BlitzShellProvider;
use crate::convert_events::{
    PointerIds, button_source_to_blitz, color_scheme_to_theme, pointer_kind_to_blitz,
    pointer_source_to_blitz, pointer_source_to_blitz_details, theme_to_color_scheme,
    winit_ime_to_blitz, winit_key_event_to_blitz, winit_modifiers_to_kbt_modifiers,
};
use crate::dnd::IncomingDrag;
use crate::event::{BlitzShellEvent, BlitzShellProxy, create_waker};
use anyrender::WindowRenderer;
use blitz_dom::Document;
use blitz_paint::paint_scene;
use blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, BlitzWheelEvent, BlitzWheelPhase,
    BlitzWheelSource, MouseEventButton, MouseEventButtons, PointerCoords, PointerDetails, UiEvent,
    UiEventData,
};
use blitz_traits::shell::Viewport;
use blitz_traits::time::Timestamp;
use dpi::{LogicalPosition, PhysicalInsets, PhysicalPosition, PhysicalSize};
use winit_core::keyboard::PhysicalKey;

use atomic_refcell::AtomicRefCell;
use std::any::Any;
use std::sync::Arc;
use std::task::Waker;
use web_time::Instant;
use winit_core::event::{ButtonSource, ElementState, MouseButton, PointerKind};
use winit_core::event_loop::{ActiveEventLoop, DndAction};
use winit_core::window::{Theme, WindowAttributes, WindowId};
use winit_core::{event::Modifiers, event::WindowEvent, keyboard::KeyCode, window::Window};

#[cfg(feature = "accessibility")]
use crate::accessibility::AccessibilityState;

// Ignore safe_area_insets on macOS because we don't want to avoid
// drawing in the titlebar.
#[cfg(target_os = "macos")]
fn get_safe_area_insets(_window: &dyn Window) -> PhysicalInsets<u32> {
    Default::default()
}
#[cfg(not(target_os = "macos"))]
fn get_safe_area_insets(window: &dyn Window) -> PhysicalInsets<u32> {
    window.safe_area()
}

fn content_size(size: PhysicalSize<u32>, insets: PhysicalInsets<u32>) -> (u32, u32) {
    (
        size.width
            .saturating_sub(insets.left)
            .saturating_sub(insets.right),
        size.height
            .saturating_sub(insets.top)
            .saturating_sub(insets.bottom),
    )
}

pub struct WindowConfig<Rend: WindowRenderer> {
    doc: Box<dyn Document>,
    pub(crate) attributes: WindowAttributes,
    renderer: Rend,
}

impl<Rend: WindowRenderer> WindowConfig<Rend> {
    pub fn new(doc: Box<dyn Document>, renderer: Rend) -> Self {
        Self::with_attributes(doc, renderer, WindowAttributes::default())
    }

    pub fn with_attributes(
        doc: Box<dyn Document>,
        renderer: Rend,
        attributes: WindowAttributes,
    ) -> Self {
        WindowConfig {
            doc,
            attributes,
            renderer,
        }
    }
}

pub struct View<Rend: WindowRenderer> {
    pub doc: Box<dyn Document>,

    pub renderer: Rend,
    pub waker: Option<Waker>,

    pub proxy: BlitzShellProxy,
    pub window: Arc<dyn Window>,

    /// The state of the keyboard modifiers (ctrl, shift, etc). Winit/Tao don't track these for us so we
    /// need to store them in order to have access to them when processing keypress events
    pub theme_override: Option<Theme>,
    pub keyboard_modifiers: Modifiers,
    /// The mouse buttons that are currently pressed. Touch and pen contacts are tracked
    /// separately, in [`Self::active_events`].
    pub buttons: MouseEventButtons,
    /// The drag from another application that is over the window (if any)
    incoming_drag: Option<IncomingDrag>,
    pub pointer_pos: PhysicalPosition<f64>,
    /// The non-mouse pointers (touch/pen) that are currently pressed, in the
    /// order they were pressed.
    ///
    /// This serves two purposes:
    /// - Multi-touch: it is cloned (cheaply, via [`Arc`]) into every dispatched
    ///   [`BlitzPointerEvent`] so that touch events can report all concurrent
    ///   touches via their `touches` list.
    /// - Cancellation detection: winit signals a cancelled touch with a
    ///   [`WindowEvent::PointerLeft`] that is *not* preceded by a
    ///   [`WindowEvent::PointerButton`] with [`ElementState::Released`]. If a
    ///   pointer is still in this list when it leaves, it was cancelled.
    ///
    /// The events stored here always have an empty `active_pointers` list to
    /// avoid a reference cycle.
    pub active_events: Arc<AtomicRefCell<Vec<BlitzPointerEvent>>>,
    pointer_ids: PointerIds,
    /// The origin of the clock which drives the document's frame times and input timestamps
    clock_origin: Instant,
    pub is_visible: bool,
    pub safe_area_insets: PhysicalInsets<u32>,

    #[cfg(target_arch = "wasm32")]
    pending_resize: Option<PhysicalSize<u32>>,
    #[cfg(target_arch = "wasm32")]
    last_resize_at: Option<web_time::Instant>,
    /// True iff a setTimeout has been scheduled and not yet observed by
    /// `apply_pending_resize_if_settled`. Prevents the timer storm that would
    /// otherwise allocate a fresh `Closure` per resize event during a drag.
    #[cfg(target_arch = "wasm32")]
    resize_timer_scheduled: bool,

    #[cfg(feature = "accessibility")]
    /// Accessibility adapter for `accesskit`.
    pub accessibility: AccessibilityState,

    // Calling request_redraw within a WindowEvent doesn't work on iOS. So on iOS we track the state
    // with a boolean and call request_redraw in about_to_wait
    //
    // See https://github.com/rust-windowing/winit/issues/3406
    #[cfg(target_os = "ios")]
    pub ios_request_redraw: std::cell::Cell<bool>,

    /// When the document next needs a redraw without further input (see `needs_wakeup_at`)
    pub(crate) wakeup_deadline: Option<Instant>,
}

impl<Rend: WindowRenderer> Drop for View<Rend> {
    fn drop(&mut self) {
        // Release the renderer's window surface before the window is dropped.
        // The renderer may be shared (e.g. provided as a context to user code),
        // in which case it can outlive the `View`. A GPU surface must not
        // outlive the window/display it is attached to: dropping it after the
        // event loop has shut down segfaults on Wayland.
        self.renderer.suspend();
    }
}

impl<Rend: WindowRenderer> View<Rend> {
    pub fn init(
        config: WindowConfig<Rend>,
        event_loop: &dyn ActiveEventLoop,
        proxy: &BlitzShellProxy,
    ) -> Self {
        // We create window as invisble and then later make window visible
        // after AccessKit has initialised to avoid AccessKit panics
        let is_visible = config.attributes.visible;
        // Capture the requested surface size before consuming `attributes`, so we can
        // seed the viewport on platforms (winit-web) that report `surface_size() == 0×0`
        // until a layout pass fires.
        let requested_surface_size = config.attributes.surface_size;
        let attrs = config.attributes.with_visible(false);

        let winit_window: Arc<dyn Window> = Arc::from(event_loop.create_window(attrs).unwrap());
        #[cfg(feature = "accessibility")]
        let accessibility = AccessibilityState::new(&*winit_window, proxy.clone());

        if is_visible {
            winit_window.set_visible(true);
        }

        // Create viewport
        let scale = winit_window.scale_factor() as f32;
        let mut size = winit_window.surface_size();
        if (size.width == 0 || size.height == 0)
            && let Some(requested) = requested_surface_size
        {
            size = requested.to_physical(scale as f64);
        }
        // On wasm, when the embedder didn't call `with_surface_size`, winit-web's
        // initial `surface_size()` is 0×0 — its ResizeObserver hasn't fired yet.
        // Resuming the renderer at 0×0 trips a wgpu swapchain-size-0 error, so
        // seed from the canvas element's CSS layout box (host-stylesheet result).
        #[cfg(all(target_arch = "wasm32", feature = "winit"))]
        if size.width == 0 || size.height == 0 {
            use winit::platform::web::WindowExtWeb;
            if let Some(canvas) = winit_window.canvas() {
                let css_w = canvas.offset_width().max(0) as u32;
                let css_h = canvas.offset_height().max(0) as u32;
                if css_w > 0 && css_h > 0 {
                    size = dpi::LogicalSize::new(css_w, css_h).to_physical(scale as f64);
                }
            }
        }
        let safe_area_insets = get_safe_area_insets(&*winit_window);
        let theme = winit_window.theme().unwrap_or(Theme::Light);
        let color_scheme = theme_to_color_scheme(theme);
        let (viewport_width, viewport_height) = content_size(size, safe_area_insets);
        let viewport = Viewport::new(viewport_width, viewport_height, scale, color_scheme);

        // Create shell provider
        let shell_provider =
            BlitzShellProvider::new(winit_window.clone(), proxy.clone(), config.doc.id());

        let mut doc = config.doc;
        let mut inner = doc.inner_mut();
        inner.set_viewport(viewport);
        inner.set_shell_provider(Arc::new(shell_provider));

        // If the document title is set prior to the window being created then it will
        // have been sent to a dummy ShellProvider and won't get picked up.
        // So we look for it here and set it if present.
        let title = inner.find_title_node().map(|node| node.text_content());
        if let Some(title) = title {
            winit_window.set_title(&title);
        }

        drop(inner);

        Self {
            renderer: config.renderer,
            waker: None,
            clock_origin: Instant::now(),
            keyboard_modifiers: Default::default(),
            incoming_drag: None,
            proxy: proxy.clone(),
            window: winit_window.clone(),
            doc,
            theme_override: None,
            buttons: MouseEventButtons::None,
            active_events: Arc::new(AtomicRefCell::new(Vec::new())),
            pointer_ids: PointerIds::default(),
            safe_area_insets,
            #[cfg(target_arch = "wasm32")]
            pending_resize: None,
            #[cfg(target_arch = "wasm32")]
            last_resize_at: None,
            #[cfg(target_arch = "wasm32")]
            resize_timer_scheduled: false,
            pointer_pos: Default::default(),
            is_visible: winit_window.is_visible().unwrap_or(true),
            #[cfg(feature = "accessibility")]
            accessibility,

            #[cfg(target_os = "ios")]
            ios_request_redraw: std::cell::Cell::new(false),

            wakeup_deadline: None,
        }
    }

    pub fn replace_document(&mut self, new_doc: Box<dyn Document>, retain_scroll_position: bool) {
        let inner = self.doc.inner();
        let scroll = inner.viewport_scroll();
        let viewport = inner.viewport().clone();
        let shell_provider = inner.shell_provider.clone();
        drop(inner);

        self.doc = new_doc;

        let now = self.now();
        let mut inner = self.doc.inner_mut();
        inner.rebase_clock(now);
        inner.set_viewport(viewport);
        inner.set_shell_provider(shell_provider);
        drop(inner);

        self.poll();
        self.request_redraw();

        if retain_scroll_position {
            self.doc.inner_mut().set_viewport_scroll(scroll);
        }
    }

    pub fn theme_override(&self) -> Option<Theme> {
        self.theme_override
    }

    pub fn current_theme(&self) -> Theme {
        color_scheme_to_theme(self.doc.inner().viewport().color_scheme)
    }

    pub fn set_theme_override(&mut self, theme: Option<Theme>) {
        self.theme_override = theme;
        let theme = theme.or(self.window.theme()).unwrap_or(Theme::Light);
        self.with_viewport(|v| v.color_scheme = theme_to_color_scheme(theme));
    }

    pub fn downcast_doc_mut<T: 'static>(&mut self) -> &mut T {
        (&mut *self.doc as &mut dyn Any)
            .downcast_mut::<T>()
            .unwrap()
    }

    /// The current time on the clock which drives the document's frame times
    pub fn now(&self) -> Timestamp {
        Timestamp::from_duration(self.clock_origin.elapsed())
    }

    /// Schedule the next redraw the document needs without further input (see
    /// [`needs_wakeup_at`](blitz_dom::BaseDocument::needs_wakeup_at))
    fn update_wakeup_deadline(&mut self) {
        self.wakeup_deadline = self
            .doc
            .inner()
            .needs_wakeup_at()
            .map(|at| self.clock_origin + at.since_origin());
    }
}

impl<Rend: WindowRenderer> View<Rend> {
    /// Start resuming the renderer. Dispatches [`BlitzShellEvent::ResumeReady`]
    /// when initialization completes — synchronously on native, asynchronously
    /// on wasm32. The embedder must call [`complete_resume`](Self::complete_resume)
    /// in response. Renderers that are polled instead (see
    /// [`WindowRenderer::is_pending`]) are completed from [`redraw`](Self::redraw).
    pub fn resume(&mut self) {
        let window_id = self.window_id();
        let now = self.now();

        let (width, height) = {
            let mut inner = self.doc.inner_mut();
            inner.resolve_frame(now);
            inner.viewport().window_size
        };

        // The render surface covers the entire window, including the safe area
        let insets = self.safe_area_insets;
        let width = width + insets.left + insets.right;
        let height = height + insets.top + insets.bottom;

        let proxy = self.proxy.clone();
        self.renderer
            .resume(Arc::new(self.window.clone()), width, height, move || {
                proxy.send_event(BlitzShellEvent::ResumeReady { window_id });
            });

        // Polled renderers finish their setup in `complete_resume`, which `redraw` calls.
        if self.renderer.is_pending() {
            self.window.request_redraw();
        }
    }

    /// Finalize a previously-started resume. Should be called in response to a
    /// [`BlitzShellEvent::ResumeReady`] event. Paints the first frame and
    /// installs the doc poll waker. Returns `true` if the renderer is now active.
    pub fn complete_resume(&mut self) -> bool {
        if !self.renderer.complete_resume() {
            return false;
        }

        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.refresh_safe_area();

        let window_id = self.window_id();

        // Resync the renderer to the current viewport. Resize/scale events that
        // arrived while the renderer was Pending were no-ops on the renderer
        // (its `set_size` only matches Active), so the surface created during
        // resume could be at a stale size by the time we get here.
        self.waker = Some(create_waker(&self.proxy, window_id));
        let now = self.now();
        self.doc.resolve_and_settle(now, self.waker.as_ref());
        self.update_wakeup_deadline();
        let mut inner = self.doc.inner_mut();
        let (width, height) = inner.viewport().window_size;
        let scale = inner.viewport().scale_f64();
        let insets = self.safe_area_insets;

        #[cfg(feature = "custom-widget")]
        inner.can_create_surfaces(&mut self.renderer as _);

        // The render surface covers the entire window, including the safe area
        self.renderer.set_size(
            width + insets.left + insets.right,
            height + insets.top + insets.bottom,
        );

        self.renderer.render(|scene| {
            paint_scene(
                scene,
                &mut inner,
                scale,
                width,
                height,
                insets.left,
                insets.top,
            )
        });

        true
    }

    pub fn suspend(&mut self) {
        self.waker = None;
        self.renderer.suspend();

        #[cfg(feature = "custom-widget")]
        self.doc.inner_mut().destroy_surfaces();
    }

    pub fn poll(&mut self) -> bool {
        if let Some(waker) = &self.waker {
            let cx = std::task::Context::from_waker(waker);
            if self.doc.poll(Some(cx)) {
                self.request_redraw();
                return true;
            }
        }

        false
    }

    pub fn request_redraw(&self) {
        if self.renderer.is_active() {
            self.window.request_redraw();
            #[cfg(target_os = "ios")]
            self.ios_request_redraw.set(true);
        }
    }

    pub fn redraw(&mut self) {
        #[cfg(target_os = "ios")]
        self.ios_request_redraw.set(false);

        if self.renderer.is_pending() {
            if !self.complete_resume() {
                self.window.request_redraw();
            }
            return;
        }

        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.refresh_safe_area();

        let now = self.now();
        let is_visible = self.is_visible;

        self.doc.resolve_and_settle(now, self.waker.as_ref());
        self.update_wakeup_deadline();

        let mut inner = self.doc.inner_mut();

        // Unregister resources (e.g. textures) from dropped custom widget nodes
        #[cfg(feature = "custom-widget")]
        for id in inner.take_pending_resource_deallocations() {
            self.renderer.unregister_resource(id);
        }

        let (width, height) = inner.viewport().window_size;
        let scale = inner.viewport().scale_f64();
        let is_animating = inner.is_animating();
        let is_blocked = inner.has_pending_critical_resources();
        let insets = self.safe_area_insets;

        // Push the accessibility tree after resolve so that it reflects the current
        // DOM, styles, layout and focus.
        if !is_blocked && inner.has_changes() {
            #[cfg(feature = "accessibility")]
            self.accessibility.update_tree(&inner);
            inner.clear_changes();
        }

        if !is_blocked && is_visible {
            self.renderer.render(|scene| {
                paint_scene(
                    scene,
                    &mut inner,
                    scale,
                    width,
                    height,
                    insets.left,
                    insets.top,
                )
            });
        }

        drop(inner);

        if !is_blocked && is_visible && is_animating {
            self.request_redraw();
        }
    }

    pub fn pointer_coords(&self, position: PhysicalPosition<f64>) -> PointerCoords {
        let inner = self.doc.inner();
        let scale = inner.viewport().scale_f64();
        let LogicalPosition::<f32> {
            x: screen_x,
            y: screen_y,
        } = position.to_logical(scale);
        let viewport_scroll_offset = inner.viewport_scroll();
        let client_x = screen_x - (self.safe_area_insets.left as f64 / scale) as f32;
        let client_y = screen_y - (self.safe_area_insets.top as f64 / scale) as f32;
        let page_x = client_x + viewport_scroll_offset.x as f32;
        let page_y = client_y + viewport_scroll_offset.y as f32;

        PointerCoords {
            screen_x,
            screen_y,
            client_x,
            client_y,
            page_x,
            page_y,
        }
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    /// Store `event` as an active pointer, replacing any existing entry with the
    /// same id. The stored event has an empty `active_pointers` list to avoid a
    /// reference cycle.
    fn set_active_pointer(&self, event: &BlitzPointerEvent) {
        let mut stored = event.clone();
        stored.active_pointers = Default::default();

        let mut active = self.active_events.borrow_mut();
        if let Some(existing) = active.iter_mut().find(|e| e.id == stored.id) {
            *existing = stored;
        } else {
            active.push(stored);
        }
    }

    /// Update the stored position/state of an already-active pointer. Does
    /// nothing if the pointer is not currently active (e.g. a hovering pen).
    fn update_active_pointer(&self, event: &BlitzPointerEvent) {
        let mut active = self.active_events.borrow_mut();
        if let Some(existing) = active.iter_mut().find(|e| e.id == event.id) {
            let mut stored = event.clone();
            stored.active_pointers = Default::default();
            *existing = stored;
        }
    }

    /// The buttons held by pointer `id`: the pressed mouse buttons for the mouse, and the main
    /// button for a touch or pen contact that is down.
    fn pointer_buttons(&self, id: BlitzPointerId) -> MouseEventButtons {
        pointer_buttons(self.buttons, id, &self.active_events.borrow())
    }

    /// Remove an active pointer by id. Returns `true` if it was present.
    fn remove_active_pointer(&self, id: BlitzPointerId) -> bool {
        let mut active = self.active_events.borrow_mut();
        let len_before = active.len();
        active.retain(|e| e.id != id);
        active.len() != len_before
    }

    #[inline]
    pub fn with_viewport(&mut self, cb: impl FnOnce(&mut Viewport)) {
        let mut inner = self.doc.inner_mut();
        let mut viewport = inner.viewport_mut();
        cb(&mut viewport);
        let (width, height) = viewport.window_size;
        drop(viewport);
        drop(inner);
        if width > 0 && height > 0 {
            let insets = self.safe_area_insets;
            self.renderer.set_size(
                width + insets.left + insets.right,
                height + insets.top + insets.bottom,
            );
            self.request_redraw();
        }
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    fn refresh_safe_area(&mut self) {
        // Winit can request a redraw for a safe-area change without resizing the surface.
        let insets = get_safe_area_insets(&*self.window);
        if insets != self.safe_area_insets {
            self.safe_area_insets = insets;
            let size = self.window.surface_size();
            self.doc.inner_mut().viewport_mut().window_size = content_size(size, insets);
        }
    }

    #[cfg(feature = "accessibility")]
    pub fn build_accessibility_tree(&mut self) {
        let inner = self.doc.inner();
        self.accessibility.update_tree(&inner);
    }

    #[cfg(target_arch = "wasm32")]
    const RESIZE_DEBOUNCE_MS: u32 = 100;

    #[cfg(target_arch = "wasm32")]
    fn schedule_resize_settle_check(&mut self, delay_ms: u32) {
        use wasm_bindgen::JsCast;
        use wasm_bindgen::closure::Closure;

        let proxy = self.proxy.clone();
        let window_id = self.window_id();
        let cb = Closure::once_into_js(move || {
            proxy.send_event(BlitzShellEvent::ResizeSettleCheck { window_id });
        });
        if let Some(win) = web_sys::window() {
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.unchecked_ref(),
                delay_ms as i32,
            );
            self.resize_timer_scheduled = true;
        }
    }

    /// Applies the pending resize iff motion has been quiet for the debounce
    /// window; otherwise re-arms the timer for the remaining time. Called
    /// when a previously scheduled timer fires.
    #[cfg(target_arch = "wasm32")]
    pub fn apply_pending_resize_if_settled(&mut self) {
        self.resize_timer_scheduled = false;
        let Some(last) = self.last_resize_at else {
            return;
        };
        let debounce = std::time::Duration::from_millis(Self::RESIZE_DEBOUNCE_MS as u64);
        let elapsed = web_time::Instant::now().saturating_duration_since(last);
        if elapsed < debounce {
            // Motion ongoing — wait out the rest of the window before re-checking.
            let remaining_ms = (debounce - elapsed).as_millis() as u32;
            self.schedule_resize_settle_check(remaining_ms);
            return;
        }
        let Some(size) = self.pending_resize.take() else {
            return;
        };
        self.last_resize_at = None;

        let insets = self.safe_area_insets;
        self.with_viewport(|v| v.window_size = content_size(size, insets));
        self.request_redraw();
    }

    #[cfg(target_os = "macos")]
    pub fn handle_apple_standard_keybinding(&mut self, command: &str) {
        use blitz_traits::SmolStr;
        let event = UiEvent::new(
            UiEventData::AppleStandardKeybinding(SmolStr::new(command)),
            self.now(),
        );
        self.doc.handle_ui_event(event);
    }

    /// Tell the drag that is over the window that it has moved
    fn handle_drag_position(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        position: PhysicalPosition<f64>,
        proposed_action: Option<DndAction>,
        timestamp: Timestamp,
    ) {
        let coords = self.pointer_coords(position);
        let mods = winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state());
        if let Some(drag) = &mut self.incoming_drag {
            drag.moved(
                event_loop,
                &mut *self.doc,
                coords,
                mods,
                proposed_action,
                timestamp,
            );
        }
    }

    pub fn handle_winit_event(&mut self, event_loop: &dyn ActiveEventLoop, event: WindowEvent) {
        // Update accessibility focus and window size state in response to a Winit WindowEvent
        #[cfg(feature = "accessibility")]
        self.accessibility
            .process_window_event(&*self.window, &event);

        // winit doesn't report when an event happened, so stamp it with the time it
        // was received.
        let now = self.now();

        match event {
            WindowEvent::Destroyed => {}
            WindowEvent::ActivationTokenDone { .. } => {},
            WindowEvent::CloseRequested => {
                // Currently handled at the level above in application.rs
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
            }
            WindowEvent::Moved(_) => {}
            WindowEvent::Occluded(is_occluded) => {
                self.is_visible = !is_occluded;
                if self.is_visible {
                    self.request_redraw();
                }
            },
            WindowEvent::SurfaceResized(physical_size) => {
                self.safe_area_insets = get_safe_area_insets(&*self.window);
                // On WASM, defer the apply: wgpu's surface.configure clears the canvas,
                // so running it every frame flickers during a drag. The browser stretches
                // the stale backing store until the debounce timer settles.
                #[cfg(target_arch = "wasm32")]
                {
                    self.pending_resize = Some(physical_size);
                    self.last_resize_at = Some(web_time::Instant::now());
                    if !self.resize_timer_scheduled {
                        self.schedule_resize_settle_check(Self::RESIZE_DEBOUNCE_MS);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let insets = self.safe_area_insets;
                    self.with_viewport(|v| v.window_size = content_size(physical_size, insets));
                    self.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.with_viewport(|v| v.set_hidpi_scale(scale_factor as f32));
                self.request_redraw();
            }
            WindowEvent::ThemeChanged(theme) => {
                let color_scheme = theme_to_color_scheme(self.theme_override.unwrap_or(theme));
                let mut inner = self.doc.inner_mut();
                inner.viewport_mut().color_scheme = color_scheme;
            }
            WindowEvent::Ime(ime_event) => {
                self.doc.handle_ui_event(UiEvent::new(UiEventData::Ime(winit_ime_to_blitz(ime_event)), now));
                self.request_redraw();
            },
            WindowEvent::ModifiersChanged(new_state) => {
                // Store new keyboard modifier (ctrl, shift, etc) state for later use
                self.keyboard_modifiers = new_state;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key_code) = event.physical_key && event.state.is_pressed() {
                        let ctrl = self.keyboard_modifiers.state().control_key();
                        let meta = self.keyboard_modifiers.state().meta_key();
                        let alt = self.keyboard_modifiers.state().alt_key();

                        // Ctrl/Super keyboard shortcuts
                        if ctrl | meta {
                            match key_code {
                                KeyCode::Equal => {
                                    self.doc.inner_mut().viewport_mut().zoom_by(0.1);
                                },
                                KeyCode::Minus => {
                                    self.doc.inner_mut().viewport_mut().zoom_by(-0.1);
                                },
                                KeyCode::Digit0 => {
                                    self.doc.inner_mut().viewport_mut().set_zoom(1.0);
                                }
                                _ => {}
                            };
                        }

                        // Alt keyboard shortcuts
                        if alt {
                            match key_code {
                                KeyCode::KeyD => {
                                    let mut inner = self.doc.inner_mut();
                                    inner.devtools_mut().toggle_show_layout();
                                    drop(inner);
                                    self.request_redraw();
                                }
                                KeyCode::KeyH => {
                                    let mut inner = self.doc.inner_mut();
                                    inner.devtools_mut().toggle_highlight_hover();
                                    drop(inner);
                                    self.request_redraw();
                                }
                                KeyCode::KeyT => self.doc.inner_mut().print_taffy_tree(),
                                _ => {}
                            };
                        }

                }

                // Unmodified keypresses
                let key_event_data = winit_key_event_to_blitz(&event, self.keyboard_modifiers.state());
                let event = if event.state.is_pressed() {
                    UiEventData::KeyDown(key_event_data)
                } else {
                    UiEventData::KeyUp(key_event_data)
                };
                let event = UiEvent::new(event, now);

                self.doc.handle_ui_event(event);
            }
            WindowEvent::PointerEntered { /*device_id*/.. } => {}
            WindowEvent::PointerLeft { position, primary, kind, .. } => {
                let id = pointer_kind_to_blitz(&kind, &mut self.pointer_ids);

                // A `PointerLeft` for a non-mouse pointer that is still pressed
                // (i.e. we never saw a `PointerButton` with `Released` for it)
                // means the system cancelled tracking of this touch/pen. Emit a
                // pointercancel in that case. A mouse simply leaving the window,
                // or a touch that was already released, is not a cancellation.
                // Remove from the active list first so the cancelled pointer is
                // excluded from this event's `touches`. `remove_active_pointer`
                // reports whether the pointer was actually active.
                if !id.is_mouse() && self.remove_active_pointer(id) {
                    let position = position.unwrap_or(self.pointer_pos);
                    self.pointer_pos = position;

                    let event = BlitzPointerEvent {
                        id,
                        is_primary: primary,
                        coords: self.pointer_coords(position),
                        button: MouseEventButton::Main,
                        // The pointer is no longer pressed.
                        buttons: MouseEventButtons::None,
                        mods: winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),
                        details: PointerDetails::default(),
                        element: Default::default(),
                        active_pointers: Arc::clone(&self.active_events),
                    };

                    self.doc.handle_ui_event(UiEvent::new(UiEventData::PointerCancel(event), now));
                }

                // The pointer left the window: end hover
                let position = position.unwrap_or(self.pointer_pos);
                let event = BlitzPointerEvent {
                    id,
                    is_primary: primary,
                    coords: self.pointer_coords(position),
                    button: Default::default(),
                    buttons: self.pointer_buttons(id),
                    mods: winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),
                    details: PointerDetails::default(),
                    element: Default::default(),
                    active_pointers: Arc::clone(&self.active_events),
                };

                self.doc.handle_ui_event(UiEvent::new(UiEventData::PointerLeave(event), now));
                if let PointerKind::Touch(finger_id) = kind {
                    self.pointer_ids.remove(finger_id);
                }
                self.request_redraw();
            }
            WindowEvent::PointerMoved { position, source, primary, .. } => {
                self.pointer_pos = position;
                let id = pointer_source_to_blitz(&source, &mut self.pointer_ids);
                let event = BlitzPointerEvent {
                    id,
                    is_primary: primary,
                    coords: self.pointer_coords(position),
                    button: Default::default(),
                    buttons: self.pointer_buttons(id),
                    mods: winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),
                    details: pointer_source_to_blitz_details(&source),
                    element: Default::default(),
                    active_pointers: Arc::clone(&self.active_events),
                };
                // Keep multi-touch positions current (no-op for non-active pointers).
                if !id.is_mouse() {
                    self.update_active_pointer(&event);
                }
                self.doc.handle_ui_event(UiEvent::new(UiEventData::PointerMove(event), now));
            }
            WindowEvent::PointerButton { button, state, primary, position, .. } => {
                let id = button_source_to_blitz(&button, &mut self.pointer_ids);
                let coords = self.pointer_coords(position);
                self.pointer_pos = position;
                let button = match &button {
                    ButtonSource::Mouse(mouse_button) => match mouse_button {
                        MouseButton::Left => MouseEventButton::Main,
                        MouseButton::Right => MouseEventButton::Secondary,
                        MouseButton::Middle => MouseEventButton::Auxiliary,
                        // TODO: handle other button types
                        _ => MouseEventButton::Auxiliary,
                    }
                    _ => MouseEventButton::Main,
                };

                // A touch or pen contact holds only its own (main) button, whatever other
                // pointers are doing.
                let buttons = if id == BlitzPointerId::Mouse {
                    self.buttons = apply_button_state(self.buttons, button, state);
                    self.buttons
                } else {
                    apply_button_state(MouseEventButtons::None, button, state)
                };

                let pointer_event = BlitzPointerEvent {
                    id,
                    is_primary: primary,
                    coords,
                    button,
                    buttons,
                    mods: winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),

                    // TODO: details for pointer up/down events
                    details: PointerDetails::default(),
                    element: Default::default(),
                    active_pointers: Arc::clone(&self.active_events),
                };

                // Maintain the list of active (pressed) non-mouse pointers. A
                // press adds the pointer *before* dispatch (so touchstart's
                // `touches` includes it). A release is handled after the
                // synthetic move below so the move still sees it, but before the
                // pointerup so touchend's `touches` excludes it.
                if !id.is_mouse() && state == ElementState::Pressed {
                    self.set_active_pointer(&pointer_event);
                }

                // Touch input doesn't emit a `PointerMoved` before the button
                // event the way a mouse does, so synthesise a move to update the
                // hover/hit position to the touch location.
                if !id.is_mouse() {
                    let event = BlitzPointerEvent {
                        id,
                        is_primary: primary,
                        coords,
                        button: Default::default(),
                        buttons,
                        mods: winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),
                        details: PointerDetails::default(),
                        element: Default::default(),
                        active_pointers: Arc::clone(&self.active_events),
                    };
                    self.doc.handle_ui_event(UiEvent::new(UiEventData::PointerMove(event), now));
                }

                if !id.is_mouse() && state == ElementState::Released {
                    self.remove_active_pointer(id);
                }

                let event = pointer_event;

                let event = match state {
                    ElementState::Pressed => UiEventData::PointerDown(event),
                    ElementState::Released => UiEventData::PointerUp(event),
                };
                let event = UiEvent::new(event, now);

                self.doc.handle_ui_event(event);
                self.request_redraw();
            }
            WindowEvent::MouseWheel { delta, phase, source, .. } => {
                let blitz_delta = match delta {
                    winit_core::event::MouseScrollDelta::LineDelta(x, y) => BlitzWheelDelta::Lines(x as f64, y as f64),
                    winit_core::event::MouseScrollDelta::PixelDelta(pos) => BlitzWheelDelta::Pixels(pos.x, pos.y),
                    _ =>  {
                        #[cfg(feature = "tracing")]
                        tracing::error!("unsupported MouseScrollDelta variant: {delta:?}");
                        BlitzWheelDelta::Pixels(0., 0.)
                    }
                };

                let event = BlitzWheelEvent {
                    delta: blitz_delta,
                    phase: match phase {
                        winit_core::event::TouchPhase::Started => BlitzWheelPhase::Started,
                        winit_core::event::TouchPhase::Moved => BlitzWheelPhase::Moved,
                        winit_core::event::TouchPhase::Ended => BlitzWheelPhase::Ended,
                        winit_core::event::TouchPhase::Cancelled => BlitzWheelPhase::Cancelled,
                    },
                    source: match source {
                        winit_core::event::ScrollSource::Wheel => BlitzWheelSource::Wheel,
                        winit_core::event::ScrollSource::Finger => BlitzWheelSource::Finger,
                        winit_core::event::ScrollSource::Momentum => BlitzWheelSource::Momentum,
                        _ => BlitzWheelSource::Unknown,
                    },
                    coords: self.pointer_coords(self.pointer_pos),
                    buttons: self.buttons,
                    mods: winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),
                    element: Default::default(),
                };

                self.doc.handle_ui_event(UiEvent::new(UiEventData::Wheel(event), now));
                self.update_wakeup_deadline();
            }
            WindowEvent::Focused(_) => {}
            WindowEvent::TouchpadPressure { .. } => {}
            WindowEvent::PinchGesture { .. } => {},
            WindowEvent::PanGesture { .. } => {},
            WindowEvent::DoubleTapGesture { .. } => {},
            WindowEvent::RotationGesture { .. } => {},
            WindowEvent::DragEntered { id, position } => {
                self.incoming_drag = Some(IncomingDrag::new(
                    event_loop,
                    id,
                    self.pointer_coords(position.unwrap_or(self.pointer_pos)),
                    winit_modifiers_to_kbt_modifiers(self.keyboard_modifiers.state()),
                    self.buttons,
                ));
                if let Some(position) = position {
                    self.handle_drag_position(event_loop, position, None, now);
                }
            },
            WindowEvent::DragPosition { id, position, proposed_action } => {
                if self.incoming_drag.as_ref().is_some_and(|drag| drag.id() == id) {
                    self.handle_drag_position(event_loop, position, proposed_action, now);
                }
            },
            WindowEvent::DragDropped { id, .. } => {
                if let Some(drag) = self.incoming_drag.take_if(|drag| drag.id() == id) {
                    self.incoming_drag = drag.dropped(event_loop, &mut *self.doc, now);
                }
            },
            WindowEvent::DataTransferReceived { id, serial, value } => {
                if let Some(drag) = self.incoming_drag.take_if(|drag| drag.id() == id) {
                    self.incoming_drag =
                        drag.data_received(event_loop, &mut *self.doc, serial, &*value, now);
                }
            },
            WindowEvent::DragLeft { id } => {
                if let Some(drag) = self.incoming_drag.take_if(|drag| drag.id() == id) {
                    self.incoming_drag = drag.left(&mut *self.doc, now);
                }
            },
            _ => {}
        }
    }
}

/// `buttons` after `button` is pressed or released.
fn apply_button_state(
    buttons: MouseEventButtons,
    button: MouseEventButton,
    state: ElementState,
) -> MouseEventButtons {
    match state {
        ElementState::Pressed => buttons | button.into(),
        ElementState::Released => buttons - button.into(),
    }
}

/// The buttons held by pointer `id`, given the pressed mouse buttons and the active (pressed)
/// touch and pen pointers.
fn pointer_buttons(
    mouse_buttons: MouseEventButtons,
    id: BlitzPointerId,
    active_pointers: &[BlitzPointerEvent],
) -> MouseEventButtons {
    if id == BlitzPointerId::Mouse {
        mouse_buttons
    } else if active_pointers.iter().any(|event| event.id == id) {
        MouseEventButton::Main.into()
    } else {
        MouseEventButtons::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_size_subtracts_safe_area() {
        let size = PhysicalSize::new(1080, 2400);
        let insets = PhysicalInsets::new(136, 0, 63, 0);
        assert_eq!(content_size(size, insets), (1080, 2201));
    }

    #[test]
    fn content_size_saturates_when_insets_exceed_surface() {
        // A surface can briefly be smaller than stale insets (e.g. mid-rotation).
        let size = PhysicalSize::new(100, 50);
        let insets = PhysicalInsets::new(40, 80, 40, 80);
        assert_eq!(content_size(size, insets), (0, 0));
    }

    fn contact(finger: u64) -> BlitzPointerEvent {
        BlitzPointerEvent {
            id: BlitzPointerId::Finger(finger),
            is_primary: finger == 0,
            coords: PointerCoords {
                page_x: 0.0,
                page_y: 0.0,
                screen_x: 0.0,
                screen_y: 0.0,
                client_x: 0.0,
                client_y: 0.0,
            },
            button: MouseEventButton::Main,
            buttons: MouseEventButton::Main.into(),
            mods: Default::default(),
            details: PointerDetails::default(),
            element: Default::default(),
            active_pointers: Default::default(),
        }
    }

    #[test]
    fn each_touch_contact_holds_its_own_button() {
        let main = MouseEventButtons::from(MouseEventButton::Main);
        let mouse = MouseEventButtons::None;

        // Two fingers down.
        let mut active = vec![contact(0), contact(1)];
        assert_eq!(
            pointer_buttons(mouse, BlitzPointerId::Finger(0), &active),
            main
        );
        assert_eq!(
            pointer_buttons(mouse, BlitzPointerId::Finger(1), &active),
            main
        );

        // Lifting the first finger leaves the second one pressed.
        active.retain(|event| event.id != BlitzPointerId::Finger(0));
        assert_eq!(
            pointer_buttons(mouse, BlitzPointerId::Finger(0), &active),
            MouseEventButtons::None
        );
        assert_eq!(
            pointer_buttons(mouse, BlitzPointerId::Finger(1), &active),
            main
        );

        // Once both are lifted, nothing is pressed, and the mouse never was.
        active.clear();
        assert_eq!(
            pointer_buttons(mouse, BlitzPointerId::Finger(1), &active),
            MouseEventButtons::None
        );
        assert_eq!(
            pointer_buttons(mouse, BlitzPointerId::Mouse, &active),
            MouseEventButtons::None
        );
    }

    #[test]
    fn touches_do_not_change_the_mouse_buttons() {
        let secondary = MouseEventButtons::from(MouseEventButton::Secondary);
        let active = vec![contact(0)];
        assert_eq!(
            pointer_buttons(secondary, BlitzPointerId::Mouse, &active),
            secondary
        );
    }

    #[test]
    fn releasing_a_button_that_is_not_pressed_leaves_it_released() {
        let buttons = apply_button_state(
            MouseEventButtons::None,
            MouseEventButton::Main,
            ElementState::Released,
        );
        assert_eq!(buttons, MouseEventButtons::None);

        let buttons = apply_button_state(buttons, MouseEventButton::Main, ElementState::Pressed);
        let buttons = apply_button_state(buttons, MouseEventButton::Main, ElementState::Pressed);
        assert_eq!(buttons, MouseEventButtons::from(MouseEventButton::Main));
        let buttons = apply_button_state(buttons, MouseEventButton::Main, ElementState::Released);
        assert_eq!(buttons, MouseEventButtons::None);
    }
}
