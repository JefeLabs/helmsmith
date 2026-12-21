//! A step runner for tests: it runs nothing, remembers every call in the
//! order it came, and answers as the test told it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use helmsmith_flow_spec::{StepKind, TaskStep};
use helmsmith_protocol::ids::FlowRunId;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use super::{
    AttemptStatus, NotBuilt, Refused, StartReason, StepAction, StepEvent, StepRunner, StepStart,
    AGENT_NOT_BUILT,
};
use crate::runs::StepExits;

#[derive(Default)]
struct Calls {
    started: Vec<(String, u32, String, StartReason)>,
    stopped: Vec<(String, u32)>,
    acted: Vec<(String, u32, StepAction)>,
    calls: Vec<String>,
    not_running: HashSet<String>,
    refused: HashMap<String, String>,
    panics: HashSet<String>,
    statuses: HashMap<(String, u32), AttemptStatus>,
    /// Where its answers to `MergeWork` go.
    exits: Option<StepExits>,
    /// `MergeWork` is only recorded, the merge left owed.
    holds_merges: bool,
    /// `MergeWork` is answered from another task, after `act` returns.
    defers_merges: bool,
}

/// The test's runner.
#[derive(Default)]
pub struct FakeRunner {
    calls: Mutex<Calls>,
    starts: Arc<AsyncMutex<()>>,
    stops: Arc<AsyncMutex<()>>,
    statuses: Arc<AsyncMutex<()>>,
    acts: Arc<AsyncMutex<()>>,
}

