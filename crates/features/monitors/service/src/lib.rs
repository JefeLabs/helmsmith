//! Monitors: filters this daemon keeps watching over the records its plugins
//! keep. This part says what a monitor watches and how one evaluation brings
//! its alerts to what the data says; the service holds them all in one list,
//! changes them and publishes what an evaluation found.

mod engine;
mod eval;
mod follow_up;
mod service;
mod sources;
mod watch;

/// The monitors' and the alerts' rows in the daemon's state database.
pub mod rows {
    pub mod monitors;
}

/// The monitors' and the alerts' routes.
pub mod routes {
    pub mod monitors;
}

pub use engine::MonitorEngine;
pub use eval::{evaluate, is_stale, Change, Evaluation};
pub use follow_up::AlertFollowUps;
// A record's value as text, as a monitor's message reads it, for the
// operations' messages to read the same way.
pub use eval::item_value;
pub use service::{MonitorError, MonitorService};
pub use sources::Sources;
pub use watch::compare;
pub use watch::{
    check_target, depends_on_time, records_by_shape, resolve, Resolved, ShapeError, ShapeSort,
    WatchedFilter,
};

/// A resource has no data when its last good sync is older than this many of
/// its intervals (and at least [`NO_DATA_MIN_SECS`]).
pub const NO_DATA_INTERVALS: u32 = 3;
/// The shortest time, in seconds, a resource may go without a good sync
/// before it has no data.
pub const NO_DATA_MIN_SECS: u64 = 15 * 60;
/// The most alerts one `each` monitor opens.
pub const MAX_EACH_ALERTS: usize = 500;
/// How many days a recovered alert is kept.
pub const HISTORY_DAYS: i64 = 30;
/// The most records `GET /v1/records` answers.
pub const MAX_RECORDS_LIMIT: u32 = 200;
