//! The live service a daemon holds: its registry, its task scope, and the
//! counts of its sockets and subscriptions.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::live::{SourceDecl, MAX_LIVE_SOCKETS, MAX_SUBS};

use crate::feeds::Registry;
use crate::socket::Timing;
use crate::view::View;

/// The daemon's live sources and what holds them.
#[derive(Clone)]
pub struct LiveService {
    inner: Arc<Inner>,
}

struct Inner {
    registry: Registry,
    tasks: TaskScope,
    timing: Timing,
    sockets: AtomicUsize,
    subs: AtomicUsize,
    /// Every view started, for the figures tests read.
    views: Mutex<Vec<Weak<View>>>,
}

impl LiveService {
    pub fn new(registry: Registry, tasks: TaskScope) -> LiveService {
        LiveService {
            inner: Arc::new(Inner {
                registry,
                tasks,
                timing: Timing::DAEMON,
                sockets: AtomicUsize::new(0),
                subs: AtomicUsize::new(0),
                views: Mutex::new(Vec::new()),
            }),
        }
    }

    /// The same service with other timings, for tests over the real clock.
    /// Call it before any socket is served.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> LiveService {
        LiveService {
            inner: Arc::new(Inner {
                registry: self.inner.registry.clone(),
                tasks: self.inner.tasks.clone(),
                timing,
                sockets: AtomicUsize::new(0),
                subs: AtomicUsize::new(0),
                views: Mutex::new(Vec::new()),
            }),
        }
    }

    /// The declarations of its sources, in the order given.
    pub fn declarations(&self) -> Vec<SourceDecl> {
        self.inner.registry.declarations()
    }

    pub fn registry(&self) -> &Registry {
        &self.inner.registry
    }

    pub fn tasks(&self) -> &TaskScope {
        &self.inner.tasks
    }

    /// The timings its sockets are served with.
    pub fn timing(&self) -> Timing {
        self.inner.timing
    }

    /// A socket's slot; `None` past [`MAX_LIVE_SOCKETS`]. Dropping it gives
    /// it back.
    pub fn take_socket_slot(&self) -> Option<SocketSlot> {
        take(&self.inner.sockets, MAX_LIVE_SOCKETS).then(|| SocketSlot {
            inner: self.inner.clone(),
        })
    }

    /// A subscription's place in the daemon's count; `None` past
    /// [`MAX_SUBS`]. Dropping it gives it back.
    pub(crate) fn take_sub_slot(&self) -> Option<SubSlot> {
        take(&self.inner.subs, MAX_SUBS).then(|| SubSlot {
            inner: self.inner.clone(),
        })
    }

    pub(crate) fn started(&self, view: &Arc<View>) {
        let mut views = self
            .inner
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        views.retain(|v| v.strong_count() > 0);
        views.push(Arc::downgrade(view));
    }

    /// The sockets and the subscriptions held now.
    #[cfg(feature = "test-util")]
    pub fn counts(&self) -> (usize, usize) {
        (
            self.inner.sockets.load(Ordering::SeqCst),
            self.inner.subs.load(Ordering::SeqCst),
        )
    }

    /// The most bytes any subscription of any view has waiting.
    #[cfg(feature = "test-util")]
    pub fn largest_waiting_bytes(&self) -> usize {
        let views: Vec<Arc<View>> = self
            .inner
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        views
            .iter()
            .map(|v| v.largest_waiting_bytes())
            .max()
            .unwrap_or(0)
    }
}

/// Raises `count` by one unless it is at `most`, in one compare-and-swap.
fn take(count: &AtomicUsize, most: usize) -> bool {
    count
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < most).then_some(n + 1)
        })
        .is_ok()
}

/// A live socket's place in the daemon's count.
pub struct SocketSlot {
    inner: Arc<Inner>,
}

impl Drop for SocketSlot {
    fn drop(&mut self) {
        self.inner.sockets.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A subscription's place in the daemon's count.
pub(crate) struct SubSlot {
    inner: Arc<Inner>,
}

impl Drop for SubSlot {
    fn drop(&mut self) {
        self.inner.subs.fetch_sub(1, Ordering::SeqCst);
    }
}
