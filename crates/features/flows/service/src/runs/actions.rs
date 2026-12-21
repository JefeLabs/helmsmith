//! What a person does to a run: Stop, Retry from a step, and the step
//! actions (Step done, Run step again, a merge, an approval's decision).
//! Each checks the run under its lock; a runner's part goes through the
//! run's outbox, in commit order, and is awaited with no lock held.

use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_protocol::flow_run::{
    FlowRun, MergeHow, NeedsYouReason, RunState, StepDecisionRequest, StepState,
};
use helmsmith_protocol::ids::FlowRunId;
use helmsmith_protocol::intent::IntentState;

use super::{FlowRunError, FlowRuns};
use crate::engine::{Event, Run, StepAction, MAX_EXECUTIONS};
use crate::rows::runs::{FlowRunRows, StepRow};

/// Stop on a run that has ended.
pub const STOP_ENDED: &str = "This run has ended, so there is nothing to stop.";
/// Retry on a run that has not failed.
pub const NOT_A_FAILED_RUN: &str = "Only a failed run can be tried again from a step.";
/// Retry or "Run step again" on a run whose intent is resolved.
pub const INTENT_RESOLVED: &str =
    "This run's intent is resolved, so the run cannot be tried again.";
/// Retry on a run that made its 200 executions.
pub const NO_MORE_STEPS: &str = "This run has used its 200 steps, so it cannot be tried again.";
/// Done or again on a step that is not running or waiting on the person.
pub const NOT_RUNNING: &str = "is not running or waiting on you.";
/// A merge on a step that is not waiting on one.
pub const NOT_WAITING_ON_A_MERGE: &str = "is not waiting on a merge.";
/// The most characters a decision's guidance holds, all fields together.
pub const MAX_STEERING_CHARS: usize = 4_000;

/// The step's live attempt: its last, running or waiting on the person.
fn live_attempt<'a>(run: &'a Run, step: &str) -> Option<&'a StepRow> {
    run.last_attempt(step)
        .filter(|r| matches!(r.state, StepState::Running | StepState::NeedsYou))
}

/// The times a gate turned the work down, when its last attempt failed past
/// its reject edge's limit.
fn past_its_limit(run: &Run, step: &str) -> Option<u64> {
    let node = run.node(step)?;
    if node.kind() != helmsmith_flow_spec::StepKind::Gate {
        return None;
    }
    let max = run.flow.edges.iter().find_map(|e| match e {
        helmsmith_flow_spec::Edge::Reject {
            from, max_attempts, ..
        } if from == step => {
            Some(max_attempts.unwrap_or(crate::engine::router::DEFAULT_REJECT_LIMIT))
        }
        _ => None,
    })?;
    let made = run.state.attempts.get(step).copied().unwrap_or(0.0);
    // The counts are whole numbers.
    (made >= max).then(|| made.max(0.0) as u64)
}

impl FlowRuns {
    /// Stops the run: every live attempt ended and its stop owed, in one
    /// transaction, then each stop delivered and its mark cleared. A run
    /// this build cannot read is stopped by its columns alone.
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `WrongState` for a run that has ended; `Store`.
    pub async fn stop(&self, id: FlowRunId) -> Result<FlowRun, FlowRunError> {
        {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            match self.load(id).await {
                Ok(run) if run.ended() => {
                    return Err(FlowRunError::WrongState(STOP_ENDED.to_owned()))
                }
                Ok(run) => self.commit(run, Event::Stop).await?,
                Err(FlowRunError::RunUnreadable) => self.stop_unreadable(id).await?,
                Err(e) => return Err(e),
            }
        }
        self.deliver(id).await;
        self.get(id, false).await
    }

    /// Stop for a run this build cannot read: its state and end set by
    /// their columns alone, and the stops owed for its live attempts put on
    /// its outbox. The caller holds the run's lock.
    async fn stop_unreadable(&self, id: FlowRunId) -> Result<(), FlowRunError> {
        let store = &self.parts().store;
        if !store.stop_by_columns(id, self.parts().clock.now()).await? {
            return Err(FlowRunError::WrongState(STOP_ENDED.to_owned()));
        }
        let owed = store
            .owed_stops()
            .await?
            .into_iter()
            .filter(|(run, _, _)| *run == id)
            .map(|(_, step, attempt)| (step, attempt))
            .collect();
        self.push_stops(id, owed);
        Ok(())
    }

