//! The one path every event of a run takes, and the delivery of what it
//! asks of the runner. The run's lock covers reading and writing its rows
//! only: it is never held while the runner is called.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, PoisonError};

use helmsmith_kernel::store::{Store, MAX_WARNED_ROWS};
use helmsmith_protocol::flow_run::RunState;
use helmsmith_protocol::ids::FlowRunId;

use super::{FlowRunError, FlowRuns};
use crate::engine::{
    self, apply, state_json, wake_of, Action, Ctx, EngineError, Event, Refused, Run, StepAction,
    StepEvent, Unreadable,
};
use crate::rows::runs::{FlowRunRows, RunRead, RunWrite, StepRow};
use helmsmith_protocol::event::EventKind;
use tokio::sync::oneshot;

/// A run's agents at once until the setting is read.
pub(crate) const DEFAULT_AGENTS_AT_ONCE: u32 = 4;

/// What waits to reach the runner.
pub(crate) enum Outgoing {
    /// An action, with the run's version its attempt row was written with.
    Action(Action, u64),
    /// A person's action on an attempt, its answer sent back to the route
    /// that asked.
    Act {
        step: String,
        attempt: u32,
        action: StepAction,
        answer: oneshot::Sender<Result<(), Refused>>,
    },
}

/// A run's outbox: what waits to reach the runner, in commit order, and
/// whether a caller is draining it.
#[derive(Default)]
pub(crate) struct Outbox {
    queue: VecDeque<Outgoing>,
    draining: bool,
    /// A drain was dropped holding items: the next tick delivers them.
    stranded: bool,
}

impl Outbox {
    /// Nothing queued and nobody draining.
    pub(crate) fn is_idle(&self) -> bool {
        self.queue.is_empty() && !self.draining
    }

    /// Left holding items by a drain that was dropped midway.
    pub(crate) fn is_stranded(&self) -> bool {
        self.stranded
    }
}

/// Warns once, by its id and the kind alone, that a stored run cannot be
/// taken up by this build.
pub(crate) fn warn_unreadable(store: &Store, id: FlowRunId, why: Unreadable) {
    if store
        .unreadable_flow_runs()
        .first_sight(&id.to_string(), MAX_WARNED_ROWS)
    {
        tracing::warn!(run_id = %id, code = why.code(), "a stored flow run cannot be read");
    }
}

/// Whether a run in `state` is live.
fn is_live(state: RunState) -> bool {
    matches!(state, RunState::Running | RunState::NeedsYou)
}

/// The step an event is about, for a failure's note, and the attempt it
/// says ended.
fn ended_by(event: &Event) -> (String, Option<u32>) {
    match event {
        Event::Exit {
            step,
            attempt,
            event: StepEvent::Exited(_),
        }
        | Event::Refused { step, attempt, .. } => (step.clone(), Some(*attempt)),
        Event::Exit { step, .. } => (step.clone(), None),
        Event::RetryFrom { step } | Event::Again { step } | Event::Decide { step, .. } => {
            (step.clone(), None)
        }
        Event::Ready | Event::Tick | Event::Stop | Event::Recover(_) => (String::new(), None),
    }
}

impl FlowRuns {
    /// What `apply` reads from outside now: the clock, and the setting (its
    /// default when it cannot be read).
    pub(crate) async fn ctx(&self) -> Ctx {
        let agents_at_once = self
            .settings()
            .await
            .map_or(DEFAULT_AGENTS_AT_ONCE, |settings| settings.agents_at_once);
        Ctx {
            now: self.parts().clock.now(),
            agents_at_once,
        }
    }

    /// The run's first write (the trigger done), then its first arrivals
    /// run: a run begun with none of the start's checks, for tests.
    #[cfg(feature = "test-util")]
    pub(crate) async fn begin(
        &self,
        id: FlowRunId,
        new: &crate::engine::NewRun,
    ) -> Result<(), FlowRunError> {
        let run = crate::engine::first_run(id, new, self.parts().clock.now());
        {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            self.write(&run).await?;
            if run.ended() {
                self.publish(&run).await;
            }
        }
        self.apply_event(id, Event::Ready).await
    }

    /// Applies `event` to run `id` and commits it, then delivers what it
    /// asked for unless a delivery of the run is under way.
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `RunUnreadable`; `Store`.
    pub(crate) async fn apply_event(
        &self,
        id: FlowRunId,
        event: Event,
    ) -> Result<(), FlowRunError> {
        {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            let run = self.load(id).await?;
            self.commit(run, event).await?;
        }
        self.deliver(id).await;
        Ok(())
    }

    /// The run read for an event: `RunUnreadable` when this build cannot
    /// take it up.
    pub(crate) async fn load(&self, id: FlowRunId) -> Result<Run, FlowRunError> {
        let store = &self.parts().store;
        match store.read_run(id).await? {
            None => Err(FlowRunError::RunNotFound(id)),
            Some(RunRead::Unreadable(_)) => {
                warn_unreadable(store, id, Unreadable::Row);
                Err(FlowRunError::RunUnreadable)
            }
            Some(RunRead::Stored(stored)) => {
                let run = Run::rebuild(stored, self.parts().runner.as_ref()).map_err(|why| {
                    warn_unreadable(store, id, why);
                    FlowRunError::RunUnreadable
                })?;
                // A refused action on an ended run leaves entries the next
                // tick forgets.
                if !is_live(run.row.state) {
                    self.mark_ended(id, true);
                }
                Ok(run)
            }
        }
    }

