//! The engine: flow-spec's router run on events, over a run's rows and
//! state. [`apply`] takes one event (a step's exit, a refused start, the
//! arrivals made ready) and changes the run's rows and state: it runs the
//! steps the engine runs itself (trigger, gate, transform) and asks for
//! every other step to be started or stopped through a [`StepRunner`]. It
//! is pure: no I/O, no store, no clock of its own (time comes in through
//! [`Ctx`]), no task.
//!
//! Where this differs from flow-spec's own runtime, on purpose:
//! - **An exit is applied one at a time**, in the order they arrive, so
//!   `$.output` under fan-out is the output of the step whose exit was
//!   applied last, where flow-spec calls it nondeterministic.
//! - **A step's input is made when the step is reached** and kept with
//!   its arrival, so a step that starts later (behind a running step, held
//!   by a failure, after a restart) gets the input of its own arrival.
//! - **A failure holds new starts:** once a branch fails the run, no new
//!   step starts; running steps finish and their exits are routed.
//! - **An error turned into a success by `onError: continue`** counts as a
//!   completion for a join, so a join after it does not wait for ever.
//! - **An agent step's work is merged into the run's branch only once its
//!   success is accepted**: its output is checked by its contract, then held
//!   on its row while the runner merges (`StepAction::MergeWork`); `Release`
//!   records the success and routes it. A conflict is the error
//!   `MergeConflict` only when an error edge names it, an error edge takes
//!   every error, or `onError` is `continue`; otherwise the step waits on the
//!   person, its output held. A retry or a fallback never takes a conflict.
//! - **`onError: continue` of an agent step** leaves its work on the step's
//!   own branch, unmerged, with a note on its row saying so.
//! - **Approvals** (the `approval` tag), where flow-spec adds a synthetic
//!   approval step after the tagged one:
//!   - the step's work's error exits route by the step's own error edges
//!     (flow-spec moves them to its approval step, where the work's error
//!     then has no edge); a success is checked by its contract before it
//!     waits on the person;
//!   - an agent step's work is merged only once it is approved; a reject,
//!     or the deadline, merges nothing;
//!   - the reject counter is `$.attempts[<step>]` (flow-spec's is the
//!     synthetic `<step>__approval`), so a gate with the tag shares one
//!     counter for its own rejects and its approval's, where flow-spec keeps
//!     two;
//!   - a reject's reason is the person's guidance, or `The person turned
//!     this down.` (flow-spec's is `rejected by reviewer`), the guidance kept
//!     in the payload's `steering` too;
//! - **An agent step's text output** is cut at 256,000 characters with
//!   flow-spec's marker, where flow-spec caps only the evidence in `$.nodes`,
//!   at 262,144 UTF-16 units, and never the output it relays.
//! - **The flow's numbers** are refused before a run starts outside these
//!   ranges, where flow-spec bounds none of them (each a refusal flow-spec
//!   does not make; see [`check_numbers`]):
//!   - `timeout`: a whole number of milliseconds from 1 to 2,592,000,000
//!     (30 days);
//!   - `retry.maxAttempts` and a reject edge's `maxAttempts`: a whole
//!     number from 1 to 1,000;
//!   - `backoff.ms`, `backoff.baseMs` and `backoff.maxMs`: a whole number
//!     from 0 to 2,592,000,000;
//!   - `backoff.multiplier`: a finite number from 1 to 100;
//!   - `joinStrategy.nOfM`: a whole number from 1 to 1,000;
//!   - `approval.slaMs`: a whole number from 1 to 2,592,000,000 (30 days).

mod core;
mod end;
mod node_io;
mod not_built;
mod numbers;
mod policy;
pub(crate) mod router;
pub(crate) mod run;
mod size;
mod steps;

#[cfg(feature = "test-util")]
mod fake;
#[cfg(feature = "test-util")]
pub use fake::FakeRunner;

#[cfg(any(test, feature = "test-util"))]
pub mod testing;