    /// Retry from `step` on a failed run.
    ///
    /// # Errors
    ///
    /// In order: `RunNotFound`, `RunUnreadable`; `WrongState` for a run that
    /// has not failed, or whose intent is resolved; `StepNotFound`;
    /// `WrongState` for a step whose last attempt did not fail, a gate past
    /// its reject limit, and a run that made its 200 executions; `Store`.
    pub async fn retry(&self, id: FlowRunId, step: &str) -> Result<FlowRun, FlowRunError> {
        {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            let run = self.load(id).await?;
            if run.row.state != RunState::Failed {
                return Err(FlowRunError::WrongState(NOT_A_FAILED_RUN.to_owned()));
            }
            self.intent_still_sent(&run).await?;
            if run.node(step).is_none() {
                return Err(FlowRunError::StepNotFound(step.to_owned()));
            }
            if run.last_attempt(step).map(|r| r.state) != Some(StepState::Failed) {
                return Err(FlowRunError::WrongState(format!(
                    "{step} did not fail, so the run cannot be tried again from it."
                )));
            }
            if let Some(n) = past_its_limit(&run, step) {
                return Err(FlowRunError::WrongState(format!(
                    "{step} turned the work down {n} times, the most the flow allows, so the run cannot be tried again from it."
                )));
            }
            if run.row.executions >= MAX_EXECUTIONS {
                return Err(FlowRunError::WrongState(NO_MORE_STEPS.to_owned()));
            }
            self.commit(
                run,
                Event::RetryFrom {
                    step: step.to_owned(),
                },
            )
            .await?;
        }
        self.deliver(id).await;
        self.get(id, false).await
    }

    /// `WrongState` unless the run's intent is still `Sent`.
    async fn intent_still_sent(&self, run: &Run) -> Result<(), FlowRunError> {
        let intent = self.parts().store.get_intent(run.row.intent_id).await?;
        if intent.is_some_and(|i| i.state == IntentState::Sent) {
            Ok(())
        } else {
            Err(FlowRunError::WrongState(INTENT_RESOLVED.to_owned()))
        }
    }

    /// Step done: the runner is told to end the step's live attempt (running,
    /// or waiting on the person with a question of its agent's).
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `RunUnreadable`; `StepNotFound`; `WrongState`;
    /// `ActionRefused` with the runner's sentence; `Store`.
    pub async fn step_done(&self, id: FlowRunId, step: &str) -> Result<FlowRun, FlowRunError> {
        self.act(id, step, StepAction::Done, agent_s_step).await
    }

    /// A merge conflict goes on as `how` says.
    ///
    /// # Errors
    ///
    /// As [`Self::step_done`], for a step that waits on a merge.
    pub async fn step_merge(
        &self,
        id: FlowRunId,
        step: &str,
        how: MergeHow,
    ) -> Result<FlowRun, FlowRunError> {
        self.act(id, step, StepAction::Merge(how), |row| {
            row.state == StepState::NeedsYou
                && row
                    .needs_you
                    .as_ref()
                    .is_some_and(|n| n.reason == NeedsYouReason::MergeConflict)
        })
        .await
    }

    /// The runner's part of a person's action, through the run's outbox,
    /// its answer awaited with no lock held.
    async fn act(
        &self,
        id: FlowRunId,
        step: &str,
        action: StepAction,
        allowed: impl Fn(&StepRow) -> bool,
    ) -> Result<FlowRun, FlowRunError> {
        let answered = {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            let run = self.load(id).await?;
            if run.node(step).is_none() {
                return Err(FlowRunError::StepNotFound(step.to_owned()));
            }
            let Some(live) = live_attempt(&run, step).filter(|row| allowed(row)) else {
                let wrong = match action {
                    StepAction::Merge(_) => NOT_WAITING_ON_A_MERGE,
                    StepAction::Decide(_) => {
                        return Err(FlowRunError::NoDecisionPending(step.to_owned()))
                    }
                    StepAction::Done | StepAction::Again | StepAction::MergeWork => NOT_RUNNING,
                };
                return Err(FlowRunError::WrongState(format!("{step} {wrong}")));
            };
            self.push_act(id, step, live.attempt, action)
        };
        self.deliver(id).await;
        match answered.await {
            Ok(Ok(())) => self.get(id, false).await,
            Ok(Err(refused)) => Err(FlowRunError::ActionRefused(refused.message)),
            Err(_) => Err(FlowRunError::Panicked),
        }
    }

