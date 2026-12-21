//! The engine's work on one event: arrivals at steps (joins, side
//! effects, inputs), their execution (the engine's own steps run at once,
//! the runner's are asked for), exits recorded and routed, failures that
//! hold new starts, and the run's end. Everything stored is measured as it
//! is written (see [`super::size`]).

use std::collections::VecDeque;

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_flow_spec::expression::{eval_expression, JsNotRun};
use helmsmith_flow_spec::js::js_stringify;
use std::collections::BTreeMap;

use helmsmith_flow_spec::run::{ExitKind, FlowRunState, NodeExit, RejectionPayload};
use helmsmith_flow_spec::{
    Edge, Effect, Expression, JoinStrategy, StepConfig, StepKind, TaskStep, Terminal,
};
use helmsmith_protocol::flow_run::{NeedsYouReason, RunState, StepDecision, StepState};
use helmsmith_protocol::ids::FlowRunId;
use serde_json::Value;

use super::end::ending;
use super::node_io::{self, Checked};
use super::policy;
use super::router::{self, Route};
use super::run::{Arrival, Book, Run, StoredStateRef, STATE_VERSION};
use super::size::{json_len, preview, row_texts, stored_size, TOO_LARGE};
use super::steps::{self, with_state_value};
use super::{
    Action, AttemptStatus, Ctx, EngineError, Event, NewRun, StartReason, StepAction, StepEvent,
    StepExit, StepStart, MAX_EXECUTIONS, MAX_STORED_BYTES,
};
use crate::rows::runs::{NeedsYouRow, RunRow, StepRow};

/// The note of an attempt Stop ended.
pub(crate) const STOPPED_WITH_THE_RUN: &str = "Stopped with the run.";

/// The sentence of a run that made its 200 executions.
pub(crate) const TOO_MANY_STEPS: &str = "This run stopped after 200 steps.";

/// Why the work of an event stopped short: an error inside the engine, or
/// a failure of the run with its sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Halt {
    Engine(EngineError),
    Failure(String),
}

impl From<JsNotRun> for Halt {
    fn from(_: JsNotRun) -> Self {
        Halt::Engine(EngineError::ExpressionJs)
    }
}

type Done = Result<(), Halt>;

/// What a write adds to what is stored, and what it takes off.
#[derive(Debug, Clone, Copy, Default)]
struct Delta {
    add: usize,
    remove: usize,
}

impl std::ops::Add for Delta {
    type Output = Delta;

    fn add(self, other: Delta) -> Delta {
        Delta {
            add: self.add.saturating_add(other.add),
            remove: self.remove.saturating_add(other.remove),
        }
    }
}

/// A member of the state written: its value, its key and 2 bytes added,
/// the value it replaces taken off (never the key, so it can only
/// overcount).
fn member(key: usize, new: usize, old: usize) -> Delta {
    Delta {
        add: new.saturating_add(key).saturating_add(2),
        remove: old,
    }
}

/// A row written in place of `old` (none for a new row).
fn row_delta(old: Option<&StepRow>, new: &StepRow) -> Delta {
    Delta {
        add: row_texts(new),
        remove: old.map_or(0, row_texts),
    }
}

/// What came due at a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Due {
    Limit,
    Approval,
    Retry,
}

/// The step's `approval` tag.
fn approval_of(node: &TaskStep) -> Option<&helmsmith_flow_spec::ApprovalTag> {
    node.tags.as_ref()?.approval.as_ref()
}

/// Whether `row` waits on the person's decision on its approval.
pub(crate) fn held_on_approval(row: &StepRow) -> bool {
    row.state == StepState::NeedsYou
        && row
            .needs_you
            .as_ref()
            .is_some_and(|n| n.reason == NeedsYouReason::Approval)
}

/// `{hours}` of the deadline's sentence: `sla_ms` in hours, rounded to two
/// decimals, trailing zeros and the point dropped; below 0.01, 0.01.
pub(crate) fn hours_of(sla_ms: f64) -> String {
    let rounded = (sla_ms / 3_600_000.0 * 100.0).round() / 100.0;
    let shown = if rounded < 0.01 { 0.01 } else { rounded };
    format!("{shown}")
}

/// Whether `row` holds an output while it is not done: a merge owed, or a
/// hold on the person with the output kept.
fn holds(row: &StepRow) -> bool {
    row.output_text.is_some() || row.output_json.is_some()
}

/// The state's JSON, as `flow_run_state.state_json` holds it.
pub(crate) fn state_json(state: &FlowRunState, book: &Book) -> String {
    serde_json::to_string(&StoredStateRef {
        v: STATE_VERSION,
        flow: state,
        book,
    })
    .unwrap_or_default()
}

/// The engine at work on one run.
pub(super) struct Engine<'a> {
    run: &'a mut Run,
    now: DateTime<Utc>,
    /// The most agent steps that work at once.
    agents_at_once: u32,
    actions: Vec<Action>,
    /// Whether anything of the run changed.
    dirty: bool,
    /// Arrivals routed and not yet looked at, in order.
    pending: VecDeque<(String, StartReason)>,
}

impl<'a> Engine<'a> {
    pub(super) fn new(run: &'a mut Run, ctx: &Ctx) -> Self {
        Engine {
            run,
            now: ctx.now,
            agents_at_once: ctx.agents_at_once,
            actions: Vec::new(),
            dirty: false,
            pending: VecDeque::new(),
        }
    }

    pub(super) fn apply(mut self, event: Event) -> Vec<Action> {
        self.run.changed.clear();
        if let Event::RetryFrom { step } = &event {
            if self.run.row.state != RunState::Failed {
                return Vec::new();
            }
            let done = self.retry_from(step);
            self.settle(done, step);
            self.drain();
            self.finish();
            return self.actions;
        }
        if let Event::Exit {
            step,
            attempt,
            event:
                StepEvent::Working {
                    intent_id,
                    agent_id,
                },
        } = &event
        {
            self.working(step, *attempt, *intent_id, *agent_id);
            return Vec::new();
        }
        if self.run.ended() {
            return Vec::new();
        }
        match event {
            Event::Exit {
                step,
                attempt,
                event,
            } => {
                if !self.run.is_live_attempt(&step, attempt) {
                    return Vec::new();
                }
                let done = self.on_event(&step, attempt, event);
                self.settle(done, &step);
            }
            Event::Refused {
                step,
                attempt,
                message,
            } => {
                if !self.run.is_live_attempt(&step, attempt) {
                    return Vec::new();
                }
                let exit = StepExit::Error {
                    name: "StartRefused".to_owned(),
                    message: Some(message),
                };
                let done = self.on_exit(&step, attempt, exit);
                self.settle(done, &step);
            }
            Event::Decide {
                step,
                decision,
                steering,
            } => {
                let done = self.decide(&step, decision, &steering);
                self.settle(done, &step);
            }
            Event::Ready | Event::RetryFrom { .. } => {}
            Event::Tick => self.tick(),
            Event::Stop => self.stop(),
            Event::Again { step } => {
                let done = self.again(&step);
                self.settle(done, &step);
            }
            Event::Recover(statuses) => {
                for (step, attempt, status) in statuses {
                    if self.run.is_live_attempt(&step, attempt) {
                        let done = self.recover(&step, attempt, status);
                        self.settle(done, &step);
                    }
                }
            }
        }
        self.drain();
        self.finish();
        self.actions
    }

    /// `Working`: the attempt's ids written on its row, whatever its state;
    /// nothing else changes, and the row keeps its version, so a start's
    /// refusal is still checked against the row the start wrote.
    fn working(
        mut self,
        step: &str,
        attempt: u32,
        intent_id: helmsmith_protocol::ids::IntentId,
        agent_id: Option<helmsmith_protocol::ids::AgentId>,
    ) {
        let Some(old) = self.row(step, attempt).cloned() else {
            return;
        };
        let agent_id = agent_id.or(old.agent_id);
        if old.intent_id == Some(intent_id) && old.agent_id == agent_id {
            return;
        }
        let version = old.version;
        let mut row = old.clone();
        row.intent_id = Some(intent_id);
        row.agent_id = agent_id;
        self.force_grow(row_delta(Some(&old), &row));
        self.put_row(row);
        self.finish();
        if let Some(row) = self
            .run
            .steps
            .iter_mut()
            .find(|r| r.step_id == step && r.attempt == attempt)
        {
            row.version = version;
        }
    }

