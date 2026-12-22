//! The registry of live sources and their running feeds: one feed per
//! source, started on first use and stopped a while after its last handle.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::live::{LiveCode, Shape, SourceDecl};
use serde_json::Value;
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::source::{Feed, FeedSender, FeedState, Numbered, Source, ViewId};

pub use crate::source::MAX_TRACKED_KEYS;

/// How long a feed runs on after its last handle is dropped, so a tab shown
/// again soon is answered from its history.
pub const FEED_LINGER: Duration = Duration::from_secs(60);
/// The updates a feed's broadcast holds for a view that has not read them.
pub const FEED_UPDATES: usize = 1024;

/// The live sources of a daemon, in the order given, and their running feeds.
#[derive(Clone)]
pub struct Registry {
    sources: Arc<Vec<(SourceDecl, Arc<dyn Source>)>>,
    running: Arc<Mutex<HashMap<String, Running>>>,
    linger: Duration,
}

/// A running feed: the feed, how many handles hold it, and what stops it.
struct Running {
    feed: Arc<Feed>,
    handles: watch::Sender<usize>,
    stop: CancellationToken,
}

impl Registry {
    pub fn new(sources: Vec<Arc<dyn Source>>) -> Registry {
        Registry {
            sources: Arc::new(sources.into_iter().map(|s| (s.declaration(), s)).collect()),
            running: Arc::default(),
            linger: FEED_LINGER,
        }
    }

    /// The same registry with another linger, for tests over the real clock.
    #[cfg(feature = "test-util")]
    pub fn with_linger(mut self, linger: Duration) -> Registry {
        self.linger = linger;
        self
    }

    /// The declarations, in the order given.
    pub fn declarations(&self) -> Vec<SourceDecl> {
        self.sources.iter().map(|(decl, _)| decl.clone()).collect()
    }

    /// The declaration of the source `id`.
    pub fn declaration(&self, id: &str) -> Option<SourceDecl> {
        self.sources
            .iter()
            .find(|(decl, _)| decl.id == id)
            .map(|(decl, _)| decl.clone())
    }

    fn running(&self) -> MutexGuard<'_, HashMap<String, Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The running feed of `id`, started on `tasks` if it is not running; it
    /// stops [`FEED_LINGER`] after its last handle drops.
    ///
    /// # Errors
    ///
    /// [`LiveCode::UnknownSource`] when no source has that id.
    pub fn acquire(&self, id: &str, tasks: &TaskScope) -> Result<FeedHandle, LiveCode> {
        let (decl, source) = self
            .sources
            .iter()
            .find(|(decl, _)| decl.id == id)
            .ok_or(LiveCode::UnknownSource)?;
        let mut running = self.running();
        if let Some(feed) = running.get(id).filter(|r| !r.stop.is_cancelled()) {
            feed.handles.send_modify(|n| *n += 1);
            return Ok(FeedHandle {
                decl: Arc::new(decl.clone()),
                feed: feed.feed.clone(),
                handles: feed.handles.clone(),
            });
        }
        let feed = Feed::new(empty_state(decl.shape), FEED_UPDATES, source.points_kept());
        let (handles, counted) = watch::channel(1_usize);
        let stop = tasks.child_token();
        {
            let source = source.clone();
            let out = FeedSender::new(feed.clone());
            let stop = stop.clone();
            tasks.spawn(async move { source.run(out, stop).await });
        }
        tasks.spawn(linger(
            self.clone(),
            id.to_string(),
            feed.clone(),
            counted,
            stop.clone(),
        ));
        running.insert(
            id.to_string(),
            Running {
                feed: feed.clone(),
                handles: handles.clone(),
                stop,
            },
        );
        Ok(FeedHandle {
            decl: Arc::new(decl.clone()),
            feed,
            handles,
        })
    }
}

fn empty_state(shape: Shape) -> FeedState {
    match shape {
        Shape::Rows => FeedState::rows(),
        Shape::Points => FeedState::points(),
        Shape::Entries => FeedState::entries(),
    }
}

/// Stops `feed` once no handle has held it for the registry's linger, and
/// forgets it; a handle taken meanwhile keeps it running.
async fn linger(
    registry: Registry,
    id: String,
    feed: Arc<Feed>,
    mut handles: watch::Receiver<usize>,
    stop: CancellationToken,
) {
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            changed = handles.wait_for(|n| *n == 0) => if changed.is_err() { return },
        }
        let lingered = tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(registry.linger) => true,
            changed = handles.wait_for(|n| *n > 0) => if changed.is_err() { return } else { false },
        };
        if !lingered {
            continue;
        }
        // Under the registry's lock, where a new handle is counted.
        let mut running = registry.running();
        if *handles.borrow() == 0 {
            if running
                .get(&id)
                .is_some_and(|r| Arc::ptr_eq(&r.feed, &feed))
            {
                running.remove(&id);
            }
            stop.cancel();
            return;
        }
    }
}

/// A hold on a running feed. Dropping the last one starts the feed's linger.
pub struct FeedHandle {
    decl: Arc<SourceDecl>,
    feed: Arc<Feed>,
    handles: watch::Sender<usize>,
}

impl Clone for FeedHandle {
    fn clone(&self) -> FeedHandle {
        self.handles.send_modify(|n| *n += 1);
        FeedHandle {
            decl: self.decl.clone(),
            feed: self.feed.clone(),
            handles: self.handles.clone(),
        }
    }
}

impl Drop for FeedHandle {
    fn drop(&mut self) {
        self.handles.send_modify(|n| *n = n.saturating_sub(1));
    }
}

impl FeedHandle {
    pub fn declaration(&self) -> &SourceDecl {
        &self.decl
    }

    /// A new receiver of the feed's updates, subscribed before anything is
    /// read.
    pub fn subscribe(&self) -> broadcast::Receiver<Numbered> {
        self.feed.subscribe()
    }

    /// The state and the number of the last update it includes, taken
    /// together under the feed's lock.
    pub fn snapshot(&self) -> (FeedState, u64) {
        self.feed.snapshot()
    }

    /// The number of the feed's last update.
    pub fn seq(&self) -> u64 {
        self.feed.seq()
    }

    /// Whether the source has given its feed a whole state yet: a reset
    /// taken before then would be empty, and followed by another.
    pub fn is_ready(&self) -> bool {
        self.feed.is_ready()
    }

    /// Rows only: runs `f` on the rows and the number of the last update,
    /// under the feed's lock, without copying the rows.
    pub fn with_rows<R>(&self, f: impl FnOnce(&BTreeMap<String, Vec<Value>>, u64) -> R) -> R {
        self.feed.with_rows(f)
    }

    /// Registers the keys `view`'s window holds, which the feed never
    /// forgets.
    pub fn hold_keys(&self, view: ViewId, keys: Vec<String>) {
        self.feed
            .hold_keys(view, keys.into_iter().collect::<HashSet<_>>());
    }

    /// Forgets the keys `view` held.
    pub fn release_keys(&self, view: ViewId) {
        self.feed.release_keys(view);
    }
}
