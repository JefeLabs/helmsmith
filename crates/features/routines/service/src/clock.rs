//! The routine clock's two readings of time: the wall clock, by which due
//! times are judged, and a monotonic clock, which stops while the computer
//! sleeps, so a wake shows as the wall clock running ahead of it.

use std::time::Duration;

use chrono::{DateTime, Utc};

/// Where the routine clock and the routines read the time.
pub trait TickClock: Send + Sync + 'static {
    /// Now, by the wall clock.
    fn wall(&self) -> DateTime<Utc>;
    /// Time since some fixed start, by a clock that does not jump and stops
    /// while the computer sleeps.
    fn monotonic(&self) -> Duration;
}

/// The computer's clocks: `Utc::now()`, and `std::time::Instant` since this
/// clock was made (it stops while asleep on macOS and Linux).
#[derive(Debug, Clone, Copy)]
pub struct SystemTickClock {
    start: std::time::Instant,
}

impl SystemTickClock {
    pub fn new() -> SystemTickClock {
        SystemTickClock {
            start: std::time::Instant::now(),
        }
    }
}

impl Default for SystemTickClock {
    fn default() -> Self {
        SystemTickClock::new()
    }
}

impl TickClock for SystemTickClock {
    fn wall(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }
}

/// A clock for tests on tokio's paused clock: both readings move with
/// `tokio::time::advance`, and the wall clock alone moves with
/// [`FakeTickClock::sleep_for`] (a sleep) and [`FakeTickClock::set_wall`]
/// (a clock set by hand, either way).
#[cfg(any(test, feature = "test-util"))]
#[derive(Debug)]
pub struct FakeTickClock {
    start: DateTime<Utc>,
    origin: tokio::time::Instant,
    wall_offset: std::sync::Mutex<chrono::TimeDelta>,
}

#[cfg(any(test, feature = "test-util"))]
impl FakeTickClock {
    /// A clock whose wall reads `start` now.
    pub fn new(start: DateTime<Utc>) -> std::sync::Arc<FakeTickClock> {
        std::sync::Arc::new(FakeTickClock {
            start,
            origin: tokio::time::Instant::now(),
            wall_offset: std::sync::Mutex::new(chrono::TimeDelta::zero()),
        })
    }

    fn offset(&self) -> std::sync::MutexGuard<'_, chrono::TimeDelta> {
        self.wall_offset
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn elapsed(&self) -> chrono::TimeDelta {
        chrono::TimeDelta::from_std(self.origin.elapsed()).unwrap_or_default()
    }

    /// The computer slept for `d`: the wall clock moves, the monotonic one
    /// does not.
    pub fn sleep_for(&self, d: Duration) {
        *self.offset() += chrono::TimeDelta::from_std(d).unwrap_or_default();
    }

    /// The wall clock was set to `t`, forward or back.
    pub fn set_wall(&self, t: DateTime<Utc>) {
        *self.offset() = t - self.start - self.elapsed();
    }
}

#[cfg(any(test, feature = "test-util"))]
impl TickClock for FakeTickClock {
    fn wall(&self) -> DateTime<Utc> {
        self.start + self.elapsed() + *self.offset()
    }

    fn monotonic(&self) -> Duration {
        self.origin.elapsed()
    }
}
