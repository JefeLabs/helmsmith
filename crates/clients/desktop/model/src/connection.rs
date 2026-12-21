//! The state of the link to the daemon, as the model and the views read it.

/// State of the link to the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Connection {
    #[default]
    Connecting,
    Connected,
    Reconnecting,
}
