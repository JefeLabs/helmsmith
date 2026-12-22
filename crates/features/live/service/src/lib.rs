//! The live feature of the daemon: the registry of live sources, one feed per
//! source with numbered updates, and views that keep a query's window over a
//! feed with a waiting batch for each subscription.
//!
//! Feeds and views run on the daemon's task scope, so a held subscription
//! keeps the daemon from its idle exit, and so does a feed's minute of linger
//! after the last one: a subscriber is a person looking.

pub mod feeds;
pub mod own;
pub mod query;
pub mod routes;
pub mod service;
pub mod socket;
pub mod source;
#[cfg(feature = "test-util")]
pub mod testing;
pub mod view;

pub use feeds::{FeedHandle, Registry, FEED_LINGER, FEED_UPDATES, MAX_TRACKED_KEYS};
pub use helmsmith_protocol::live::LiveCode;
pub use query::{check, Query};
pub use service::{LiveService, SocketSlot};
pub use source::{Entry, FeedSender, FeedState, FeedUpdate, Numbered, Point, Source, ViewId};
pub use view::{StateSink, View};

#[cfg(all(test, feature = "test-util"))]
mod tests;
