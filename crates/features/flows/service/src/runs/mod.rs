//! Flow runs: the engine driven one event at a time per run, every run
//! kept in the store, and the runner called outside the run's lock.
//!
//! An event takes the run's lock, reads the run, applies the event, writes
//! every changed row and the state in one transaction, and puts the actions
//! on the run's outbox; then the lock is released. One caller at a time
//! drains a run's outbox, in order, so the runner sees a run's calls in the
//! order their events committed; a caller that finds a drain under way
//! leaves its actions to it, so nobody waits behind a runner call but the
//! drain that makes it.

mod actions;
mod drive;
mod end;
mod error;
mod pull_request;
mod recover;
mod settings;
mod start;
mod timer;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use chrono::{DateTime, Utc};
use helmsmith_intents_service::IntentService;
use helmsmith_kernel::clock::WallClock;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::flow_run::{FlowRun, RunCopy};
use helmsmith_protocol::ids::{FlowRunId, IntentId};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::engine::{Event, StepEvent, StepRunner};
use crate::rows::runs::{FlowRunRows, RunRead};
use crate::FlowsService;

pub(crate) use self::pull_request::OwnRefs;

pub use self::actions::{
    INTENT_RESOLVED, NOT_A_FAILED_RUN, NOT_RUNNING, NOT_WAITING_ON_A_MERGE, NO_MORE_STEPS,
    STOP_ENDED,
};
use self::drive::Outbox;
pub use self::error::{FlowRunError, RUN_UNREADABLE};
pub(crate) use self::pull_request::CopyDelivery;
pub use self::pull_request::STILL_GOING;
pub use self::recover::Recovered;
pub use self::settings::{AGENTS_AT_ONCE, FLOW_RUN_SETTINGS_KEY};
pub use self::start::FLOW_RUNNING;
pub use crate::engine::NewRun;

/// What flow runs are made of. `flows` and `intents` are used by a run's
/// start; without them a start answers `flow_runs_unavailable`.
pub struct RunParts {
    pub store: Store,
    pub bus: EventBus,
    pub tasks: TaskScope,
    pub clock: Arc<dyn WallClock>,
    pub runner: Arc<dyn StepRunner>,
    pub flows: Option<FlowsService>,
    pub intents: Option<IntentService>,
}

pub(crate) struct Inner {
    pub(crate) parts: RunParts,
    /// One lock per run while an event of it is applied.
    locks: Mutex<HashMap<FlowRunId, Arc<AsyncMutex<()>>>>,
    /// One outbox per run.
    outboxes: Mutex<HashMap<FlowRunId, Arc<Mutex<Outbox>>>>,
    /// The runs whose last commit ended them, until their entries are
    /// forgotten.
    ended: Mutex<HashSet<FlowRunId>>,
    /// Each live run's next wake.
    wakes: Mutex<HashMap<FlowRunId, DateTime<Utc>>>,
    /// Wakes the timer when a wake changes.
    wake: Notify,
    /// Each run's running size as the engine kept it at its last event.
    #[cfg(feature = "test-util")]
    sizes: Mutex<HashMap<FlowRunId, usize>>,
    /// Whether the next `apply` panics, for the catch's test.
    #[cfg(feature = "test-util")]
    panic_next: std::sync::atomic::AtomicBool,
}

/// The runs of flows on this runtime's intents.
#[derive(Clone)]
pub struct FlowRuns {
    inner: Arc<Inner>,
}