    /// "Run step again": the step's live attempt ended, its stop owed, and
    /// its next one started with the same input.
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `RunUnreadable`; `StepNotFound`; `WrongState` for a
    /// step not running nor waiting on the person, or a run whose intent is
    /// resolved; `Store`.
    pub async fn step_again(&self, id: FlowRunId, step: &str) -> Result<FlowRun, FlowRunError> {
        {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            let run = self.load(id).await?;
            if run.node(step).is_none() {
                return Err(FlowRunError::StepNotFound(step.to_owned()));
            }
            if !live_attempt(&run, step).is_some_and(agent_s_step) {
                return Err(FlowRunError::WrongState(format!("{step} {NOT_RUNNING}")));
            }
            self.intent_still_sent(&run).await?;
            self.commit(
                run,
                Event::Again {
                    step: step.to_owned(),
                },
            )
            .await?;
        }
        self.deliver(id).await;
        self.get(id, false).await
    }

    /// A decision, in order: the guidance's length; the run and the step;
    /// then the step's live attempt: waiting on its approval, the guidance
    /// must name only the approval's fields and give each required one, then
    /// the decision is applied; waiting on a publish step's public question,
    /// it takes no guidance, and the runner is given the answer. A step
    /// waiting on anything else has no decision pending.
    ///
    /// # Errors
    ///
    /// `SteeringTooLong` over 4,000 characters of guidance in all;
    /// `RunNotFound`; `RunUnreadable`; `StepNotFound`; `InvalidSteering`;
    /// `SteeringNotAsked`; `NoDecisionPending`; `ActionRefused`; `Store`.
    pub async fn decide(
        &self,
        id: FlowRunId,
        step: &str,
        request: StepDecisionRequest,
    ) -> Result<FlowRun, FlowRunError> {
        let chars: usize = request.steering.values().map(|v| v.chars().count()).sum();
        if chars > MAX_STEERING_CHARS {
            return Err(FlowRunError::SteeringTooLong);
        }
        let public = {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            let run = self.load(id).await?;
            let Some(node) = run.node(step).cloned() else {
                return Err(FlowRunError::StepNotFound(step.to_owned()));
            };
            let live = live_attempt(&run, step);
            if live.is_some_and(public_question) {
                if !request.steering.is_empty() {
                    return Err(FlowRunError::SteeringNotAsked);
                }
                true
            } else if live.is_some_and(crate::engine::held_on_approval) {
                check_steering(&node, step, &request)?;
                let event = Event::Decide {
                    step: step.to_owned(),
                    decision: request.decision,
                    steering: request.steering.clone(),
                };
                self.commit(run, event).await?;
                false
            } else {
                return Err(FlowRunError::NoDecisionPending(step.to_owned()));
            }
        };
        if public {
            // A publish step's public question: answered by the runner,
            // through the run's outbox.
            let action = StepAction::Decide(request.decision);
            return self.act(id, step, action, public_question).await;
        }
        self.deliver(id).await;
        self.get(id, false).await
    }
}

/// Whether `row` waits on the person's answer to its public question.
fn public_question(row: &StepRow) -> bool {
    row.state == StepState::NeedsYou
        && row
            .needs_you
            .as_ref()
            .is_some_and(|n| n.reason == NeedsYouReason::PublicRepository)
}

/// The guidance of a decision on `node`'s approval: each field one the
/// approval asks for, and each required one given and not empty.
fn check_steering(
    node: &helmsmith_flow_spec::TaskStep,
    step: &str,
    request: &StepDecisionRequest,
) -> Result<(), FlowRunError> {
    let fields = node
        .tags
        .as_ref()
        .and_then(|t| t.approval.as_ref())
        .and_then(|a| a.steering_inputs.as_ref())
        .map(|inputs| inputs.fields.clone())
        .unwrap_or_default();
    for field in request.steering.keys() {
        if !fields.iter().any(|f| &f.name == field) {
            return Err(FlowRunError::InvalidSteering(format!(
                "{step} asks for no {field}."
            )));
        }
    }
    for field in fields.iter().filter(|f| f.required == Some(true)) {
        let given = request
            .steering
            .get(&field.name)
            .is_some_and(|text| !text.trim().is_empty());
        if !given {
            return Err(FlowRunError::InvalidSteering(format!(
                "{step} needs {}.",
                field.name
            )));
        }
    }
    Ok(())
}

/// Whether an attempt is one a person may end or start again: running, or
/// waiting on the person with a question of its agent's.
fn agent_s_step(row: &StepRow) -> bool {
    match row.state {
        StepState::Running => true,
        StepState::NeedsYou => row
            .needs_you
            .as_ref()
            .is_some_and(|n| n.reason == NeedsYouReason::Agent),
        StepState::Waiting | StepState::Done | StepState::Failed | StepState::NotReached => false,
    }
}