    /// The run fails with `error`, at `step`.
    pub(super) fn fail_with(mut self, error: EngineError, step: &str, ended: Option<u32>) {
        self.run.changed.clear();
        if self.run.ended() {
            return;
        }
        if let Some(attempt) = ended {
            if self.run.is_live_attempt(step, attempt) {
                self.fail_row(step, attempt);
            }
        }
        self.halt(Halt::Engine(error), step);
        self.finish();
    }

    // ---- the run's rows and size

    fn node(&self, id: &str) -> Result<TaskStep, Halt> {
        self.run
            .node(id)
            .cloned()
            .ok_or_else(|| Halt::Engine(EngineError::UnknownStep(id.to_owned())))
    }

    fn row(&self, step: &str, attempt: u32) -> Option<&StepRow> {
        self.run.row_of(step, attempt)
    }

    /// A new attempt row of `step`, in `state`, with nothing else.
    fn new_row(&self, step: &str, attempt: u32, state: StepState) -> StepRow {
        StepRow {
            run_id: self.run.row.id,
            step_id: step.to_owned(),
            attempt,
            state,
            intent_id: None,
            agent_id: None,
            error_name: None,
            error_message: None,
            output_text: None,
            output_json: None,
            started_at: None,
            ended_at: None,
            deadline_at: None,
            retry_at: None,
            needs_you: None,
            note: None,
            input_text: None,
            stop_owed: false,
            version: self.run.row.version,
        }
    }

    /// `row` written in place of its attempt's row, or added.
    fn put_row(&mut self, row: StepRow) {
        self.run.changed.insert((row.step_id.clone(), row.attempt));
        match self
            .run
            .steps
            .iter_mut()
            .find(|r| r.step_id == row.step_id && r.attempt == row.attempt)
        {
            Some(slot) => *slot = row,
            None => self.run.steps.push(row),
        }
        self.dirty = true;
    }

    /// Takes `delta` into the running size, or fails when it would take
    /// what is stored past its cap (nothing is written then).
    fn grow(&mut self, delta: Delta) -> Done {
        let next = self
            .run
            .stored_bytes
            .saturating_add(delta.add)
            .saturating_sub(delta.remove);
        if delta.add > delta.remove && next > MAX_STORED_BYTES {
            return Err(Halt::Failure(TOO_LARGE.to_owned()));
        }
        self.run.stored_bytes = next;
        Ok(())
    }

    /// Takes `delta` into the running size whatever it comes to: for the
    /// writes a failure itself makes.
    fn force_grow(&mut self, delta: Delta) {
        self.run.stored_bytes = self
            .run
            .stored_bytes
            .saturating_add(delta.add)
            .saturating_sub(delta.remove);
    }

    /// A counter of the book written: its key, its new number, its old.
    fn counter(key: &str, old: Option<u32>, new: u32) -> Delta {
        member(
            json_len(key),
            json_len(&new),
            old.map_or(0, |o| json_len(&o)),
        )
    }

    fn output_delta(&self, text: &str) -> Delta {
        member(
            json_len("output"),
            json_len(text),
            json_len(&self.run.state.output),
        )
    }

    fn last_exit_delta(&self, exit: &NodeExit) -> Delta {
        member(
            json_len("lastExit"),
            json_len(exit),
            json_len(&self.run.state.last_exit),
        )
    }

    fn node_delta(&self, id: &str, value: &Value) -> Delta {
        member(
            json_len(id),
            json_len(value),
            self.run.state.nodes.get(id).map_or(0, json_len),
        )
    }

    fn completion_delta(&self, id: &str) -> Delta {
        let old = self.run.book.completions.get(id).copied();
        Self::counter(id, old, old.unwrap_or(0).saturating_add(1))
    }

    fn add_completion(&mut self, node: &TaskStep) {
        let count = self
            .run
            .book
            .completions
            .entry(node.id.clone())
            .or_insert(0);
        *count = count.saturating_add(1);
        if node.terminal == Some(Terminal::Fail) && self.run.book.terminal_failed.is_none() {
            self.force_grow(member(0, json_len(&node.id), 4));
            self.run.book.terminal_failed = Some(node.id.clone());
        }
        self.dirty = true;
    }

    fn success_exit(id: &str) -> NodeExit {
        NodeExit {
            node_id: id.to_owned(),
            kind: ExitKind::Success,
            error_name: None,
            error_message: None,
        }
    }

    // ---- events

    fn on_event(&mut self, step: &str, attempt: u32, event: StepEvent) -> Done {
        match event {
            StepEvent::Exited(exit) => self.on_exit(step, attempt, exit),
            StepEvent::NeedsYou { reason, message } => {
                let Some(old) = self.row(step, attempt).cloned() else {
                    return Ok(());
                };
                // An agent's time limit pauses while the person answers.
                if let Some(at) = old.deadline_at.filter(|_| self.run.is_agent(step)) {
                    let left = (at - self.now).num_milliseconds().max(0);
                    self.force_grow(member(json_len(step), json_len(&left), 0));
                    self.run.book.time_left.insert(step.to_owned(), left);
                }
                let mut row = old.clone();
                row.state = StepState::NeedsYou;
                row.deadline_at = None;
                row.needs_you = Some(NeedsYouRow {
                    reason,
                    message,
                    since: self.now,
                });
                self.grow(row_delta(Some(&old), &row))?;
                self.put_row(row);
                Ok(())
            }
            // Applied before any other event, by `apply`.
            StepEvent::Working { .. } => Ok(()),
            StepEvent::Resumed => {
                let Some(old) = self.row(step, attempt).cloned() else {
                    return Ok(());
                };
                if old.state != StepState::NeedsYou {
                    return Ok(());
                }
                let node = self.node(step)?;
                let mut row = old;
                row.state = StepState::Running;
                row.needs_you = None;
                row.deadline_at = self.limit_left(&node)?;
                self.put_row(row);
                Ok(())
            }
            StepEvent::TurnBegan => {
                let Some(old) = self.row(step, attempt).cloned() else {
                    return Ok(());
                };
                if old.state != StepState::Running || old.deadline_at.is_some() || holds(&old) {
                    return Ok(());
                }
                let node = self.node(step)?;
                let mut row = old;
                row.deadline_at = self.limit_left(&node)?;
                self.put_row(row);
                Ok(())
            }
            StepEvent::Release => {
                let Some(old) = self.row(step, attempt).cloned() else {
                    return Ok(());
                };
                let Some(text) = old.output_json.clone().or(old.output_text.clone()) else {
                    return Ok(());
                };
                let node = self.node(step)?;
                let errored = self.output_of(&node, attempt, text, false)?;
                self.after_exit(&node, attempt, errored)
            }
            StepEvent::Conflict { message, merged } => {
                self.conflict(step, attempt, message, &merged)
            }
        }
    }

    /// The time limit of an attempt of `node` that runs again now: what was
    /// left of an agent's paused limit, else the whole limit.
    fn limit_left(&mut self, node: &TaskStep) -> Result<Option<DateTime<Utc>>, Halt> {
        match self.run.book.time_left.remove(&node.id) {
            Some(left) => {
                self.force_grow(Delta {
                    add: 0,
                    remove: json_len(&node.id).saturating_add(json_len(&left)),
                });
                self.now
                    .checked_add_signed(TimeDelta::milliseconds(left))
                    .map(Some)
                    .ok_or(Halt::Engine(EngineError::TimeOverflow))
            }
            None => self.deadline(node),
        }
    }

