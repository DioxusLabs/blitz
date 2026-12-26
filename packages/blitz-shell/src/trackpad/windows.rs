use super::{phase, pinch};
use crate::BlitzShellProxy;
use dpi::PhysicalSize;
use forcepad::windows::{PrecisionOptions, PrecisionTouchpad};
use forcepad::{Gesture, Vector};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winit_core::event::{TouchPhase, WindowEvent};
use winit_core::window::Window;

pub(crate) struct Trackpad {
    pad: PrecisionTouchpad<Arc<dyn Window>>,
    next: Option<Instant>,
}

impl Trackpad {
    pub(super) fn attach(
        window: Arc<dyn Window>,
        emit: impl Fn(WindowEvent) + Send + Sync + 'static,
        proxy: BlitzShellProxy,
    ) -> io::Result<Self> {
        let size = window.surface_size();
        let pinching = AtomicBool::new(false);
        let pad = PrecisionTouchpad::attach(
            window,
            (size.width, size.height),
            PrecisionOptions {
                // Blitz already locks the scroll axis. Keep system inertia.
                rails: false,
                ..Default::default()
            },
            move |gesture| dispatch(gesture, &pinching, &emit),
            move || proxy.wake_up(),
        )?;
        Ok(Self { pad, next: None })
    }

    pub(crate) fn resize(&mut self, size: PhysicalSize<u32>) {
        self.next = None;
        let _ = self.pad.resize(size.width, size.height);
    }

    pub(crate) fn cancel(&mut self) {
        self.next = None;
        let _ = self.pad.cancel();
    }

    pub(crate) fn update(&mut self, now: Instant) -> Option<Instant> {
        if self.next.is_some_and(|next| next > now) {
            return self.next;
        }
        // Manual updates are needed for the duration of a manipulation,
        // including inertia. A new interaction wakes the event loop itself.
        self.next = match self.pad.update() {
            Ok(true) => Some(now + Duration::from_millis(8)),
            Ok(false) => None,
            Err(_) => {
                self.cancel();
                None
            }
        };
        self.next
    }
}

fn pan(delta: Vector, phase: TouchPhase) -> WindowEvent {
    WindowEvent::PanGesture {
        device_id: None,
        delta: (delta.x as f32, delta.y as f32).into(),
        phase,
    }
}

fn dispatch(gesture: Gesture, pinching: &AtomicBool, mut emit: impl FnMut(WindowEvent)) {
    let phase = phase(gesture.phase);
    let scale = gesture.delta.scale;
    // A zoom around a nonzero pivot also changes the native transform's
    // translation. Don't turn that into a second, unrelated document scroll.
    let was_pinching = pinching.load(Ordering::Relaxed);
    if was_pinching || scale != 1.0 {
        let ended = matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        pinching.store(!ended, Ordering::Relaxed);
        if !was_pinching && phase == TouchPhase::Moved {
            emit(pan(Vector::ZERO, TouchPhase::Cancelled));
            emit(pinch(scale, TouchPhase::Started));
        } else {
            emit(pinch(scale, phase));
        }
    } else {
        emit(pan(gesture.delta.translation, phase));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forcepad::{Delta, Kind, Phase, Unit};

    #[test]
    fn switching_to_pinch_cancels_pan_and_ignores_pivot_translation_until_release() {
        let pinching = AtomicBool::new(false);
        let mut events = Vec::new();
        let motion = Vector::new(-2.5, 15.0);
        for (phase, scale) in [
            (Phase::Began, 1.0),
            (Phase::Changed, 1.25),
            (Phase::Changed, 1.0),
            (Phase::Ended, 1.0),
            (Phase::Began, 1.0),
        ] {
            let gesture = Gesture {
                kind: Kind::Transform,
                phase,
                unit: Unit::Pixels,
                delta: Delta {
                    scale,
                    ..Delta::pan(motion)
                },
                fingers: None,
                viewport: None,
            };
            dispatch(gesture, &pinching, |event| events.push(event));
        }
        assert_eq!(
            events,
            [
                pan(motion, TouchPhase::Started),
                pan(Vector::ZERO, TouchPhase::Cancelled),
                pinch(1.25, TouchPhase::Started),
                pinch(1.0, TouchPhase::Moved),
                pinch(1.0, TouchPhase::Ended),
                pan(motion, TouchPhase::Started),
            ]
        );
    }
}
