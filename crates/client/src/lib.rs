//! Typed client for the Helmsmith daemon, and find-or-start.
//!
//! [`ensure_daemon`] finds the daemon for a home directory through its
//! lockfile, starting one when none is running, and returns a [`Client`] for it.
//! `helmsmith_runtime_ssh` reaches a daemon on another machine through a relay on loopback.

mod api;
mod ensure;
mod error;
pub mod live;
pub mod restart;

pub use api::{
    AlertFilter, AlertStates, Client, EventStream, FeedbackFile, Health, PluginItemsParams,
    ReplyChunk, ReplyStream, ShapeQuery, TerminalEvent, TerminalInput, TerminalOutput,
    TerminalSocket, ICON_TIMEOUT, LIVE_SILENCE, LONG_OP_TOTAL_TIMEOUT, MAX_ANSWER_BYTES,
    MAX_MESSAGE_PAGES, MESSAGE_PAGE, MUTATION_TIMEOUT, READ_TIMEOUT, REPLY_SILENCE,
    TERMINAL_SILENCE,
};
#[cfg(any(test, feature = "test-support"))]
pub use api::{SentFrame, SentFrames};
pub use ensure::{
    ensure_daemon, ensure_daemon_with, local_health, running_daemon, running_health, stop_daemon,
    EnsureError, LocalHealth, SpawnOptions, UNKNOWN_VERSION,
};
pub use error::{ClientError, EventStreamError, TerminalStreamError};
pub use restart::{
    build_order, ensure_daemon_restarting, restart_local, same_build, BuildOrder, DaemonStop,
    Ensured, LocalAsk, LoginItem, LoginItemState, NoLoginItem, RestartOlder, RestartParts,
    SignalStop, RESTART_STOP_WITHIN,
};
