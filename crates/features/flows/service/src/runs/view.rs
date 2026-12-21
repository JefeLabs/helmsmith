//! A run as the wire shows it: every step of its flow in the flow's order,
//! each as its last attempt left it, with every attempt; and a run this
//! build cannot read, from whatever of its row reads.

use chrono::{DateTime, Utc};
use helmsmith_protocol::flow_run::{
    ApprovalWaiting, FlowRun, FlowRunStep, NeedsYouItem, NeedsYouReason, RunState, StepAttempt,
    StepState,
};
use helmsmith_protocol::ids::IntentId;
use serde_json::Value;

use super::error::RUN_UNREADABLE;
use crate::engine::{preview, step_states, Run};
use crate::rows::runs::{RawRun, RunRow, StepRow};

/// The note of a step a failure holds.
fn held_note(failed: &str) -> String {
    format!("Waiting: {failed} failed, so nothing new starts until it is tried again.")
}

/// The note of an agent step that waits on the run's agents at once.
fn limited_note(working: u32) -> String {
    if working == 1 {
        "Waiting: this run already has 1 agent working.".to_owned()
    } else {
        format!("Waiting: this run already has {working} agents working.")
    }
}

/// flow-spec's word for a step's kind.
fn kind_word(run: &Run, id: &str) -> String {
    run.node(id)
        .and_then(|node| serde_json::to_value(node.kind()).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn attempt_of(row: &StepRow) -> StepAttempt {
    StepAttempt {
        attempt: row.attempt,
        state: row.state,
        started_at: row.started_at,
        ended_at: row.ended_at,
        error_name: row.error_name.clone(),
    }
}

fn step_of(run: &Run, id: String, state: StepState, attempt: u32) -> FlowRunStep {
    let rows: Vec<&StepRow> = run.attempts_of(&id).collect();
    let last = rows.last().copied();
    let held = state == StepState::Waiting && run.row.failure.is_some() && run.is_held(&id);
    // A ready agent step left in the queue waits on the run's agents at once.
    let limited = state == StepState::Waiting
        && run.is_agent(&id)
        && run.book.ready.iter().any(|arrival| arrival.step == id);
    let note = match (last.and_then(|r| r.note.clone()), held, limited) {
        (Some(note), _, _) => Some(note),
        (None, true, _) => run.book.failed_step.as_deref().map(held_note),
        (None, false, true) => Some(limited_note(run.agents_working())),
        (None, false, false) => None,
    };
    FlowRunStep {
        kind: kind_word(run, &id),
        state,
        attempt,
        intent_id: last.and_then(|r| r.intent_id),
        agent_id: last.and_then(|r| r.agent_id),
        error_name: last.and_then(|r| r.error_name.clone()),
        error_message: last.and_then(|r| r.error_message.clone()),
        output_preview: last
            .and_then(|r| r.output_text.as_deref().or(r.output_json.as_deref()))
            .map(|text| preview(text).to_owned()),
        started_at: last.and_then(|r| r.started_at),
        ended_at: last.and_then(|r| r.ended_at),
        note,
        attempts: rows.iter().map(|r| attempt_of(r)).collect(),
        approval: last.and_then(|row| approval_waiting(run, &id, row)),
        id,
    }
}

/// What a step waiting on its approval shows: since when, its deadline, the
/// role of its tag, and the guidance's fields.
fn approval_waiting(run: &Run, id: &str, row: &StepRow) -> Option<ApprovalWaiting> {
    let held = row.needs_you.as_ref()?;
    if row.state != StepState::NeedsYou || held.reason != NeedsYouReason::Approval {
        return None;
    }
    let tag = run.node(id)?.tags.as_ref()?.approval.as_ref()?;
    Some(ApprovalWaiting {
        since: held.since,
        deadline: row.deadline_at,
        role: tag.assignee_role.clone(),
        fields: tag
            .steering_inputs
            .as_ref()
            .map(|inputs| inputs.fields.iter().map(|f| f.name.clone()).collect())
            .unwrap_or_default(),
    })
}

/// The run as the wire shows it; with `nodes`, every step's full output.
pub(crate) fn of_run(run: &Run, nodes: bool) -> FlowRun {
    let steps = step_states(run)
        .into_iter()
        .map(|(id, state, attempt)| step_of(run, id, state, attempt))
        .collect();
    let needs_you = run
        .steps
        .iter()
        .filter(|r| r.state == StepState::NeedsYou)
        .filter_map(|r| {
            r.needs_you.as_ref().map(|n| NeedsYouItem {
                step: r.step_id.clone(),
                reason: n.reason,
                message: n.message.clone(),
            })
        })
        .collect();
    let row = &run.row;
    FlowRun {
        id: row.id,
        intent_id: row.intent_id,
        goal_id: row.goal_id.clone(),
        flow_id: row.flow_id.clone(),
        revision: row.revision.clone(),
        state: row.state,
        started_at: row.started_at,
        ended_at: row.ended_at,
        branch: None,
        steps,
        needs_you,
        output: row
            .output_json
            .as_deref()
            .and_then(|json| serde_json::from_str::<Value>(json).ok()),
        failure: row.failure.clone(),
        executions: row.executions,
        copies: Vec::new(),
        nodes: nodes.then(|| run.state.nodes.clone()),
    }
}

/// A run whose row reads but whose flow, state or steps this build cannot
/// take up.
pub(crate) fn of_row(row: &RunRow) -> FlowRun {
    FlowRun {
        id: row.id,
        intent_id: row.intent_id,
        goal_id: row.goal_id.clone(),
        flow_id: row.flow_id.clone(),
        revision: row.revision.clone(),
        state: row.state,
        started_at: row.started_at,
        ended_at: row.ended_at,
        branch: None,
        steps: Vec::new(),
        needs_you: Vec::new(),
        output: None,
        failure: Some(RUN_UNREADABLE.to_owned()),
        executions: row.executions,
        copies: Vec::new(),
        nodes: None,
    }
}

/// A run whose row does not read, from the columns that do; each that does
/// not is its empty value (text `""`, `started_at` the Unix epoch, a state
/// `failed`).
pub(crate) fn of_raw(raw: &RawRun) -> FlowRun {
    FlowRun {
        id: raw.id,
        intent_id: raw.intent_id.unwrap_or(IntentId(uuid::Uuid::nil())),
        goal_id: None,
        flow_id: raw.flow_id.clone().unwrap_or_default(),
        revision: raw.revision.clone().unwrap_or_default(),
        state: raw.state.unwrap_or(RunState::Failed),
        started_at: raw.started_at.unwrap_or(DateTime::<Utc>::UNIX_EPOCH),
        ended_at: raw.ended_at,
        branch: None,
        steps: Vec::new(),
        needs_you: Vec::new(),
        output: None,
        failure: Some(RUN_UNREADABLE.to_owned()),
        executions: 0,
        copies: Vec::new(),
        nodes: None,
    }
}