    /// The time limit of an attempt of `node` that starts running now.
    fn deadline(&self, node: &TaskStep) -> Result<Option<DateTime<Utc>>, Halt> {
        policy::timeout_ms(node)
            .map(|ms| {
                self.now
                    .checked_add_signed(TimeDelta::milliseconds(ms))
                    .ok_or(Halt::Engine(EngineError::TimeOverflow))
            })
            .transpose()
    }

    /// A runner step's attempt ended. An agent step's success is checked by its
    /// contract and its merge made owed; its work is recorded once merged.
    fn on_exit(&mut self, step: &str, attempt: u32, exit: StepExit) -> Done {
        let node = self.node(step)?;
        let errored = match exit {
            StepExit::Success { output } if node.kind() == StepKind::Agent => {
                return self.owe_merge(&node, attempt, output);
            }
            StepExit::Success { output } if approval_of(&node).is_some() => {
                // Checked by its contract, then held on the person's decision.
                match node_io::check(&node, &output) {
                    Checked::Ok { json, .. } => {
                        return self.hold_for_approval(&node, attempt, Some((output, json)));
                    }
                    Checked::Err { name, message } => {
                        self.error_of(&node, attempt, name.to_owned(), Some(message))?;
                        true
                    }
                }
            }
            StepExit::Success { output } => self.output_of(&node, attempt, output, false)?,
            StepExit::Error { name, message } => {
                self.error_of(&node, attempt, name, message)?;
                true
            }
        };
        self.after_exit(&node, attempt, errored)
    }

    /// What follows an exit once it is recorded: an error is tried again
    /// while the execution's tries last, else turned into a success with
    /// `onError: continue`; then the exit is routed.
    fn after_exit(&mut self, node: &TaskStep, attempt: u32, errored: bool) -> Done {
        if errored {
            if self.retry(node, attempt)? {
                return Ok(());
            }
            if policy::continues(node) {
                self.continue_past_error(node, &[])?;
            }
        }
        self.route_exit(node)
    }

    /// The next try of the step's current execution, waiting its backoff,
    /// when its tries last: `true` when one is made.
    fn retry(&mut self, node: &TaskStep, attempt: u32) -> Result<bool, Halt> {
        let id = node.id.as_str();
        let made = self.run.book.tries.get(id).copied().unwrap_or(1);
        if made >= policy::max_tries(node) {
            return Ok(false);
        }
        let wait = policy::backoff(policy::backoff_of(node), made);
        let at = self
            .now
            .checked_add_signed(wait)
            .ok_or(Halt::Engine(EngineError::TimeOverflow))?;
        let next = attempt.saturating_add(1);
        let mut row = self.new_row(id, next, StepState::Waiting);
        row.input_text = self.row(id, attempt).and_then(|r| r.input_text.clone());
        row.note = Some(policy::WAITING_TO_TRY_AGAIN.to_owned());
        let after = self
            .run
            .state
            .last_exit
            .as_ref()
            .and_then(|e| e.error_name.clone())
            .unwrap_or_default();
        self.grow(row_delta(None, &row))?;
        if wait <= TimeDelta::zero() {
            self.put_row(row);
            self.queue_retry(id, next, after)?;
        } else {
            row.retry_at = Some(at);
            self.put_row(row);
        }
        Ok(true)
    }

    /// A retry that is due, queued to start with the input of the attempt
    /// it follows (kept on its row).
    fn queue_retry(&mut self, step: &str, attempt: u32, after: String) -> Done {
        self.queue(Arrival {
            step: step.to_owned(),
            input: String::new(),
            reason: StartReason::Retry { after },
            attempt: Some(attempt),
        })
    }

    /// `onError: continue`: the error that outlasted its retries is a
    /// success with an empty output, nothing recorded at `$.nodes`, and one
    /// completion. An agent step's work stays on its own branch, unmerged,
    /// and its row's note says so (naming the repositories `merged` already,
    /// when a merge stopped partway); a merge that did not go through leaves
    /// its row done with an empty output.
    fn continue_past_error(&mut self, node: &TaskStep, merged: &[String]) -> Done {
        if node.kind() == StepKind::Agent {
            if let Some(mut row) = self.run.last_attempt(&node.id).cloned() {
                let old = row.clone();
                row.note = Some(if merged.is_empty() {
                    format!(
                        "{}'s work was not merged: it stays on its own branch.",
                        node.id
                    )
                } else {
                    format!(
                        "{}'s work was merged in {} only: the rest stays on its own branch.",
                        node.id,
                        merged.join(", ")
                    )
                });
                if holds(&row) {
                    row.state = StepState::Done;
                    row.output_text = Some(String::new());
                    row.output_json = None;
                    row.error_name = None;
                    row.error_message = None;
                    row.needs_you = None;
                }
                self.force_grow(row_delta(Some(&old), &row));
                self.put_row(row);
            }
        }
        let exit = Self::success_exit(&node.id);
        self.grow(
            self.output_delta("") + self.last_exit_delta(&exit) + self.completion_delta(&node.id),
        )?;
        self.run.state.output = String::new();
        self.run.state.last_exit = Some(exit);
        self.add_completion(node);
        Ok(())
    }

    /// A success of a step with the `approval` tag, its output checked already:
    /// the attempt waits on the person's decision, `Approve {step} of {flow}`,
    /// its output (`held`: the text and whether it is JSON) on its row, and its
    /// deadline `slaMs` from now.
    fn hold_for_approval(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        held: Option<(String, bool)>,
    ) -> Done {
        let id = node.id.as_str();
        let Some(old) = self.row(id, attempt).cloned() else {
            return Ok(());
        };
        let sla = approval_of(node).map_or(0.0, |tag| tag.sla_ms);
        // The number is checked: a whole number from 1 to 30 days.
        let deadline = self
            .now
            .checked_add_signed(TimeDelta::milliseconds(sla.max(0.0) as i64))
            .ok_or(Halt::Engine(EngineError::TimeOverflow))?;
        let mut row = old.clone();
        row.state = StepState::NeedsYou;
        row.deadline_at = Some(deadline);
        row.needs_you = Some(NeedsYouRow {
            reason: NeedsYouReason::Approval,
            message: format!("Approve {id} of {}", self.run.row.flow_id),
            since: self.now,
        });
        match held {
            Some((text, true)) => row.output_json = Some(text),
            Some((text, false)) => row.output_text = Some(text),
            None => {}
        }
        self.grow(row_delta(Some(&old), &row))?;
        self.put_row(row);
        Ok(())
    }

    /// The person's decision on a step waiting on its approval: approve adds
    /// the guidance to `$.steering`, then merges an agent step's work (its
    /// merge owed) or records any other step's held success and routes it;
    /// reject merges nothing and sends the step's reject exit, the guidance
    /// its reason.
    fn decide(
        &mut self,
        step: &str,
        decision: StepDecision,
        steering: &BTreeMap<String, String>,
    ) -> Done {
        let node = self.node(step)?;
        let Some(row) = self
            .run
            .last_attempt(step)
            .filter(|r| held_on_approval(r))
            .cloned()
        else {
            return Ok(());
        };
        let fields: Vec<String> = approval_of(&node)
            .and_then(|tag| tag.steering_inputs.as_ref())
            .map(|inputs| inputs.fields.iter().map(|f| f.name.clone()).collect())
            .unwrap_or_default();
        let lines: Vec<String> = fields
            .iter()
            .filter_map(|field| {
                let text = steering.get(field)?.trim();
                (!text.is_empty()).then(|| format!("{field}: {text}"))
            })
            .collect();
        match decision {
            StepDecision::Approve => {
                for line in lines {
                    self.force_grow(member(0, json_len(&line), 0));
                    self.run.state.steering.push(line);
                }
                self.dirty = true;
                self.approved(&node, row)
            }
            StepDecision::Reject => {
                let reason = if lines.is_empty() {
                    "The person turned this down.".to_owned()
                } else {
                    lines.join("; ")
                };
                let steering = (!lines.is_empty()).then(|| lines.join("\n"));
                self.rejected(&node, row.attempt, reason, steering)
            }
        }
    }