#[cfg(test)]
mod tests;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_flow_spec::check::CheckedFlow;
use helmsmith_flow_spec::run::RejectionPayload;
use helmsmith_flow_spec::{StepKind, TaskStep};
use helmsmith_protocol::flow_run::{MergeHow, NeedsYouReason, StepDecision};
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) use self::core::{held_on_approval, state_json};
pub use self::not_built::not_built;
pub use self::numbers::check_numbers;
pub(crate) use self::run::{step_states, wake_of, Run, Unreadable};
pub use self::size::preview;

/// How an attempt of a step ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepExit {
    Success {
        output: String,
    },
    Error {
        name: String,
        message: Option<String>,
    },
}

/// What a runner reports of an attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEvent {
    Exited(StepExit),
    /// The attempt waits on the person.
    NeedsYou {
        reason: NeedsYouReason,
        message: String,
    },
    /// The attempt runs again after waiting on the person.
    Resumed,
    /// A held attempt goes on: its held output, checked when it was held,
    /// is its success.
    Release,
    /// The attempt's own turn began: an agent step's time limit is armed.
    TurnBegan,
    /// The merge owed met a conflict (or a copy with changes, or a merge left
    /// unfinished): the output stays held on the row, and the step's routing
    /// decides whether it is the error `MergeConflict` or waits on the person.
    /// `merged` names the repositories merged before it, which stay merged.
    Conflict {
        message: String,
        merged: Vec<String>,
    },
    /// The attempt's step intent, and its agent once made: written on its
    /// row whatever its state (a short first turn can end before the agent
    /// is told made), with nothing else changed and the row's version kept.
    Working {
        intent_id: IntentId,
        agent_id: Option<AgentId>,
    },
}

/// Where an attempt is, as its runner knows it after a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptStatus {
    NotStarted,
    Running,
    NeedsYou {
        reason: NeedsYouReason,
        message: String,
    },
    Exited(StepExit),
}

/// Why an attempt starts, for the runner's first words to its agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartReason {
    First,
    /// A try again after an error exit: the error's name.
    Retry {
        after: String,
    },
    /// The work came back from a step that turned it down.
    SentBack {
        payload: RejectionPayload,
    },
    /// "Run step again", or Retry from this step.
    Again,
}

/// One attempt to start.
#[derive(Debug, Clone, PartialEq)]
pub struct StepStart {
    pub run_id: FlowRunId,
    pub intent_id: IntentId,
    pub flow_id: String,
    pub step: TaskStep,
    pub attempt: u32,
    pub input: String,
    pub reason: StartReason,
    /// The run's guidance (`$.steering`), each entry as the person gave it.
    pub guidance: Vec<String>,
}

/// A person's action on an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepAction {
    Done,
    Again,
    Merge(MergeHow),
    /// Merge the attempt's work into the run's branch: its success was
    /// accepted. Answered by `Release`, `Conflict` or the error
    /// `MergeRefused`.
    MergeWork,
    /// The person's answer to a publish step's public question.
    Decide(StepDecision),
}

/// Why a runner does not run a kind of step, in a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotBuilt {
    pub message: &'static str,
}

/// Why a runner turned a start or an action down, in a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub message: String,
}

/// What runs the steps the engine does not run itself: one attempt at a
/// time, keyed by run, step and attempt.
#[async_trait]
pub trait StepRunner: Send + Sync {
    /// Whether this runner runs `step`; asked of every step the engine does
    /// not run itself, before a run starts.
    ///
    /// # Errors
    ///
    /// [`NotBuilt`] with its sentence when it does not.
    fn runs(&self, step: &TaskStep) -> Result<(), NotBuilt>;

    /// Starts one attempt and returns once it is under way; its end comes
    /// through `StepExits::report`, which may be called at any time, from
    /// inside a call too. A second start of the same attempt starts
    /// nothing. The engine calls `start`, `stop` and `act` with the run's
    /// lock released, one at a time per run, in the order the events and
    /// actions that asked for them were committed (`act` included, through
    /// the outbox): a `stop` never comes before its attempt's `start`.
    /// `status` is asked with the lock released too.
    ///
    /// # Errors
    ///
    /// [`Refused`] with its sentence when the attempt cannot start.
    async fn start(&self, start: StepStart) -> Result<(), Refused>;

