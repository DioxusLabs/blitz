use super::{phase, pinch};
use forcepad::x11::{Pointer, event_mask};
use forcepad::{Gesture, Kind};
use rustix::net::{Shutdown, shutdown};
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::thread::{Builder, JoinHandle};
use winit_core::event::WindowEvent;
use x11rb::connection::Connection;
use x11rb::protocol::Event::*;
use x11rb::protocol::xinput::{ConnectionExt, Device};
use x11rb::rust_connection::RustConnection;

pub(crate) struct Trackpad {
    connection: Arc<RustConnection>,
    worker: Option<JoinHandle<()>>,
}

impl Trackpad {
    pub(super) fn attach(
        window: u32,
        emit: impl Fn(WindowEvent) + Send + 'static,
    ) -> io::Result<Self> {
        // A separate X client leaves winit's event mask and queue alone.
        // Only subscribe to gestures: winit already handles smooth scrolling.
        let (conn, _) = RustConnection::connect(None).map_err(io::Error::other)?;
        let version = conn
            .xinput_xi_query_version(2, 4)
            .map_err(io::Error::other)?
            .reply()
            .map_err(io::Error::other)?;
        if (version.major_version, version.minor_version) < (2, 4) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let mask = event_mask(Device::ALL_MASTER.into());
        conn.xinput_xi_select_events(window, &[mask])
            .map_err(io::Error::other)?
            .check()
            .map_err(io::Error::other)?;

        let connection = Arc::new(conn);
        let reader = connection.clone();
        let worker = Builder::new().name("blitz-xinput".into()).spawn(move || {
            let mut devices = HashMap::<_, Pointer>::new();
            while let Ok(event) = reader.wait_for_event() {
                let source = match &event {
                    XinputGesturePinchBegin(e)
                    | XinputGesturePinchUpdate(e)
                    | XinputGesturePinchEnd(e) => e.sourceid,
                    XinputGestureSwipeBegin(e)
                    | XinputGestureSwipeUpdate(e)
                    | XinputGestureSwipeEnd(e) => e.sourceid,
                    _ => continue,
                };
                if let Some(gesture) = devices.entry(source).or_default().event(&event) {
                    dispatch(gesture, &emit);
                }
            }
        })?;
        Ok(Self {
            connection,
            worker: Some(worker),
        })
    }
}

impl Drop for Trackpad {
    fn drop(&mut self) {
        // Interrupt wait_for_event even if the device is idle.
        let _ = shutdown(self.connection.stream(), Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn dispatch(gesture: Gesture, emit: impl Fn(WindowEvent)) {
    let phase = phase(gesture.phase);
    let delta = gesture.delta;
    let pan = delta.translation;
    emit(WindowEvent::PanGesture {
        device_id: None,
        delta: (pan.x as f32, pan.y as f32).into(),
        phase,
    });
    if gesture.kind == Kind::Transform {
        // Match winit's Wayland split into pan, pinch and counterclockwise degrees.
        emit(pinch(delta.scale, phase));
        emit(WindowEvent::RotationGesture {
            device_id: None,
            delta: -delta.rotation.to_degrees() as f32,
            phase,
        });
    }
}