    /// Approve: an agent step's merge owed; any other step's held success
    /// recorded and routed at once.
    fn approved(&mut self, node: &TaskStep, old: StepRow) -> Done {
        let attempt = old.attempt;
        if node.kind() == StepKind::Agent {
            let mut row = old.clone();
            row.state = StepState::Running;
            row.needs_you = None;
            row.deadline_at = None;
            self.force_grow(row_delta(Some(&old), &row));
            self.put_row(row);
            self.actions.push(Action::Act {
                step: node.id.clone(),
                attempt,
                action: StepAction::MergeWork,
            });
            return Ok(());
        }
        match old.output_json.clone().or(old.output_text.clone()) {
            Some(text) => {
                let own = matches!(node.kind(), StepKind::Gate | StepKind::Transform);
                let errored = self.output_of(node, attempt, text, own)?;
                self.after_exit(node, attempt, errored)
            }
            None => {
                // A gate's success carries no output.
                let mut row = old.clone();
                row.state = StepState::Done;
                row.ended_at = Some(self.now);
                row.needs_you = None;
                row.deadline_at = None;
                let exit = Self::success_exit(&node.id);
                self.grow(
                    row_delta(Some(&old), &row)
                        + self.last_exit_delta(&exit)
                        + self.completion_delta(&node.id),
                )?;
                self.put_row(row);
                self.run.state.last_exit = Some(exit);
                self.add_completion(node);
                self.route_exit(node)
            }
        }
    }

    /// Reject (or the deadline): nothing merged, the held output gone with the
    /// attempt, `$.attempts[step]` one higher and `$.rejectionPayload` set,
    /// then the reject exit routed.
    fn rejected(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        reason: String,
        steering: Option<String>,
    ) -> Done {
        let id = node.id.as_str();
        let Some(old) = self.row(id, attempt).cloned() else {
            return Ok(());
        };
        let count = self.run.state.attempts.get(id).copied().unwrap_or(0.0) + 1.0;
        let payload = RejectionPayload {
            reason: reason.clone(),
            steering,
            findings: None,
            attempt: count,
        };
        let mut row = old.clone();
        row.state = StepState::Done;
        row.ended_at = Some(self.now);
        row.needs_you = None;
        row.deadline_at = None;
        row.output_json = None;
        row.output_text = Some(preview(&reason).to_owned());
        let exit = NodeExit {
            node_id: id.to_owned(),
            kind: ExitKind::Reject,
            error_name: None,
            error_message: None,
        };
        let delta = row_delta(Some(&old), &row)
            + self.last_exit_delta(&exit)
            + member(json_len(id), json_len(&count), 0)
            + member(
                json_len("rejectionPayload"),
                json_len(&payload),
                json_len(&self.run.state.rejection_payload),
            );
        self.grow(delta)?;
        self.put_row(row);
        self.run.state.attempts.insert(id.to_owned(), count);
        self.run.state.rejection_payload = Some(payload);
        self.run.state.last_exit = Some(exit);
        self.route_exit(node)
    }

    /// The approval's deadline passed: a reject with its sentence.
    fn approval_due(&mut self, step: &str, attempt: u32) -> Done {
        let node = self.node(step)?;
        let sla = approval_of(&node).map_or(0.0, |tag| tag.sla_ms);
        let reason = format!("No one decided within {} hours.", hours_of(sla));
        self.rejected(&node, attempt, reason, None)
    }

    /// An agent step's success: checked by its contract (an error is routed as
    /// any error), then its merge owed: the row `running` with the output held
    /// and no time limit, and `MergeWork` asked of the runner.
    fn owe_merge(&mut self, node: &TaskStep, attempt: u32, text: String) -> Done {
        let json = match node_io::check(node, &text) {
            Checked::Ok { json, .. } => json,
            Checked::Err { name, message } => {
                self.error_of(node, attempt, name.to_owned(), Some(message))?;
                return self.after_exit(node, attempt, true);
            }
        };
        if approval_of(node).is_some() {
            // Not merged until the person approves it.
            return self.hold_for_approval(node, attempt, Some((text, json)));
        }
        let id = node.id.as_str();
        let Some(old) = self.row(id, attempt).cloned() else {
            return Ok(());
        };
        let mut row = old.clone();
        row.state = StepState::Running;
        row.deadline_at = None;
        row.needs_you = None;
        if json {
            row.output_json = Some(text);
        } else {
            row.output_text = Some(text);
        }
        self.grow(row_delta(Some(&old), &row))?;
        self.put_row(row);
        self.actions.push(Action::Act {
            step: id.to_owned(),
            attempt,
            action: StepAction::MergeWork,
        });
        Ok(())
    }

    /// The merge owed met a conflict: the error `MergeConflict` when an error
    /// edge names it or takes every error, or `onError` is `continue`; else
    /// the attempt waits on the person, its output still held. Retries and a
    /// fallback never take it.
    fn conflict(&mut self, step: &str, attempt: u32, message: String, merged: &[String]) -> Done {
        let node = self.node(step)?;
        let Some(old) = self.row(step, attempt).cloned() else {
            return Ok(());
        };
        let routed = self.run.flow.edges.iter().any(|edge| match edge {
            Edge::Error { from, on, .. } if from == step => on
                .as_ref()
                .is_none_or(|names| names.is_empty() || names.iter().any(|n| n == "MergeConflict")),
            _ => false,
        });
        if routed {
            self.error_of(&node, attempt, "MergeConflict".to_owned(), Some(message))?;
            return self.route_exit(&node);
        }
        if policy::continues(&node) {
            self.error_of(&node, attempt, "MergeConflict".to_owned(), Some(message))?;
            self.continue_past_error(&node, merged)?;
            return self.route_exit(&node);
        }
        let mut row = old.clone();
        row.state = StepState::NeedsYou;
        row.deadline_at = None;
        row.needs_you = Some(NeedsYouRow {
            reason: NeedsYouReason::MergeConflict,
            message,
            since: self.now,
        });
        self.grow(row_delta(Some(&old), &row))?;
        self.put_row(row);
        Ok(())
    }

    /// The clock moved: every attempt past its time limit is stopped and
    /// ends `Timeout`, and every retry due is queued.
    fn tick(&mut self) {
        let mut due: Vec<(DateTime<Utc>, String, u32, Due)> = self
            .run
            .steps
            .iter()
            .filter_map(|r| match (r.state, r.deadline_at, r.retry_at) {
                (StepState::Running, Some(at), _) if at <= self.now => {
                    Some((at, r.step_id.clone(), r.attempt, Due::Limit))
                }
                (StepState::NeedsYou, Some(at), _) if at <= self.now && held_on_approval(r) => {
                    Some((at, r.step_id.clone(), r.attempt, Due::Approval))
                }
                (StepState::Waiting, _, Some(at)) if at <= self.now => {
                    Some((at, r.step_id.clone(), r.attempt, Due::Retry))
                }
                _ => None,
            })
            .collect();
        due.sort();
        for (_, step, attempt, due) in due {
            let done = match due {
                Due::Limit => self.time_out(&step, attempt),
                Due::Approval => self.approval_due(&step, attempt),
                Due::Retry => self.retry_due(&step, attempt),
            };
            self.settle(done, &step);
        }
    }

    /// The attempt ran past its time limit: stopped through the runner and
    /// ended `Timeout`, routed as any error.
    fn time_out(&mut self, step: &str, attempt: u32) -> Done {
        let node = self.node(step)?;
        let ms = policy::timeout_ms(&node).unwrap_or(0);
        self.error_of(
            &node,
            attempt,
            "Timeout".to_owned(),
            Some(policy::timeout_message(step, ms)),
        )?;
        self.owe_stop(step, attempt);
        self.after_exit(&node, attempt, true)
    }

