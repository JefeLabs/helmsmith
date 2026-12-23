//! The routine clock's two readings of time: the wall clock, by which due
//! times are judged, and a monotonic clock, which stops while the computer
//! sleeps, so a wake shows as the wall clock running ahead of it.

use std::time::Duration;

use chrono::{DateTime, Utc};

/// A wall-clock step this much past its monotonic step is a wake (or a
/// clock set forward).
pub const WAKE_STEP_SECONDS: i64 = 60;
/// After a wake, nothing fires until the two clocks have agreed over this
/// much monotonic time in all.
pub const WAKE_SETTLE_SECONDS: u64 = 20;
/// How often the loop ticks while a wake settles.
pub const WAKE_TICK: Duration = Duration::from_secs(5);
/// The loop's longest sleep.
pub const TICK_MAX: Duration = Duration::from_secs(30);
/// The loop's shortest sleep.
pub const TICK_MIN: Duration = Duration::from_millis(250);

/// What a tick is, by its two clocks' steps since the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickKind {
    /// The clock's first tick: what was missed was missed while the daemon
    /// was not running.
    First,
    Normal,
    /// The wall clock jumped ahead of the monotonic one (a wake, or a clock
    /// set forward), or it has not yet agreed for long enough since: fire
    /// nothing.
    Wake,
    /// The first tick after a wake whose clocks have agreed long enough:
    /// what was missed was missed asleep.
    AfterWake,
}

/// The last tick's two readings, and how long the clocks have agreed since
/// a wake.
#[derive(Debug, Default)]
pub struct Steps {
    last: Option<(DateTime<Utc>, Duration)>,
    /// Monotonic time the clocks have agreed since the last jump; `None`
    /// when no wake is settling.
    settling: Option<Duration>,
}

impl Steps {
    pub fn new() -> Steps {
        Steps::default()
    }

    /// The kind of a tick read at `wall` and `mono`.
    pub fn step(&mut self, wall: DateTime<Utc>, mono: Duration) -> TickKind {
        let Some((last_wall, last_mono)) = self.last.replace((wall, mono)) else {
            return TickKind::First;
        };
        let wall_step = wall - last_wall;
        let mono_step = mono.saturating_sub(last_mono);
        let mono_delta = chrono::TimeDelta::from_std(mono_step).unwrap_or(chrono::TimeDelta::MAX);
        if wall_step - mono_delta > chrono::TimeDelta::seconds(WAKE_STEP_SECONDS) {
            self.settling = Some(Duration::ZERO);
            return TickKind::Wake;
        }
        if wall_step < chrono::TimeDelta::zero() {
            self.settling = None;
            return TickKind::Normal;
        }
        match self.settling {
            Some(agreed) => {
                let agreed = agreed.saturating_add(mono_step);
                if agreed < Duration::from_secs(WAKE_SETTLE_SECONDS) {
                    self.settling = Some(agreed);
                    TickKind::Wake
                } else {
                    self.settling = None;
                    TickKind::AfterWake
                }
            }
            None => TickKind::Normal,
        }
    }
}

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

/// A clock for tests: both readings move with tokio's clock (on a paused
/// clock, with `tokio::time::advance`) and with [`FakeTickClock::pass`]; the
/// wall clock alone moves with [`FakeTickClock::sleep_for`] (a sleep) and
/// [`FakeTickClock::set_wall`] (a clock set by hand, either way).
#[cfg(any(test, feature = "test-util"))]
#[derive(Debug)]
pub struct FakeTickClock {
    start: DateTime<Utc>,
    origin: tokio::time::Instant,
    wall_offset: std::sync::Mutex<chrono::TimeDelta>,
    /// Time passed while awake by [`FakeTickClock::pass`].
    passed: std::sync::Mutex<Duration>,
}

#[cfg(any(test, feature = "test-util"))]
impl FakeTickClock {
    /// A clock whose wall reads `start` now.
    pub fn new(start: DateTime<Utc>) -> std::sync::Arc<FakeTickClock> {
        std::sync::Arc::new(FakeTickClock {
            start,
            origin: tokio::time::Instant::now(),
            wall_offset: std::sync::Mutex::new(chrono::TimeDelta::zero()),
            passed: std::sync::Mutex::new(Duration::ZERO),
        })
    }

    fn offset(&self) -> std::sync::MutexGuard<'_, chrono::TimeDelta> {
        self.wall_offset
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn passed(&self) -> Duration {
        *self
            .passed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The monotonic reading: tokio's time since the start, and what
    /// [`FakeTickClock::pass`] added.
    fn awake(&self) -> Duration {
        self.origin.elapsed().saturating_add(self.passed())
    }

    fn elapsed(&self) -> chrono::TimeDelta {
        chrono::TimeDelta::from_std(self.awake()).unwrap_or_default()
    }

    /// Time passes while awake: both readings move by `d`.
    pub fn pass(&self, d: Duration) {
        let mut passed = self
            .passed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *passed = passed.saturating_add(d);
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
        self.awake()
    }
}