    /// Ends the attempt's work; no exit is reported for it after this.
    /// Idempotent: a stop sent again after a restart does nothing more.
    async fn stop(&self, run: FlowRunId, step: &str, attempt: u32);

    /// Where the attempt is, asked at a restart.
    async fn status(&self, run: FlowRunId, step: &str, attempt: u32) -> AttemptStatus;

    /// A person's action on the attempt (Step done, Run step again, a
    /// merge).
    ///
    /// # Errors
    ///
    /// [`Refused`] with its sentence when the runner turns it down.
    async fn act(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
        action: StepAction,
    ) -> Result<(), Refused>;

    /// The run `run` ended: whatever the runner keeps of its attempts may
    /// go. A later start of it (a Retry) keeps what it needs again.
    fn forget(&self, _run: FlowRunId) {}
}

/// The sentence of an agent step this build does not run yet.
pub const AGENT_NOT_BUILT: &str = "Agent steps are not run by this Helmsmith yet.";
/// The sentence of a publish step this build does not run yet.
pub const PUBLISH_NOT_BUILT: &str = "Publish steps are not run by this Helmsmith yet.";
/// What a runner that runs nothing answers a start or an action.
pub(crate) const RUNS_NOTHING: &str = "This Helmsmith does not run this step yet.";
/// The sentence of a publish step other than `push-and-open-pr`.
pub const PUBLISH_ACTION_NOT_BUILT: &str =
    "Publish steps other than push-and-open-pr are not run by this Helmsmith yet.";

/// The daemon's runner until agents and publish run. `runs` refuses every
/// kind it is asked about (the engine runs trigger, gate and transform
/// itself; flow-spec's table already refuses tool, script and subflow);
/// [`not_built`] turns the refusals of `agent` and `publish` into its
/// lines. `start` answers `Refused`, `act` `Refused`, `status`
/// `NotStarted`.
pub struct NotBuiltYet;

#[async_trait]
impl StepRunner for NotBuiltYet {
    fn runs(&self, step: &TaskStep) -> Result<(), NotBuilt> {
        Err(NotBuilt {
            message: match step.kind() {
                StepKind::Agent => AGENT_NOT_BUILT,
                StepKind::Publish => PUBLISH_NOT_BUILT,
                StepKind::Tool
                | StepKind::Script
                | StepKind::Transform
                | StepKind::Gate
                | StepKind::Subflow
                | StepKind::Trigger => RUNS_NOTHING,
            },
        })
    }

    async fn start(&self, _start: StepStart) -> Result<(), Refused> {
        Err(Refused {
            message: RUNS_NOTHING.to_owned(),
        })
    }

    async fn stop(&self, _run: FlowRunId, _step: &str, _attempt: u32) {}

    async fn status(&self, _run: FlowRunId, _step: &str, _attempt: u32) -> AttemptStatus {
        AttemptStatus::NotStarted
    }

    async fn act(
        &self,
        _run: FlowRunId,
        _step: &str,
        _attempt: u32,
        _action: StepAction,
    ) -> Result<(), Refused> {
        Err(Refused {
            message: RUNS_NOTHING.to_owned(),
        })
    }
}

/// What `apply` needs from outside: the time, and the run's limit of
/// agents at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ctx {
    pub now: DateTime<Utc>,
    pub agents_at_once: u32,
}

/// A run to begin, once every check of the start has passed.
#[derive(Debug, Clone)]
pub struct NewRun {
    pub intent_id: IntentId,
    pub goal_id: Option<String>,
    pub flow_id: String,
    pub revision: String,
    pub flow: CheckedFlow,
    /// `$.input`.
    pub input: Value,
    /// The trigger's output, which a first step without an input mapping
    /// receives.
    pub trigger_output: String,
}