    /// The runner owes a stop of the attempt: marked on its row, and asked
    /// for.
    fn owe_stop(&mut self, step: &str, attempt: u32) {
        if let Some(mut row) = self.row(step, attempt).cloned() {
            row.stop_owed = true;
            row.deadline_at = None;
            self.put_row(row);
        }
        self.actions.push(Action::Stop {
            step: step.to_owned(),
            attempt,
        });
    }

    /// What the runner said of a live attempt after a restart, applied.
    fn recover(&mut self, step: &str, attempt: u32, status: AttemptStatus) -> Done {
        // An approval is the engine's own hold: the runner is never asked.
        if self.row(step, attempt).is_some_and(held_on_approval) {
            return Ok(());
        }
        match status {
            AttemptStatus::NotStarted => self.start_again(step, attempt),
            // A row held on anything but its agent's question keeps its hold:
            // only what the runner says of it changes it.
            AttemptStatus::Running
                if self
                    .row(step, attempt)
                    .and_then(|r| r.needs_you.as_ref())
                    .is_some_and(|n| n.reason != NeedsYouReason::Agent) =>
            {
                Ok(())
            }
            // A step that needed the person and runs again is as if resumed.
            AttemptStatus::Running => self.on_event(step, attempt, StepEvent::Resumed),
            AttemptStatus::NeedsYou { reason, message } => {
                let asked = self
                    .row(step, attempt)
                    .and_then(|r| r.needs_you.as_ref())
                    .is_some_and(|n| n.reason == reason && n.message == message);
                if asked {
                    return Ok(());
                }
                self.on_event(step, attempt, StepEvent::NeedsYou { reason, message })
            }
            AttemptStatus::Exited(exit) => self.on_exit(step, attempt, exit),
        }
    }

    /// An attempt the runner never started: started again, the same
    /// attempt with the input its row keeps, its time limit from now.
    fn start_again(&mut self, step: &str, attempt: u32) -> Done {
        let node = self.node(step)?;
        let Some(row) = self.row(step, attempt).cloned() else {
            return Ok(());
        };
        let reason = match self
            .row(step, attempt.saturating_sub(1))
            .and_then(|r| r.error_name.clone())
        {
            Some(after) if attempt > 1 => StartReason::Retry { after },
            _ if attempt > 1 => StartReason::Again,
            _ => StartReason::First,
        };
        let arrival = Arrival {
            step: step.to_owned(),
            input: row.input_text.unwrap_or_default(),
            reason,
            attempt: Some(attempt),
        };
        self.start(&node, attempt, arrival)
    }

    /// A retry whose wait is over: queued to start.
    fn retry_due(&mut self, step: &str, attempt: u32) -> Done {
        let Some(mut row) = self.row(step, attempt).cloned() else {
            return Ok(());
        };
        // Its wait is over: what it may still wait on is the run's agents
        // at once, which the view says.
        row.retry_at = None;
        row.note = None;
        self.put_row(row);
        let after = self
            .row(step, attempt.saturating_sub(1))
            .and_then(|r| r.error_name.clone())
            .unwrap_or_default();
        self.queue_retry(step, attempt, after)
    }

    /// The person stopped the run: every live attempt `failed` with its stop
    /// owed and the note `Stopped with the run.`; every retry that waits,
    /// and every step ready or held, not reached; the run `stopped`.
    fn stop(&mut self) {
        let rows: Vec<StepRow> = self.run.steps.clone();
        for mut row in rows {
            match row.state {
                StepState::Running | StepState::NeedsYou => {
                    let old = row.clone();
                    // Nothing runs while an approval waits: no stop is owed.
                    let runs = !held_on_approval(&row);
                    row.state = StepState::Failed;
                    row.ended_at = Some(self.now);
                    row.deadline_at = None;
                    row.needs_you = None;
                    // A held output goes with the attempt.
                    row.output_text = None;
                    row.output_json = None;
                    row.note = Some(STOPPED_WITH_THE_RUN.to_owned());
                    row.stop_owed = runs;
                    self.force_grow(row_delta(Some(&old), &row));
                    if runs {
                        self.actions.push(Action::Stop {
                            step: row.step_id.clone(),
                            attempt: row.attempt,
                        });
                    }
                    self.put_row(row);
                }
                StepState::Waiting => {
                    row.state = StepState::NotReached;
                    row.retry_at = None;
                    self.put_row(row);
                }
                StepState::Done | StepState::Failed | StepState::NotReached => {}
            }
        }
        let book = &mut self.run.book;
        let dropped: usize = book.ready.iter().chain(&book.held).map(json_len).sum();
        book.ready.clear();
        book.held.clear();
        self.force_grow(Delta {
            add: 0,
            remove: dropped,
        });
        self.run.row.state = RunState::Stopped;
        self.run.row.ended_at = Some(self.now);
        self.dirty = true;
    }

    /// Retry from `step` on a failed run: its next attempt starts (reason
    /// `Again`, with the input of the attempt that failed, a new count of
    /// tries), the failure is cleared, the held steps are released, and the
    /// run runs again. A step whose last attempt did not fail changes
    /// nothing.
    fn retry_from(&mut self, step: &str) -> Done {
        let node = self.node(step)?;
        let Some(last) = self.run.last_attempt(step).cloned() else {
            return Ok(());
        };
        if last.state != StepState::Failed {
            return Ok(());
        }
        self.run.row.state = RunState::Running;
        self.run.row.ended_at = None;
        self.run.row.failure = None;
        if let Some(output) = self.run.row.output_json.take() {
            self.force_grow(Delta {
                add: 0,
                remove: output.len(),
            });
        }
        if let Some(failed) = self.run.book.failed_step.take() {
            self.force_grow(Delta {
                add: 0,
                remove: json_len(&failed),
            });
        }
        self.dirty = true;
        let held = std::mem::take(&mut self.run.book.held);
        if last.error_name.as_deref() == Some("MergeRefused") && holds(&last) {
            // The work is there: the person pushed the branch or set the
            // identity meanwhile, so it is merged again with no new turn.
            self.merge_again(&node, &last)?;
        } else {
            self.queue(Arrival {
                step: node.id.clone(),
                input: last.input_text.unwrap_or_default(),
                reason: StartReason::Again,
                attempt: None,
            })?;
        }
        for arrival in held {
            self.run.book.ready.push_back(arrival);
        }
        Ok(())
    }

    /// The next attempt of a step whose merge was refused: its row `running`
    /// with the refused attempt's held output, and its merge owed again.
    fn merge_again(&mut self, node: &TaskStep, last: &StepRow) -> Done {
        let attempt = last.attempt.saturating_add(1);
        let mut row = self.new_row(&node.id, attempt, StepState::Running);
        row.started_at = Some(self.now);
        row.input_text.clone_from(&last.input_text);
        row.intent_id = last.intent_id;
        row.agent_id = last.agent_id;
        row.output_text.clone_from(&last.output_text);
        row.output_json.clone_from(&last.output_json);
        self.grow(row_delta(None, &row))?;
        self.put_row(row);
        self.run.row.executions = self.run.row.executions.saturating_add(1);
        self.actions.push(Action::Act {
            step: node.id.clone(),
            attempt,
            action: StepAction::MergeWork,
        });
        Ok(())
    }

    /// "Run step again": the step's live attempt `failed`, its stop owed
    /// (its exit is then dropped), and its next attempt queued with the same
    /// input and a new count of tries. A step with no live attempt changes
    /// nothing.
    fn again(&mut self, step: &str) -> Done {
        let Some(old) = self
            .run
            .last_attempt(step)
            .filter(|r| matches!(r.state, StepState::Running | StepState::NeedsYou))
            .cloned()
        else {
            return Ok(());
        };
        let mut row = old.clone();
        row.state = StepState::Failed;
        row.ended_at = Some(self.now);
        row.deadline_at = None;
        row.needs_you = None;
        row.output_text = None;
        row.output_json = None;
        row.stop_owed = true;
        self.force_grow(row_delta(Some(&old), &row));
        self.actions.push(Action::Stop {
            step: step.to_owned(),
            attempt: row.attempt,
        });
        let input = row.input_text.clone().unwrap_or_default();
        self.put_row(row);
        self.queue(Arrival {
            step: step.to_owned(),
            input,
            reason: StartReason::Again,
            attempt: None,
        })
    }