    /// Writes what the last event changed: the run's row, its changed step
    /// rows and the whole state, in one transaction.
    async fn write(&self, run: &Run) -> Result<(), FlowRunError> {
        let steps: Vec<StepRow> = run
            .steps
            .iter()
            .filter(|r| run.changed.contains(&(r.step_id.clone(), r.attempt)))
            .cloned()
            .collect();
        let state = state_json(&run.state, &run.book);
        self.parts()
            .store
            .save_run(RunWrite {
                run: &run.row,
                steps: &steps,
                state_json: &state,
            })
            .await?;
        Ok(())
    }

    /// Applies `event` to `run`, read under its lock (which the caller
    /// holds), commits what changed, and puts its actions on the outbox. An
    /// event for an attempt that is not live is dropped; a panic inside the
    /// engine fails the run with its code and records nothing of the event.
    pub(crate) async fn commit(&self, mut run: Run, event: Event) -> Result<(), FlowRunError> {
        let id = run.row.id;
        let working = matches!(
            event,
            Event::Exit {
                event: StepEvent::Working { .. },
                ..
            }
        );
        if let Event::Exit { step, attempt, .. } | Event::Refused { step, attempt, .. } = &event {
            if !working && !run.is_live_attempt(step, *attempt) {
                tracing::debug!(run_id = %id, step = %step, attempt, "exit dropped: not the step's live attempt");
                return Ok(());
            }
        }
        let ctx = self.ctx().await;
        let before = run.row.version;
        let was_live = is_live(run.row.state);
        let (step, ended) = ended_by(&event);
        let panics = self.take_panic();
        let mut working = run.clone();
        let applied = catch_unwind(AssertUnwindSafe(|| {
            if panics {
                panic!("the engine stopped on purpose, for a test");
            }
            apply(&mut working, event, &ctx)
        }));
        let actions = match applied {
            Ok(actions) => {
                run = working;
                actions
            }
            Err(_) => {
                tracing::error!(run_id = %id, code = EngineError::Panic.code(), "the engine stopped on an error");
                engine::fail_run(&mut run, EngineError::Panic, &step, ended, &ctx);
                Vec::new()
            }
        };
        if run.row.version == before {
            return Ok(());
        }
        self.write(&run).await?;
        self.keep_size(id, run.stored_bytes);
        self.set_wake(id, wake_of(&run));
        self.publish(&run).await;
        let live = is_live(run.row.state);
        self.mark_ended(id, !live);
        if was_live && !live {
            self.after_end(id, run.row.intent_id, run.row.state);
        }
        let outbox = self.outbox_of(id);
        let mut outbox = outbox.lock().unwrap_or_else(PoisonError::into_inner);
        for action in actions {
            let version = match &action {
                Action::Start(start) => run
                    .row_of(&start.step.id, start.attempt)
                    .map_or(run.row.version, |r| r.version),
                Action::Act { step, attempt, .. } => run
                    .row_of(step, *attempt)
                    .map_or(run.row.version, |r| r.version),
                Action::Stop { .. } => run.row.version,
            };
            outbox.queue.push_back(Outgoing::Action(action, version));
        }
        Ok(())
    }

    /// Publishes the run as it is now (without its steps' full outputs),
    /// after a commit and under the run's lock, so in commit order.
    pub(crate) async fn publish(&self, run: &Run) {
        let view = match self.with_copies(super::view::of_run(run, false)).await {
            Ok(view) => view,
            Err(_) => super::view::of_run(run, false),
        };
        self.parts().bus.publish(EventKind::FlowRunUpdated {
            run: Box::new(view),
        });
    }

    /// Puts a person's action on the run's outbox, behind what is there; the
    /// caller holds the run's lock.
    pub(crate) fn push_act(
        &self,
        id: FlowRunId,
        step: &str,
        attempt: u32,
        action: StepAction,
    ) -> oneshot::Receiver<Result<(), Refused>> {
        let (answer, answered) = oneshot::channel();
        let outbox = self.outbox_of(id);
        outbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .queue
            .push_back(Outgoing::Act {
                step: step.to_owned(),
                attempt,
                action,
                answer,
            });
        answered
    }

    /// Puts the stops of `stops` on the run's outbox; the caller holds the
    /// run's lock.
    pub(crate) fn push_stops(&self, id: FlowRunId, stops: Vec<(String, u32)>) {
        let outbox = self.outbox_of(id);
        let mut outbox = outbox.lock().unwrap_or_else(PoisonError::into_inner);
        for (step, attempt) in stops {
            outbox
                .queue
                .push_back(Outgoing::Action(Action::Stop { step, attempt }, 0));
        }
    }

