//! Time as seen by a document.

use std::ops::{Add, AddAssign, Sub};
use std::time::Duration;

/// A point in time, measured as a [`Duration`] since the origin of the clock that
/// produced it.
///
/// The clock is owned by the embedder (e.g. a shell or a test runner), which converts
/// its own notion of time into `Timestamp`s and passes them to the document. Timestamps
/// from different clocks are not comparable.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(Duration);

impl Timestamp {
    /// The origin of the clock
    pub const ZERO: Self = Self(Duration::ZERO);

    /// The timestamp `since_origin` after the origin of the clock
    pub const fn from_duration(since_origin: Duration) -> Self {
        Self(since_origin)
    }

    /// The time elapsed between the origin of the clock and this timestamp
    pub const fn since_origin(self) -> Duration {
        self.0
    }

    /// The time elapsed from `earlier` to `self`, or zero if `earlier` is later
    pub fn saturating_duration_since(self, earlier: Self) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
}

impl Add<Duration> for Timestamp {
    type Output = Self;
    fn add(self, rhs: Duration) -> Self {
        Self(self.0 + rhs)
    }
}

impl AddAssign<Duration> for Timestamp {
    fn add_assign(&mut self, rhs: Duration) {
        self.0 += rhs;
    }
}

impl Sub for Timestamp {
    type Output = Duration;
    /// The time elapsed from `rhs` to `self`, saturating at zero
    fn sub(self, rhs: Self) -> Duration {
        self.saturating_duration_since(rhs)
    }
}
