//! The clock's part in runs: each live run's next wake (a time limit or a
//! retry), kept in memory and updated after each event, and the timer that
//! sleeps toward the earliest, at most 60 seconds at a time (the monotonic
//! clock stops while the computer sleeps), then applies a tick to every run
//! with something due.

use std::sync::PoisonError;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::ids::FlowRunId;

use super::{FlowRunError, FlowRuns};
use crate::engine::Event;

/// The timer's longest sleep.
pub(crate) const MAX_TIMER_SLEEP: Duration = Duration::from_secs(60);
/// How long after a tick the store could not apply it is tried again.
const STORE_RETRY: TimeDelta = TimeDelta::seconds(60);

impl FlowRuns {
    /// The earliest time a live run has something to do: a time limit or a
    /// retry.
    pub fn next_wake(&self) -> Option<DateTime<Utc>> {
        self.inner
            .wakes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .min()
            .copied()
    }

    /// Records run `id`'s next wake (none to forget it), and wakes the
    /// timer to look again.
    pub(crate) fn set_wake(&self, id: FlowRunId, at: Option<DateTime<Utc>>) {
        {
            let mut wakes = self
                .inner
                .wakes
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match at {
                Some(at) => wakes.insert(id, at),
                None => wakes.remove(&id),
            };
        }
        self.inner.wake.notify_one();
    }

    /// The runs whose outbox a drain left holding items when it was
    /// dropped midway.
    fn stranded(&self) -> Vec<FlowRunId> {
        self.inner
            .outboxes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, outbox)| {
                outbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_stranded()
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Delivers every outbox a drain left stranded, then applies
    /// `Event::Tick` to every run with something due by the clock's now. A
    /// run that cannot be read has its wake forgotten; one whose tick fails
    /// otherwise (the store) is looked at again a minute on.
    pub async fn fire_due(&self) {
        for id in self.stranded() {
            self.deliver(id).await;
        }
        let now = self.parts().clock.now();
        let due: Vec<FlowRunId> = self
            .inner
            .wakes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            if let Err(e) = self.apply_event(id, Event::Tick).await {
                tracing::warn!(run_id = %id, code = e.code(), "a run's due time could not be applied");
                match e {
                    // A run that cannot be taken up has nothing due here.
                    FlowRunError::RunUnreadable | FlowRunError::RunNotFound(_) => {
                        self.set_wake(id, None);
                    }
                    // Nothing of the tick was written: what was due is
                    // looked at again a while on, not at once while the
                    // store fails.
                    _ => self.set_wake(id, Some(now + STORE_RETRY)),
                }
            }
        }
        for id in self.ended_runs() {
            self.forget_if_idle(id);
        }
    }

    /// The timer: sleeps toward `next_wake` (at most 60 s at a time), then
    /// calls `fire_due`; a change of any run wakes it to look again. Ends
    /// with the task scope.
    ///
    /// Its waiting is not one of the scope's tasks, so a run that waits
    /// (for a retry, say) never keeps the daemon from its idle exit; each
    /// `fire_due` runs as one while it works. A wake that came due while the
    /// daemon was down fires when it starts again ([`FlowRuns::recover`]).
    pub fn spawn_timer(&self) {
        let runs = self.clone();
        let cancel = self.parts().tasks.child_token();
        tokio::spawn(async move {
            loop {
                let changed = runs.inner.wake.notified();
                let wait = if runs.stranded().is_empty() {
                    runs.next_wake().map_or(MAX_TIMER_SLEEP, |at| {
                        (at - runs.parts().clock.now())
                            .to_std()
                            .unwrap_or(Duration::ZERO)
                            .min(MAX_TIMER_SLEEP)
                    })
                } else {
                    Duration::ZERO
                };
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = changed => {}
                    () = tokio::time::sleep(wait) => {
                        let firing = runs.clone();
                        let fired = runs.parts().tasks.spawn(async move { firing.fire_due().await });
                        if fired.await.is_err() {
                            tracing::warn!("the flow runs' timer could not apply what was due");
                        }
                    }
                }
            }
        });
    }
}