    /// Delivers the run's outbox, in order, unless another caller is: one
    /// caller at a time drains it, with no lock of the run held. A drain
    /// dropped before it ends, or one whose runner call panics, releases
    /// its claim: what was still queued is delivered by the run's next
    /// caller, and the call under way is not made again.
    pub(crate) async fn deliver(&self, id: FlowRunId) {
        {
            let outbox = self.outbox_of(id);
            let Some(mut draining) = Draining::claim(&outbox, &self.inner.wake) else {
                return;
            };
            while let Some(item) = draining.next() {
                self.call_runner(id, item).await;
            }
        }
        self.forget_if_idle(id);
    }

    async fn call_runner(&self, id: FlowRunId, item: Outgoing) {
        let runner = &self.parts().runner;
        match item {
            Outgoing::Action(Action::Start(start), version) => {
                let (step, attempt) = (start.step.id.clone(), start.attempt);
                if let Err(refused) = runner.start(*start).await {
                    self.refused(id, step, attempt, version, refused.message)
                        .await;
                }
            }
            Outgoing::Act {
                step,
                attempt,
                action,
                answer,
            } => {
                let answered = runner.act(id, &step, attempt, action).await;
                // The route that asked may have gone; its answer then goes nowhere.
                let _ = answer.send(answered);
            }
            Outgoing::Action(
                Action::Act {
                    step,
                    attempt,
                    action,
                },
                _,
            ) => self.engine_act(id, &step, attempt, action).await,
            Outgoing::Action(Action::Stop { step, attempt }, _) => {
                runner.stop(id, &step, attempt).await;
                let lock = self.lock_of(id);
                let _held = lock.lock().await;
                if let Err(e) = self.parts().store.clear_stop_owed(id, &step, attempt).await {
                    tracing::warn!(run_id = %id, step = %step, attempt, class = e.class(), "a stop sent could not be marked");
                }
            }
        }
    }

    /// An action the engine itself asked of the runner (the merge an agent
    /// step's success owes): nothing waits on its answer, so a refusal is
    /// logged by its attempt alone.
    async fn engine_act(&self, id: FlowRunId, step: &str, attempt: u32, action: StepAction) {
        if self
            .parts()
            .runner
            .act(id, step, attempt, action)
            .await
            .is_err()
        {
            tracing::warn!(run_id = %id, attempt, "the runner turned down an action the run asked of it");
        }
    }

    /// A start the runner refused: applied as `Event::Refused` only while
    /// the run is live and the attempt's row is as the start committed it;
    /// else discarded.
    async fn refused(
        &self,
        id: FlowRunId,
        step: String,
        attempt: u32,
        version: u64,
        message: String,
    ) {
        let lock = self.lock_of(id);
        let _held = lock.lock().await;
        let run = match self.load(id).await {
            Ok(run) if still_as_started(&run, &step, attempt, version) => run,
            Ok(_) | Err(_) => {
                tracing::debug!(run_id = %id, step = %step, attempt, "start refusal discarded");
                return;
            }
        };
        let event = Event::Refused {
            step: step.clone(),
            attempt,
            message,
        };
        if let Err(e) = self.commit(run, event).await {
            tracing::error!(run_id = %id, step = %step, attempt, code = e.code(), "a refused start could not be recorded");
        }
    }
}

/// Whether the run is live and the attempt's row is as the start of
/// `version` committed it.
fn still_as_started(run: &Run, step: &str, attempt: u32, version: u64) -> bool {
    !run.ended()
        && run.is_live_attempt(step, attempt)
        && run.row_of(step, attempt).map(|r| r.version) == Some(version)
}

/// A caller's claim on a run's outbox, released when it is dropped: when
/// the outbox is empty, or when the drain is dropped or panics part way.
struct Draining<'a> {
    outbox: &'a Mutex<Outbox>,
    /// Wakes the timer when the claim is dropped holding items.
    wake: &'a tokio::sync::Notify,
    /// Whether the claim is still this caller's to release.
    held: bool,
}

impl<'a> Draining<'a> {
    /// Claims the outbox (`draining` false to true); none when another
    /// caller holds it.
    fn claim(outbox: &'a Mutex<Outbox>, wake: &'a tokio::sync::Notify) -> Option<Self> {
        let mut inside = outbox.lock().unwrap_or_else(PoisonError::into_inner);
        if inside.draining {
            return None;
        }
        inside.draining = true;
        inside.stranded = false;
        Some(Draining {
            outbox,
            wake,
            held: true,
        })
    }

    /// The next item; or, with none, the claim released, under the same
    /// lock, so an item queued after it finds no drain and starts one.
    fn next(&mut self) -> Option<Outgoing> {
        let mut inside = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        let next = inside.queue.pop_front();
        if next.is_none() {
            inside.draining = false;
            // Released here: a later drop must not release another
            // caller's claim.
            self.held = false;
        }
        next
    }
}

impl Drop for Draining<'_> {
    fn drop(&mut self) {
        if self.held {
            let stranded = {
                let mut inside = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
                inside.draining = false;
                inside.stranded = !inside.queue.is_empty();
                inside.stranded
            };
            // Dropped or panicked midway: the timer delivers what is left.
            if stranded {
                self.wake.notify_one();
            }
        }
    }
}
