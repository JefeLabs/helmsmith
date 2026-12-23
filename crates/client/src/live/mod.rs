//! Live data on the host's side: one socket per daemon, and a hub that
//! subscribes to it, keeps a mirror of each window and reconnects. No GUI
//! type: any host can use it.

mod connect;
mod hub;
#[cfg(test)]
mod tests;

use std::time::Duration;

use helmsmith_protocol::live::{LiveBatch, LiveCode, LiveReset, LiveWindow};

pub use connect::{LiveConnection, LiveConnector, LiveIncoming};
pub use hub::{LiveHub, LiveWatch};

/// A connection with no watch left is closed after this long.
pub const SOCKET_IDLE: Duration = Duration::from_secs(30);
/// The first wait before a new connection.
pub const BACK_OFF_FIRST: Duration = Duration::from_millis(500);
/// The longest wait before a new connection, and the wait after a 429.
pub const BACK_OFF_MOST: Duration = Duration::from_secs(30);
/// A connection open this long starts the back-off over.
pub const HEALTHY_AFTER: Duration = Duration::from_secs(60);

/// What a watch asks of a daemon: a source, its fields and a window. Watches
/// of equal queries share one subscription.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct LiveQuery {
    pub source: String,
    pub fields: Vec<String>,
    pub window: LiveWindow,
}

/// Where a watch stands.
#[derive(Clone, PartialEq, Debug)]
pub enum LiveStatus {
    /// No reset yet.
    Waiting,
    Live,
    /// What it holds may be old: the connection was lost, the source paused,
    /// or its reset waits for the budget.
    Stale(Option<LiveCode>),
    Ended(Option<LiveCode>),
    Refused(LiveCode),
}

/// What a watch gives next.
#[derive(Clone, PartialEq, Debug)]
pub enum LiveChange {
    Reset(LiveReset),
    Batch(LiveBatch),
    Status(LiveStatus),
}

/// The hub's connection.
#[derive(Clone, PartialEq, Debug)]
pub enum HubLink {
    Idle,
    Connecting,
    Live,
    Reconnecting { after: Duration },
}