/// One thing that happened to a run.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// What the runner reported of an attempt.
    Exit {
        step: String,
        attempt: u32,
        event: StepEvent,
    },
    /// The runner refused to start an attempt.
    Refused {
        step: String,
        attempt: u32,
        message: String,
    },
    /// Runs what the run has made ready: sent after the first write, and by
    /// recovery.
    Ready,
    /// The clock moved: every time limit and retry due by now.
    Tick,
    /// The person stopped the run: every live attempt ended and its stop
    /// owed, nothing more started.
    Stop,
    /// Retry from `step` on a failed run: the step's next attempt, the held
    /// steps released, the run running again.
    RetryFrom { step: String },
    /// "Run step again": the step's live attempt ended (its stop owed) and
    /// its next one started.
    Again { step: String },
    /// The person's decision on a step waiting on its approval: its guidance
    /// by field, checked already against the fields the approval asks.
    Decide {
        step: String,
        decision: StepDecision,
        steering: std::collections::BTreeMap<String, String>,
    },
    /// The daemon started again: what the runner said of each live attempt
    /// (step, attempt, status). An attempt it never started starts again
    /// with the input it was given; one that runs or needs the person is
    /// kept, its state set to match; one that exited has its exit applied.
    /// Then what the run had made ready runs.
    Recover(Vec<(String, u32, AttemptStatus)>),
}

/// What the runner must do, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Start(Box<StepStart>),
    Stop {
        step: String,
        attempt: u32,
    },
    /// The runner's part of an attempt the engine asks for itself.
    Act {
        step: String,
        attempt: u32,
        action: StepAction,
    },
}

/// The start of a 201st execution fails the run instead.
pub(crate) const MAX_EXECUTIONS: u32 = 200;
/// Everything stored for a run: its state and its step rows' texts,
/// together.
pub(crate) const MAX_STORED_BYTES: usize = 8 * 1024 * 1024;

/// An error inside the engine, which fails the run with its code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// A `js` expression was reached.
    ExpressionJs,
    /// A step the flow lacks was named.
    UnknownStep(String),
    /// A deadline past what a time can hold.
    TimeOverflow,
    /// `apply` panicked.
    Panic,
}

impl EngineError {
    /// The fixed code the run's failure names.
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::ExpressionJs => "expression_js",
            EngineError::UnknownStep(_) => "unknown_step",
            EngineError::TimeOverflow => "time_overflow",
            EngineError::Panic => "panic",
        }
    }

    /// The run's failure it makes.
    pub fn failure(&self) -> String {
        format!("The run stopped on an error in Helmsmith: {}.", self.code())
    }
}

/// Applies one event: changes `run`'s rows and state, runs the steps the
/// engine runs itself, and answers what the runner must start or stop, in
/// order. An event for an attempt that is not live, or for a step id the
/// flow lacks, changes nothing and answers no action; but `Working`, which
/// writes its attempt's ids whatever the attempt's or the run's state. Sets
/// `run.row.version` one higher, and every row it writes to that version,
/// when it changes anything.
pub(crate) fn apply(run: &mut Run, event: Event, ctx: &Ctx) -> Vec<Action> {
    core::Engine::new(run, ctx).apply(event)
}

/// Fails `run` with `error`, at `step`, as an error inside the engine fails
/// it: nothing new starts, and it ends once nothing runs. `ended` is the
/// attempt of `step` the runner said ended, which is then `failed` with
/// nothing of it recorded.
pub(crate) fn fail_run(
    run: &mut Run,
    error: EngineError,
    step: &str,
    ended: Option<u32>,
    ctx: &Ctx,
) {
    core::Engine::new(run, ctx).fail_with(error, step, ended);
}

/// The run's first rows: the trigger done (one execution, its output at
/// `$.output` and `$.nodes.<trigger>`), and its routes' arrivals queued in
/// `book.ready` with their inputs.
pub(crate) fn first_run(id: FlowRunId, new: &NewRun, now: DateTime<Utc>) -> Run {
    core::first_run(id, new, now)
}