    /// A success exit's output, checked by the step's output contract and
    /// recorded, or the error it is (`true`). The engine's own steps keep
    /// only the preview in their row.
    fn output_of(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        text: String,
        own: bool,
    ) -> Result<bool, Halt> {
        match node_io::check(node, &text) {
            Checked::Ok { value, json } => {
                self.record_success(node, attempt, text, value, json, own)?;
                Ok(false)
            }
            Checked::Err { name, message } => {
                self.error_of(node, attempt, name.to_owned(), Some(message))?;
                Ok(true)
            }
        }
    }

    /// The attempt ended `failed`, with nothing of it written.
    fn fail_row(&mut self, step: &str, attempt: u32) {
        if let Some(mut row) = self.row(step, attempt).cloned() {
            row.state = StepState::Failed;
            row.ended_at = Some(self.now);
            self.put_row(row);
        }
    }

    fn record_success(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        text: String,
        value: Value,
        json: bool,
        own: bool,
    ) -> Done {
        let id = node.id.as_str();
        let old = self.row(id, attempt).cloned();
        let mut row = old
            .clone()
            .unwrap_or_else(|| self.new_row(id, attempt, StepState::Done));
        row.state = StepState::Done;
        row.ended_at = Some(self.now);
        if own {
            row.output_text = Some(preview(&text).to_owned());
        } else if json {
            row.output_json = Some(text.clone());
        } else {
            row.output_text = Some(text.clone());
        }
        let exit = Self::success_exit(id);
        let delta = row_delta(old.as_ref(), &row)
            + self.node_delta(id, &value)
            + self.output_delta(&text)
            + self.last_exit_delta(&exit)
            + self.completion_delta(id);
        if let Err(halt) = self.grow(delta) {
            self.fail_row(id, attempt);
            return Err(halt);
        }
        self.put_row(row);
        self.run.state.nodes.insert(id.to_owned(), value);
        self.run.state.output = text;
        self.run.state.last_exit = Some(exit);
        self.add_completion(node);
        Ok(())
    }

    fn error_of(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        name: String,
        message: Option<String>,
    ) -> Done {
        let id = node.id.as_str();
        let old = self.row(id, attempt).cloned();
        let mut row = old
            .clone()
            .unwrap_or_else(|| self.new_row(id, attempt, StepState::Failed));
        row.state = StepState::Failed;
        row.ended_at = Some(self.now);
        row.error_name = Some(name.clone());
        row.error_message.clone_from(&message);
        let exit = NodeExit {
            node_id: id.to_owned(),
            kind: ExitKind::Error,
            error_name: Some(name),
            error_message: message,
        };
        let delta = row_delta(old.as_ref(), &row) + self.last_exit_delta(&exit);
        if let Err(halt) = self.grow(delta) {
            self.fail_row(id, attempt);
            return Err(halt);
        }
        self.put_row(row);
        self.run.state.last_exit = Some(exit);
        self.dirty = true;
        Ok(())
    }

    // ---- routing

    /// Routes the exit `$.lastExit` holds, of `node`.
    fn route_exit(&mut self, node: &TaskStep) -> Done {
        let Some(exit) = self.run.state.last_exit.clone() else {
            return Ok(());
        };
        let id = node.id.as_str();
        let attempts = self.run.state.attempts.get(id).copied().unwrap_or(0.0);
        let on_error = node.policy.as_ref().and_then(|p| p.on_error);
        let Run { flow, state, .. } = &mut *self.run;
        let mut holds = |condition: &Expression| {
            with_state_value(state, |value| eval_expression(condition, value))
        };
        let route = router::route(id, &flow.edges, &exit, attempts, on_error, &mut holds)?;
        match route {
            Route::To(targets) => {
                for to in targets {
                    self.pending.push_back((to, StartReason::First));
                }
                Ok(())
            }
            Route::SentBack(to) => {
                let payload = self.run.state.rejection_payload.clone();
                let reason = match payload {
                    Some(payload) => StartReason::SentBack { payload },
                    None => StartReason::First,
                };
                self.pending.push_back((to, reason));
                Ok(())
            }
            Route::Escalate(to) => {
                self.pending.push_back((to, StartReason::First));
                Ok(())
            }
            Route::End => Ok(()),
            Route::RejectLimit => {
                self.reject_past_limit(node);
                // The counts are whole numbers.
                let n = attempts.max(0.0) as u64;
                Err(Halt::Failure(format!(
                    "{id} turned the work down {n} times, the most the flow allows."
                )))
            }
            Route::Unhandled => {
                let name = exit.error_name.as_deref().unwrap_or("an error");
                Err(Halt::Failure(format!(
                    "{id} ended with {name}, and the flow has no path for it."
                )))
            }
        }
    }

    /// A gate's last attempt, whose reject could not be routed: `failed`,
    /// with the reason as its error message and no error name.
    fn reject_past_limit(&mut self, node: &TaskStep) {
        let Some(mut row) = self.run.last_attempt(&node.id).cloned() else {
            return;
        };
        let reason = self
            .run
            .state
            .rejection_payload
            .as_ref()
            .map(|p| p.reason.clone());
        row.state = StepState::Failed;
        row.output_text = None;
        row.error_message = reason;
        self.force_grow(row_delta(self.run.last_attempt(&node.id), &row));
        self.put_row(row);
    }

    // ---- failure

    fn settle(&mut self, done: Done, step: &str) {
        if let Err(halt) = done {
            self.halt(halt, step);
        }
    }

    fn halt(&mut self, halt: Halt, step: &str) {
        let sentence = match halt {
            Halt::Engine(e) => e.failure(),
            Halt::Failure(sentence) => sentence,
        };
        self.fail(step, sentence);
    }

    /// The run fails with `sentence` (the first failure's stays): nothing
    /// new starts; what is ready, and each retry that waits, is held.
    fn fail(&mut self, step: &str, sentence: String) {
        if self.run.row.failure.is_none() {
            self.run.row.failure = Some(sentence);
            self.force_grow(member(json_len("failed_step"), json_len(step), 0));
            self.run.book.failed_step = Some(step.to_owned());
        }
        while let Some(arrival) = self.run.book.ready.pop_front() {
            self.run.book.held.push(arrival);
        }
        let waiting: Vec<StepRow> = self
            .run
            .steps
            .iter()
            .filter(|r| r.state == StepState::Waiting && r.retry_at.is_some())
            .cloned()
            .collect();
        for mut row in waiting {
            let after = self
                .run
                .row_of(&row.step_id, row.attempt.saturating_sub(1))
                .and_then(|r| r.error_name.clone())
                .unwrap_or_default();
            let arrival = Arrival {
                step: row.step_id.clone(),
                input: String::new(),
                reason: StartReason::Retry { after },
                attempt: Some(row.attempt),
            };
            self.force_grow(Delta {
                add: json_len(&arrival).saturating_add(1),
                remove: 0,
            });
            self.run.book.held.push(arrival);
            row.retry_at = None;
            self.put_row(row);
        }
        self.dirty = true;
    }

    // ---- arrivals and execution

    /// Looks at every arrival routed so far: joins, side effects, inputs.
    fn take_pending(&mut self) {
        while let Some((step, reason)) = self.pending.pop_front() {
            let done = self.arrive(&step, reason);
            self.settle(done, &step);
        }
    }

    /// Runs what is ready, in order, until nothing more can start.
    fn drain(&mut self) {
        loop {
            self.take_pending();
            if self.run.row.failure.is_some() {
                break;
            }
            let Some(at) = (0..self.run.book.ready.len()).find(|&i| self.can_start(i)) else {
                break;
            };
            let Some(arrival) = self.run.book.ready.remove(at) else {
                break;
            };
            self.force_grow(Delta {
                add: 0,
                remove: json_len(&arrival),
            });
            self.dirty = true;
            let step = arrival.step.clone();
            let done = self.execute(arrival);
            self.settle(done, &step);
        }
    }

