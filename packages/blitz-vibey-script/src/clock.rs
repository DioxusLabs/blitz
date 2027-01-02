//! The clock which drives JS-observable time (timers and `Date`).

use std::cell::RefCell;
use std::rc::Rc;

use blitz_traits::time::Timestamp;
use web_time::Instant;
#[cfg(feature = "boa")]
use web_time::{Duration, SystemTime, UNIX_EPOCH};

/// The clock used for JS timer deadlines and `Date`.
///
/// In the default real mode it tracks the system's monotonic clock. In
/// virtual mode, time only advances when the embedder calls
/// [`advance_to`](ScriptClock::advance_to): embedders which drive timers
/// manually (e.g. test runners) can jump straight to the next timer deadline
/// instead of sleeping until it, while preserving timer ordering.
#[derive(Clone)]
pub(crate) struct ScriptClock {
    inner: Rc<RefCell<ClockMode>>,
}

enum ClockMode {
    Real { origin: Instant, base: Timestamp },
    Virtual { now: Timestamp },
}

impl Default for ScriptClock {
    fn default() -> Self {
        Self::new(Timestamp::ZERO)
    }
}

impl ScriptClock {
    /// A real-mode clock which reads `start` now, and advances with the system's
    /// monotonic clock
    pub fn new(start: Timestamp) -> Self {
        Self {
            inner: Rc::new(RefCell::new(ClockMode::Real {
                origin: Instant::now(),
                base: start,
            })),
        }
    }

    /// The current time according to this clock
    pub fn now(&self) -> Timestamp {
        match *self.inner.borrow() {
            ClockMode::Real { origin, base } => base + origin.elapsed(),
            ClockMode::Virtual { now } => now,
        }
    }

    /// Switch to virtual mode. Time is set to `now` and only advances via
    /// [`advance_to`](Self::advance_to).
    pub fn make_virtual(&self, now: Timestamp) {
        let mut mode = self.inner.borrow_mut();
        if matches!(*mode, ClockMode::Real { .. }) {
            *mode = ClockMode::Virtual { now };
        }
    }

    /// Advance a virtual clock to `deadline` (never backwards).
    /// Does nothing in real mode.
    pub fn advance_to(&self, deadline: Timestamp) {
        if let ClockMode::Virtual { now } = &mut *self.inner.borrow_mut() {
            *now = (*now).max(deadline);
        }
    }
}

/// Adapter exposing a [`ScriptClock`] as a Boa [`Clock`](boa_engine::context::Clock),
/// so that `Date` observes virtual time consistently with timers.
#[cfg(feature = "boa")]
pub(crate) struct BoaClockAdapter {
    pub clock: ScriptClock,
    /// Wall-clock time (ms since the Unix epoch) at the clock's origin
    pub origin_system_millis: i64,
}

#[cfg(feature = "boa")]
impl BoaClockAdapter {
    pub fn new(clock: ScriptClock) -> Self {
        let system_millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_millis() as i64;
        let origin_system_millis = system_millis - clock.now().since_origin().as_millis() as i64;
        Self {
            clock,
            origin_system_millis,
        }
    }
}

#[cfg(feature = "boa")]
impl boa_engine::context::Clock for BoaClockAdapter {
    fn now(&self) -> boa_engine::context::time::JsInstant {
        let elapsed = self.clock.now().since_origin();
        boa_engine::context::time::JsInstant::new(elapsed.as_secs(), elapsed.subsec_nanos())
    }

    fn system_time_millis(&self) -> i64 {
        self.origin_system_millis + self.clock.now().since_origin().as_millis() as i64
    }
}
