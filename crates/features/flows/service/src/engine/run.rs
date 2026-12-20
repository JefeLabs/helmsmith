//! A run as the engine holds it between events: its rows, flow-spec's
//! state, and the engine's own bookkeeping beside it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use helmsmith_flow_spec::run::FlowRunState;
use helmsmith_flow_spec::{FlowDef, TaskStep};
use helmsmith_protocol::flow_run::{RunState, StepState};
use serde::{Deserialize, Serialize};

use super::StartReason;
use crate::rows::runs::{RunRow, StepRow};

/// The version of what `flow_run_state.state_json` holds.
pub(crate) const STATE_VERSION: u32 = 1;

/// A run: its row, its flow, every attempt's row, flow-spec's state and the
/// engine's bookkeeping.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub row: RunRow,
    pub flow: FlowDef,
    /// Every attempt of every step.
    pub steps: Vec<StepRow>,
    pub state: FlowRunState,
    pub book: Book,
    /// The rows the last event wrote, by step and attempt.
    pub changed: BTreeSet<(String, u32)>,
    /// Everything stored for the run, in bytes, kept as it changes: the
    /// state's JSON and the texts of every step row. It can only
    /// overcount.
    pub stored_bytes: usize,
}

/// What `flow_run_state.state_json` holds: `{"v": 1, "flow": …, "book": …}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredState {
    pub v: u32,
    pub flow: FlowRunState,
    pub book: Book,
}

/// [`StoredState`] written from a run without copying it.
#[derive(Serialize)]
pub(crate) struct StoredStateRef<'a> {
    pub v: u32,
    pub flow: &'a FlowRunState,
    pub book: &'a Book,
}

/// One arrival at a step that has not started yet: its input, made when
/// the step was reached, and why it starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Arrival {
    pub step: String,
    pub input: String,
    pub reason: StartReason,
    /// The attempt row that waits for it (a retry); none for an arrival
    /// whose attempt is made when it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
}

/// The engine's own bookkeeping, beside flow-spec's state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Book {
    /// Success exits per step, as flow-spec counts them.
    pub completions: BTreeMap<String, u32>,
    /// The joins that fired.
    pub joined: BTreeSet<String>,
    /// Arrivals not started yet, in order.
    pub ready: VecDeque<Arrival>,
    /// Arrivals a failure holds.
    pub held: Vec<Arrival>,
    /// Tries made in each step's current execution.
    pub tries: BTreeMap<String, u32>,
    /// The first `terminal: fail` step that completed.
    pub terminal_failed: Option<String>,
    /// The step whose failure failed the run, for the held steps' note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_step: Option<String>,
}

impl Run {
    /// The flow's step `id`.
    pub fn node(&self, id: &str) -> Option<&TaskStep> {
        self.flow.nodes.iter().find(|n| n.id == id)
    }

    /// Whether the run has ended.
    pub fn ended(&self) -> bool {
        matches!(
            self.row.state,
            RunState::Done | RunState::Failed | RunState::Stopped
        )
    }

    /// The step's attempt rows, in attempt order.
    pub fn attempts_of<'a>(&'a self, step: &'a str) -> impl Iterator<Item = &'a StepRow> + 'a {
        let mut rows: Vec<&StepRow> = self.steps.iter().filter(|r| r.step_id == step).collect();
        rows.sort_by_key(|r| r.attempt);
        rows.into_iter()
    }

    /// The step's last attempt.
    pub fn last_attempt(&self, step: &str) -> Option<&StepRow> {
        self.steps
            .iter()
            .filter(|r| r.step_id == step)
            .max_by_key(|r| r.attempt)
    }

    /// The row of one attempt.
    pub fn row_of(&self, step: &str, attempt: u32) -> Option<&StepRow> {
        self.steps
            .iter()
            .find(|r| r.step_id == step && r.attempt == attempt)
    }

    /// Whether `attempt` is the step's live one: its last attempt, running
    /// or waiting on the person.
    pub fn is_live_attempt(&self, step: &str, attempt: u32) -> bool {
        !self.ended()
            && self.last_attempt(step).is_some_and(|r| {
                r.attempt == attempt && matches!(r.state, StepState::Running | StepState::NeedsYou)
            })
    }

    /// Whether an attempt of any step runs or waits on the person.
    pub fn anything_live(&self) -> bool {
        self.steps
            .iter()
            .any(|r| matches!(r.state, StepState::Running | StepState::NeedsYou))
    }

    /// Whether a step is held by the run's failure.
    pub fn is_held(&self, step: &str) -> bool {
        self.book.held.iter().any(|a| a.step == step)
    }
}

/// Each step of the flow in the flow's order: its id, state and attempt
/// (0 before its first). A step's state is its last attempt's; with none,
/// `waiting` while the run is live, or while it is `failed` and the step is
/// held (`book.held`); else `not_reached` once the run has ended (`done`,
/// `stopped`, or `failed` for a step that is not held).
pub(crate) fn step_states(run: &Run) -> Vec<(String, StepState, u32)> {
    run.flow
        .nodes
        .iter()
        .map(|node| match run.last_attempt(&node.id) {
            Some(row) => (node.id.clone(), row.state, row.attempt),
            None => {
                let waiting =
                    !run.ended() || (run.row.state == RunState::Failed && run.is_held(&node.id));
                let state = if waiting {
                    StepState::Waiting
                } else {
                    StepState::NotReached
                };
                (node.id.clone(), state, 0)
            }
        })
        .collect()
}