    /// Whether the ready arrival `at` can start now.
    fn can_start(&self, at: usize) -> bool {
        let Some(arrival) = self.run.book.ready.get(at) else {
            return false;
        };
        if self.busy(&arrival.step, arrival.attempt) {
            return false;
        }
        // An agent step past the run's agents at once waits its turn.
        !self.run.is_agent(&arrival.step) || self.run.agents_working() < self.agents_at_once
    }

    /// Whether an attempt of `step` other than `except` runs, waits on the
    /// person, or waits to be tried again.
    fn busy(&self, step: &str, except: Option<u32>) -> bool {
        self.run.steps.iter().any(|r| {
            r.step_id == step
                && Some(r.attempt) != except
                && (matches!(r.state, StepState::Running | StepState::NeedsYou)
                    || (r.state == StepState::Waiting && r.retry_at.is_some()))
        })
    }

    /// An arrival at `step`: its join, its side effect, its input, then
    /// queued (or held while the run has failed).
    fn arrive(&mut self, step: &str, reason: StartReason) -> Done {
        let node = self.node(step)?;
        if let Some(join) = node.join_strategy {
            if self.run.book.joined.contains(step) || !self.join_met(step, join) {
                return Ok(());
            }
            self.grow(Delta {
                add: json_len(step).saturating_add(1),
                remove: 0,
            })?;
            self.run.book.joined.insert(step.to_owned());
            self.dirty = true;
        }
        if node.effect == Some(Effect::SideEffecting) {
            if let Some(prior) = self.run.state.nodes.get(step).cloned() {
                return self.reuse(&node, &prior);
            }
        }
        let own = matches!(
            node.kind(),
            StepKind::Trigger | StepKind::Gate | StepKind::Transform
        );
        let input = match &node.input {
            Some(mapping) => {
                with_state_value(&mut self.run.state, |value| steps::input(mapping, value))?
            }
            // The engine's own steps read the state when they run.
            None if own => String::new(),
            None => self.run.state.output.clone(),
        };
        self.queue(Arrival {
            step: step.to_owned(),
            input,
            reason,
            attempt: None,
        })
    }

    /// Whether `step`'s join is met: `all`, `any` or `nOfM` (at most the
    /// source count) of its forward sources have completed.
    fn join_met(&self, step: &str, join: JoinStrategy) -> bool {
        let mut sources: Vec<&str> = Vec::new();
        for edge in &self.run.flow.edges {
            if let Edge::Sequence { from, to } | Edge::Conditional { from, to, .. } = edge {
                if to == step && !sources.contains(&from.as_str()) {
                    sources.push(from);
                }
            }
        }
        let required = match join {
            JoinStrategy::All => sources.len(),
            JoinStrategy::Any => 1,
            // The number is checked: a whole number from 1 to 1,000.
            JoinStrategy::NOfM { n_of_m } => (n_of_m.max(0.0) as usize).min(sources.len()),
        };
        let arrived = sources
            .iter()
            .filter(|s| self.run.book.completions.get(**s).copied().unwrap_or(0) > 0)
            .count();
        arrived >= required
    }

    /// A side-effecting step that already succeeded: it is not run again;
    /// its output is used again and routed, with no execution and no
    /// completion.
    fn reuse(&mut self, node: &TaskStep, prior: &Value) -> Done {
        let text = match prior {
            Value::String(s) => s.clone(),
            other => js_stringify(Some(other)),
        };
        let exit = Self::success_exit(&node.id);
        self.grow(self.output_delta(&text) + self.last_exit_delta(&exit))?;
        self.run.state.output = text;
        self.run.state.last_exit = Some(exit);
        self.dirty = true;
        self.route_exit(node)
    }

    /// Queues an arrival, or holds it while the run has failed.
    fn queue(&mut self, arrival: Arrival) -> Done {
        self.grow(Delta {
            add: json_len(&arrival).saturating_add(1),
            remove: 0,
        })?;
        if self.run.row.failure.is_some() {
            self.run.book.held.push(arrival);
        } else {
            self.run.book.ready.push_back(arrival);
        }
        self.dirty = true;
        Ok(())
    }

    /// Holds an arrival that could not start.
    fn hold(&mut self, arrival: Arrival) {
        self.force_grow(Delta {
            add: json_len(&arrival).saturating_add(1),
            remove: 0,
        });
        self.run.book.held.push(arrival);
        self.dirty = true;
    }

    /// One execution of an arrival's step: the engine's own steps run at
    /// once, the runner's are asked for.
    fn execute(&mut self, arrival: Arrival) -> Done {
        if self.run.row.executions >= MAX_EXECUTIONS {
            self.hold(arrival);
            return Err(Halt::Failure(TOO_MANY_STEPS.to_owned()));
        }
        let node = self.node(&arrival.step)?;
        let attempt = arrival.attempt.unwrap_or_else(|| {
            self.run
                .last_attempt(&node.id)
                .map_or(1, |r| r.attempt.saturating_add(1))
        });
        let old_tries = self.run.book.tries.get(&node.id).copied();
        let tries = match arrival.reason {
            StartReason::Retry { .. } => old_tries.unwrap_or(0).saturating_add(1),
            StartReason::First | StartReason::SentBack { .. } | StartReason::Again => 1,
        };
        self.grow(Self::counter(&node.id, old_tries, tries))?;
        self.run.book.tries.insert(node.id.clone(), tries);
        self.run.row.executions = self.run.row.executions.saturating_add(1);
        self.dirty = true;
        let mapped = node.input.is_some().then(|| arrival.input.clone());
        match &node.config {
            StepConfig::Gate(gate) => self.run_gate(&node, attempt, &gate.assertions, mapped),
            StepConfig::Transform(transform) => {
                let expression = transform.expression.clone();
                self.run_transform(&node, attempt, &expression, mapped)
            }
            StepConfig::Trigger(_) => self.run_gate(&node, attempt, &[], None),
            StepConfig::Agent(_)
            | StepConfig::Tool(_)
            | StepConfig::Script(_)
            | StepConfig::Subflow(_)
            | StepConfig::Publish(_) => self.start(&node, attempt, arrival),
        }
    }

    /// A gate runs: it passes when every assertion holds, else it rejects.
    fn run_gate(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        assertions: &[helmsmith_flow_spec::Assertion],
        mapped: Option<String>,
    ) -> Done {
        let id = node.id.as_str();
        let attempts = self.run.state.attempts.get(id).copied().unwrap_or(0.0);
        let verdict = self.with_input(mapped, |state| {
            with_state_value(state, |value| steps::gate(assertions, attempts, value))
        })?;
        let mut row = self.new_row(id, attempt, StepState::Done);
        row.started_at = Some(self.now);
        row.ended_at = Some(self.now);
        match verdict {
            None if approval_of(node).is_some() => {
                // It passed: its success waits on the person's decision.
                row.state = StepState::Running;
                row.ended_at = None;
                self.put_row(row);
                return self.hold_for_approval(node, attempt, None);
            }
            None => {
                let exit = Self::success_exit(id);
                self.grow(self.last_exit_delta(&exit) + self.completion_delta(id))?;
                self.put_row(row);
                self.run.state.last_exit = Some(exit);
                self.add_completion(node);
            }
            Some(payload) => {
                row.output_text = Some(preview(&payload.reason).to_owned());
                let exit = NodeExit {
                    node_id: id.to_owned(),
                    kind: ExitKind::Reject,
                    error_name: None,
                    error_message: None,
                };
                let delta = row_delta(None, &row)
                    + self.last_exit_delta(&exit)
                    + member(
                        json_len(id),
                        json_len(&payload.attempt),
                        json_len(&attempts),
                    )
                    + member(
                        json_len("rejectionPayload"),
                        json_len(&payload),
                        json_len(&self.run.state.rejection_payload),
                    );
                self.grow(delta)?;
                self.put_row(row);
                self.run
                    .state
                    .attempts
                    .insert(id.to_owned(), payload.attempt);
                self.run.state.rejection_payload = Some(payload);
                self.run.state.last_exit = Some(exit);
            }
        }
        self.route_exit(node)
    }

