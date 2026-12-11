//! The clock which drives JS-observable time (timers and `Date`).

use std::cell::Cell;
use std::rc::Rc;

use web_time::{Duration, SystemTime, UNIX_EPOCH};

/// The clock used for JS timer deadlines and `Date`, measuring time elapsed since
/// the document's time origin (so it survives
/// [`rebase_clock`](blitz_dom::BaseDocument::rebase_clock)).
///
/// The embedder owns the clock: time only advances when it passes a later time
/// (to [`Document::poll`](blitz_dom::Document::poll), or as the timestamp of an
/// event), so script observes the same time as the rest of the document.
#[derive(Clone, Default)]
pub(crate) struct ScriptClock {
    elapsed: Rc<Cell<Duration>>,
}

impl ScriptClock {
    /// A clock which reads `start` until it is advanced
    pub fn new(start: Duration) -> Self {
        Self {
            elapsed: Rc::new(Cell::new(start)),
        }
    }

    /// The time elapsed since the document's time origin
    pub fn now(&self) -> Duration {
        self.elapsed.get()
    }

    /// Advance the clock to `elapsed` since the document's time origin (never backwards)
    pub fn advance_to(&self, elapsed: Duration) {
        self.elapsed.set(self.elapsed.get().max(elapsed));
    }
}

/// Adapter exposing a [`ScriptClock`] as a Boa [`Clock`](boa_engine::context::Clock),
/// so that `Date` observes the same time as timers.
pub(crate) struct BoaClockAdapter {
    pub clock: ScriptClock,
    /// Wall-clock time (ms since the Unix epoch) at the document's time origin
    pub origin_system_millis: i64,
}

impl BoaClockAdapter {
    pub fn new(clock: ScriptClock) -> Self {
        let system_millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_millis() as i64;
        let origin_system_millis = system_millis - clock.now().as_millis() as i64;
        Self {
            clock,
            origin_system_millis,
        }
    }
}

impl boa_engine::context::Clock for BoaClockAdapter {
    fn now(&self) -> boa_engine::context::time::JsInstant {
        let elapsed = self.clock.now();
        boa_engine::context::time::JsInstant::new(elapsed.as_secs(), elapsed.subsec_nanos())
    }

    fn system_time_millis(&self) -> i64 {
        self.origin_system_millis + self.clock.now().as_millis() as i64
    }
}