impl FlowRuns {
    pub fn new(parts: RunParts) -> Self {
        FlowRuns {
            inner: Arc::new(Inner {
                parts,
                locks: Mutex::default(),
                outboxes: Mutex::default(),
                ended: Mutex::default(),
                wakes: Mutex::default(),
                wake: Notify::new(),
                #[cfg(feature = "test-util")]
                sizes: Mutex::default(),
                #[cfg(feature = "test-util")]
                panic_next: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }

    pub(crate) fn parts(&self) -> &RunParts {
        &self.inner.parts
    }

    /// Where a runner reports its attempts.
    pub fn exits(&self) -> StepExits {
        StepExits {
            inner: Arc::downgrade(&self.inner),
        }
    }

    /// The run `id`; with `nodes`, every step's full output too. A run this
    /// build cannot read answers its unreadable view.
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `Store`.
    pub async fn get(&self, id: FlowRunId, nodes: bool) -> Result<FlowRun, FlowRunError> {
        match self.parts().store.read_run(id).await? {
            None => Err(FlowRunError::RunNotFound(id)),
            Some(read) => self.with_copies(self.view_of(read, nodes)).await,
        }
    }

    /// `run` with its intent's integration copies and the run's branch.
    pub(crate) async fn with_copies(&self, mut run: FlowRun) -> Result<FlowRun, FlowRunError> {
        let Some(intents) = &self.parts().intents else {
            return Ok(run);
        };
        run.copies = intents
            .unit_copies(run.intent_id)
            .await?
            .into_iter()
            .map(|copy| RunCopy {
                name: copy.name,
                branch: copy.branch,
                base: copy.base,
                removed: copy.removed,
                kept: copy.kept,
            })
            .collect();
        run.branch = run.copies.first().map(|copy| copy.branch.clone());
        Ok(run)
    }

    /// The intent's runs, newest first.
    ///
    /// # Errors
    ///
    /// `Store`.
    pub async fn of_intent(&self, intent: IntentId) -> Result<Vec<FlowRun>, FlowRunError> {
        let reads = self.parts().store.runs_of_intent(intent).await?;
        let mut runs = Vec::with_capacity(reads.len());
        for read in reads {
            runs.push(self.with_copies(self.view_of(read, false)).await?);
        }
        Ok(runs)
    }

    /// Runs `check_numbers` (refused `NotRunnable`), writes the run's first
    /// rows (the trigger done) and applies `Event::Ready`.
    ///
    /// # Errors
    ///
    /// `NotRunnable`; `Store`.
    #[cfg(feature = "test-util")]
    pub async fn begin_unchecked(&self, new: NewRun) -> Result<FlowRun, FlowRunError> {
        let lines = crate::engine::check_numbers(new.flow.flow());
        if !lines.is_empty() {
            return Err(FlowRunError::NotRunnable(lines));
        }
        let id = FlowRunId::new();
        self.begin(id, &new).await?;
        self.get(id, false).await
    }

    /// The run's running size as the engine kept it at its last event.
    ///
    /// # Errors
    ///
    /// `RunNotFound` for a run no event of this `FlowRuns` wrote.
    #[cfg(feature = "test-util")]
    pub async fn stored_bytes(&self, id: FlowRunId) -> Result<usize, FlowRunError> {
        self.inner
            .sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .copied()
            .ok_or(FlowRunError::RunNotFound(id))
    }

    /// The run's running size as a rebuild of its stored rows counts it.
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `RunUnreadable`; `Store`.
    #[cfg(feature = "test-util")]
    pub async fn rebuilt_bytes(&self, id: FlowRunId) -> Result<usize, FlowRunError> {
        Ok(self.load(id).await?.stored_bytes)
    }

    /// Remembers the run's running size, for the size's test.
    fn keep_size(&self, id: FlowRunId, bytes: usize) {
        #[cfg(feature = "test-util")]
        self.inner
            .sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, bytes);
        #[cfg(not(feature = "test-util"))]
        let _ = (id, bytes);
    }

    /// The next `apply` panics, for the catch's test.
    #[cfg(feature = "test-util")]
    pub fn panic_next_apply(&self) {
        self.inner
            .panic_next
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the next `apply` panics, once.
    fn take_panic(&self) -> bool {
        #[cfg(feature = "test-util")]
        {
            self.inner
                .panic_next
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        }
        #[cfg(not(feature = "test-util"))]
        {
            false
        }
    }

    /// The lock of run `id`.
    fn lock_of(&self, id: FlowRunId) -> Arc<AsyncMutex<()>> {
        Arc::clone(
            self.inner
                .locks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id)
                .or_default(),
        )
    }

    /// The outbox of run `id`.
    /// Removes the run's lock and outbox from their maps when it has ended,
    /// nobody holds a clone of either (taken under the maps' mutexes), and
    /// its outbox is empty and not draining. A later event of it makes new
    /// ones.
    pub(crate) fn forget_if_idle(&self, id: FlowRunId) {
        let inner = &self.inner;
        let mut ended = inner.ended.lock().unwrap_or_else(PoisonError::into_inner);
        if !ended.contains(&id) {
            return;
        }
        let mut locks = inner.locks.lock().unwrap_or_else(PoisonError::into_inner);
        let mut outboxes = inner
            .outboxes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let lock_idle = locks
            .get(&id)
            .is_none_or(|lock| Arc::strong_count(lock) == 1);
        let outbox_idle = outboxes.get(&id).is_none_or(|outbox| {
            Arc::strong_count(outbox) == 1
                && outbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_idle()
        });
        if lock_idle && outbox_idle {
            locks.remove(&id);
            outboxes.remove(&id);
            ended.remove(&id);
        }
    }

    /// The runs marked ended whose entries are not forgotten yet.
    fn ended_runs(&self) -> Vec<FlowRunId> {
        self.inner
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .copied()
            .collect()
    }

    /// Whether the run's last commit ended it (`true`) or left it live.
    pub(crate) fn mark_ended(&self, id: FlowRunId, ended: bool) {
        let mut set = self
            .inner
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if ended {
            set.insert(id);
        } else {
            set.remove(&id);
        }
    }

    /// How many runs the lock and outbox maps hold, for the tests.
    #[cfg(feature = "test-util")]
    pub fn held_runs(&self) -> (usize, usize) {
        let locks = self
            .inner
            .locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let outboxes = self
            .inner
            .outboxes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        (locks, outboxes)
    }

    fn outbox_of(&self, id: FlowRunId) -> Arc<Mutex<Outbox>> {
        Arc::clone(
            self.inner
                .outboxes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id)
                .or_default(),
        )
    }

    fn view_of(&self, read: RunRead, nodes: bool) -> FlowRun {
        match read {
            RunRead::Stored(stored) => {
                let id = stored.run.id;
                let row = stored.run.clone();
                match crate::engine::Run::rebuild(stored, self.parts().runner.as_ref()) {
                    Ok(run) => view::of_run(&run, nodes),
                    Err(why) => {
                        drive::warn_unreadable(&self.parts().store, id, why);
                        view::of_row(&row)
                    }
                }
            }
            RunRead::Unreadable(raw) => view::of_raw(&raw),
        }
    }
}

/// Where a runner reports what became of its attempts.
#[derive(Clone)]
pub struct StepExits {
    inner: Weak<Inner>,
}

impl StepExits {
    /// The runs it reports to, while they are there.
    pub(crate) fn runs(&self) -> Option<FlowRuns> {
        self.inner.upgrade().map(|inner| FlowRuns { inner })
    }

    /// Applies `event` to the attempt and commits it; then, unless a
    /// delivery of the run is under way (which then delivers them), delivers
    /// the actions it caused before returning, awaiting each runner call
    /// (the start of the next step, say). An event for an attempt that is
    /// not live is dropped and answers Ok. Dropping the future while it
    /// delivers releases the delivery: what was still queued goes out with
    /// the run's next caller, and the runner call under way is not made
    /// again (recovery asks the runner about it after a restart).
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `RunUnreadable`; `Store`; `Unavailable` once the runs
    /// are gone.
    pub async fn report(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
        event: StepEvent,
    ) -> Result<(), FlowRunError> {
        let Some(inner) = self.inner.upgrade() else {
            return Err(FlowRunError::Unavailable);
        };
        let runs = FlowRuns { inner };
        runs.apply_event(
            run,
            Event::Exit {
                step: step.to_owned(),
                attempt,
                event,
            },
        )
        .await
    }
}