    /// A transform runs: its expression's value is its output.
    fn run_transform(
        &mut self,
        node: &TaskStep,
        attempt: u32,
        expression: &Expression,
        mapped: Option<String>,
    ) -> Done {
        let text = self.with_input(mapped, |state| {
            with_state_value(state, |value| steps::transform(expression, value))
        })?;
        let mut row = self.new_row(&node.id, attempt, StepState::Running);
        row.started_at = Some(self.now);
        self.put_row(row);
        if approval_of(node).is_some() {
            if let Checked::Ok { json, .. } = node_io::check(node, &text) {
                return self.hold_for_approval(node, attempt, Some((text, json)));
            }
        }
        let errored = self.output_of(node, attempt, text, true)?;
        self.after_exit(node, attempt, errored)
    }

    /// Runs `f` on the state with `$.output` the step's mapped input, as
    /// flow-spec hands a step with an input mapping its input; then puts
    /// `$.output` back.
    fn with_input<R>(
        &mut self,
        mapped: Option<String>,
        f: impl FnOnce(&mut FlowRunState) -> R,
    ) -> R {
        let Some(input) = mapped else {
            return f(&mut self.run.state);
        };
        let kept = std::mem::replace(&mut self.run.state.output, input);
        let answer = f(&mut self.run.state);
        self.run.state.output = kept;
        answer
    }

    /// A runner's step starts: its attempt row `running`, with the input
    /// it starts with, and the start asked for.
    fn start(&mut self, node: &TaskStep, attempt: u32, arrival: Arrival) -> Done {
        let id = node.id.as_str();
        let old = self.row(id, attempt).cloned();
        let input = match (&old, arrival.attempt) {
            (Some(row), Some(_)) => row.input_text.clone().unwrap_or_default(),
            _ => arrival.input,
        };
        let mut row = old
            .clone()
            .unwrap_or_else(|| self.new_row(id, attempt, StepState::Running));
        row.state = StepState::Running;
        row.started_at = Some(self.now);
        row.retry_at = None;
        row.note = None;
        // An agent's limit is armed when its own turn begins (`TurnBegan`), never
        // while it waits in the daemon's queue; each attempt has the whole limit.
        if self.run.book.time_left.remove(id).is_some() {
            self.dirty = true;
        }
        row.deadline_at = if node.kind() == StepKind::Agent {
            None
        } else {
            self.deadline(node)?
        };
        row.input_text = Some(input.clone());
        self.grow(row_delta(old.as_ref(), &row))?;
        self.put_row(row);
        self.actions.push(Action::Start(Box::new(StepStart {
            run_id: self.run.row.id,
            intent_id: self.run.row.intent_id,
            flow_id: self.run.row.flow_id.clone(),
            step: node.clone(),
            attempt,
            input,
            reason: arrival.reason,
            guidance: self.run.state.steering.clone(),
        })));
        Ok(())
    }

    // ---- the run's end

    /// Ends the run when nothing runs, nothing is ready and no retry waits;
    /// else sets it `needs_you` or `running`. Then, when anything changed,
    /// the run's version rises by one and every row written takes it.
    fn finish(&mut self) {
        if !self.run.ended() {
            let retry_waits = self
                .run
                .steps
                .iter()
                .any(|r| r.state == StepState::Waiting && r.retry_at.is_some());
            if !self.run.anything_live() && self.run.book.ready.is_empty() && !retry_waits {
                let (mut state, mut failure, mut output) = ending(self.run);
                // The flow's output is stored with the run: it counts in its 8 MB.
                if let Some(text) = &output {
                    let grown = self.grow(Delta {
                        add: text.len(),
                        remove: 0,
                    });
                    if grown.is_err() {
                        state = RunState::Failed;
                        failure = Some(TOO_LARGE.to_owned());
                        output = None;
                    }
                }
                self.run.row.state = state;
                self.run.row.failure = failure;
                self.run.row.output_json = output;
                self.run.row.ended_at = Some(self.now);
                self.dirty = true;
            } else {
                let needs_you = self
                    .run
                    .steps
                    .iter()
                    .any(|r| r.state == StepState::NeedsYou);
                let state = if needs_you {
                    RunState::NeedsYou
                } else {
                    RunState::Running
                };
                if self.run.row.state != state {
                    self.run.row.state = state;
                    self.dirty = true;
                }
            }
        }
        if self.dirty {
            self.run.row.version = self.run.row.version.saturating_add(1);
            let version = self.run.row.version;
            for row in &mut self.run.steps {
                if self
                    .run
                    .changed
                    .contains(&(row.step_id.clone(), row.attempt))
                {
                    row.version = version;
                }
            }
        }
    }
}

/// The run's first rows: the trigger done, and its routes' arrivals
/// queued. The run is at version 1, every row with it.
pub(super) fn first_run(id: FlowRunId, new: &NewRun, now: DateTime<Utc>) -> Run {
    let flow = new.flow.flow().clone();
    let trigger = flow
        .nodes
        .iter()
        .find(|n| n.kind() == StepKind::Trigger)
        .cloned();
    let mut state = FlowRunState::new(id.to_string(), new.input.clone());
    let row = RunRow {
        id,
        intent_id: new.intent_id,
        goal_id: new.goal_id.clone(),
        flow_id: new.flow_id.clone(),
        revision: new.revision.clone(),
        flow_json: serde_json::to_string(&flow).unwrap_or_default(),
        state: RunState::Running,
        executions: 0,
        started_at: now,
        ended_at: None,
        output_json: None,
        failure: None,
        version: 0,
    };
    let mut run = Run {
        row,
        flow,
        steps: Vec::new(),
        state: FlowRunState::new(id.to_string(), Value::Null),
        book: Book::default(),
        changed: Default::default(),
        stored_bytes: 0,
    };
    let ctx = Ctx {
        now,
        agents_at_once: u32::MAX,
    };
    let Some(trigger) = trigger else {
        run.state = state;
        let mut engine = Engine::new(&mut run, &ctx);
        engine.halt(Halt::Engine(EngineError::UnknownStep(String::new())), "");
        engine.finish();
        return run;
    };
    let output = new.trigger_output.clone();
    state.output.clone_from(&output);
    state
        .nodes
        .insert(trigger.id.clone(), Value::String(output.clone()));
    state.last_exit = Some(Engine::success_exit(&trigger.id));
    run.state = state;
    run.book.completions.insert(trigger.id.clone(), 1);
    run.book.tries.insert(trigger.id.clone(), 1);
    run.row.executions = 1;
    let mut trigger_row = StepRow {
        run_id: id,
        step_id: trigger.id.clone(),
        attempt: 1,
        state: StepState::Done,
        intent_id: None,
        agent_id: None,
        error_name: None,
        error_message: None,
        output_text: Some(preview(&output).to_owned()),
        output_json: None,
        started_at: Some(now),
        ended_at: Some(now),
        deadline_at: None,
        retry_at: None,
        needs_you: None,
        note: None,
        input_text: None,
        stop_owed: false,
        version: 0,
    };
    trigger_row.version = 0;
    run.steps.push(trigger_row);
    run.stored_bytes = stored_size(&state_json(&run.state, &run.book), &run.steps, None);
    let mut engine = Engine::new(&mut run, &ctx);
    let done = engine.route_exit(&trigger);
    engine.settle(done, &trigger.id);
    engine.take_pending();
    engine.finish();
    // The first write: version 1, every row written.
    run.row.version = 1;
    run.changed = run
        .steps
        .iter()
        .map(|r| (r.step_id.clone(), r.attempt))
        .collect();
    for row in &mut run.steps {
        row.version = 1;
    }
    run
}