fn kind_word(kind: StepKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

impl FakeRunner {
    pub fn new() -> Arc<FakeRunner> {
        Arc::new(FakeRunner::default())
    }

    fn inner(&self) -> MutexGuard<'_, Calls> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every start: step, attempt, input and reason.
    pub fn started(&self) -> Vec<(String, u32, String, StartReason)> {
        self.inner().started.clone()
    }

    /// Every stop: step and attempt.
    pub fn stopped(&self) -> Vec<(String, u32)> {
        self.inner().stopped.clone()
    }

    /// Every action: step, attempt and the action.
    pub fn acted(&self) -> Vec<(String, u32, StepAction)> {
        self.inner().acted.clone()
    }

    /// `runs` refuses steps of `kind` from now on.
    pub fn not_running(&self, kind: StepKind) {
        self.inner().not_running.insert(kind_word(kind));
    }

    /// `start` of `step` answers `Refused` with `message` from now on.
    pub fn refuse_start(&self, step: &str, message: &str) {
        self.inner()
            .refused
            .insert(step.to_owned(), message.to_owned());
    }

    /// `start` of `step` panics from now on, once it is in
    /// [`FakeRunner::calls`].
    pub fn panic_on_start(&self, step: &str) {
        self.inner().panics.insert(step.to_owned());
    }

    /// What `status` answers for the attempt; `Running` when not told.
    pub fn set_status(&self, step: &str, attempt: u32, status: AttemptStatus) {
        self.inner()
            .statuses
            .insert((step.to_owned(), attempt), status);
    }

    /// Every call in the order it reached the runner: `start a 1`,
    /// `stop a 1`, `act a 1 done`, `status a 1`; a `MergeWork` is in
    /// [`FakeRunner::acted`] alone.
    pub fn calls(&self) -> Vec<String> {
        self.inner().calls.clone()
    }

    /// Holds every `start` until the guard is dropped; the call is in
    /// [`FakeRunner::calls`] from its entry.
    pub fn hold_starts(&self) -> OwnedMutexGuard<()> {
        held(&self.starts)
    }

    /// Holds every `stop` the same way.
    pub fn hold_stops(&self) -> OwnedMutexGuard<()> {
        held(&self.stops)
    }

    /// Holds every `status` the same way; it answers what it was told when
    /// it was asked.
    pub fn hold_statuses(&self) -> OwnedMutexGuard<()> {
        held(&self.statuses)
    }

    /// Holds every `act` the same way.
    pub fn hold_acts(&self) -> OwnedMutexGuard<()> {
        held(&self.acts)
    }

    /// Where its `Release` answers to `MergeWork` go.
    pub fn connect(&self, exits: StepExits) {
        self.inner().exits = Some(exits);
    }

    /// From now on `MergeWork` is only recorded (in [`FakeRunner::acted`]),
    /// the merge left owed, for the tests that look at it.
    pub fn hold_merges(&self) {
        self.inner().holds_merges = true;
    }

    /// From now on `MergeWork` is answered with `Release` from another task,
    /// after `act` has returned, as the daemon's runner answers it: no lock
    /// held across a runner call can then hide behind an answer made inline.
    pub fn deferred(&self) {
        self.inner().defers_merges = true;
    }
}

/// The guard of a lock no one else holds yet.
fn held(lock: &Arc<AsyncMutex<()>>) -> OwnedMutexGuard<()> {
    match Arc::clone(lock).try_lock_owned() {
        Ok(guard) => guard,
        Err(e) => panic!("the runner is held already: {e}"),
    }
}

#[async_trait]
impl StepRunner for FakeRunner {
    fn runs(&self, step: &TaskStep) -> Result<(), NotBuilt> {
        if self.inner().not_running.contains(&kind_word(step.kind())) {
            return Err(NotBuilt {
                message: AGENT_NOT_BUILT,
            });
        }
        Ok(())
    }

    async fn start(&self, start: StepStart) -> Result<(), Refused> {
        let panics = {
            let mut calls = self.inner();
            calls
                .calls
                .push(format!("start {} {}", start.step.id, start.attempt));
            calls.panics.contains(&start.step.id)
        };
        assert!(!panics, "the runner stopped on purpose, for a test");
        let _held = self.starts.lock().await;
        let mut calls = self.inner();
        calls.started.push((
            start.step.id.clone(),
            start.attempt,
            start.input.clone(),
            start.reason.clone(),
        ));
        match calls.refused.get(&start.step.id) {
            Some(message) => Err(Refused {
                message: message.clone(),
            }),
            None => {
                // Started, it runs: `status` says so from now on.
                calls.statuses.insert(
                    (start.step.id.clone(), start.attempt),
                    AttemptStatus::Running,
                );
                Ok(())
            }
        }
    }

    async fn stop(&self, _run: FlowRunId, step: &str, attempt: u32) {
        self.inner().calls.push(format!("stop {step} {attempt}"));
        let _held = self.stops.lock().await;
        self.inner().stopped.push((step.to_owned(), attempt));
    }

    async fn status(&self, _run: FlowRunId, step: &str, attempt: u32) -> AttemptStatus {
        let status = {
            let mut calls = self.inner();
            calls.calls.push(format!("status {step} {attempt}"));
            calls
                .statuses
                .get(&(step.to_owned(), attempt))
                .cloned()
                .unwrap_or(AttemptStatus::Running)
        };
        let _held = self.statuses.lock().await;
        status
    }

    async fn act(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
        action: StepAction,
    ) -> Result<(), Refused> {
        // The merge an agent step's success owes is the runner's own work, read
        // through `acted`: the call log keeps the person's actions.
        let word = match action {
            StepAction::Done => Some("done"),
            StepAction::Again => Some("again"),
            StepAction::Merge(_) => Some("merge"),
            StepAction::Decide(_) => Some("decide"),
            StepAction::MergeWork => None,
        };
        if let Some(word) = word {
            self.inner()
                .calls
                .push(format!("act {step} {attempt} {word}"));
        }
        let _held = self.acts.lock().await;
        let (release, deferred) = {
            let mut calls = self.inner();
            calls.acted.push((step.to_owned(), attempt, action));
            let answers = action == StepAction::MergeWork && !calls.holds_merges;
            (
                answers.then(|| calls.exits.clone()).flatten(),
                calls.defers_merges,
            )
        };
        if let (Some(exits), true) = (release.clone(), deferred) {
            let step = step.to_owned();
            tokio::spawn(async move {
                let _ = exits.report(run, &step, attempt, StepEvent::Release).await;
            });
            return Ok(());
        }
        // Merged at once: its `Release` is applied before `act` returns, so a
        // test reads the next step started. It is applied while the run's
        // drain holds its claim, which then delivers what it asked for: no
        // lock of the run is held here.
        if let Some(exits) = release {
            let _ = exits.report(run, step, attempt, StepEvent::Release).await;
        }
        Ok(())
    }
}
