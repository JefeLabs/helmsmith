//! What a routine's History draws: one row per run, newest first, with when
//! it was due (or started, or made), who started it, its state and its
//! sentence, whether it can be cancelled, and its intent and chat.

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::times::{moment_text, LocalZone};
use helmsmith_protocol::ids::{AgentId, IntentId, RoutineRunId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::routine::{RoutineRun, RunState, StartedBy};

use crate::list_vm::run_state_text;

/// History's words.
pub const HISTORY_LABEL: &str = "History";
pub const NO_RUNS_TEXT: &str = "No runs yet.";
pub const SHOW_OLDER_LABEL: &str = "Show older";
pub const CANCEL_RUN_LABEL: &str = "Cancel";
pub const OPEN_CHAT_LABEL: &str = "Open chat";
pub const OPEN_INTENT_LABEL: &str = "Open intent";
pub const WORK_WAITING_MARK: &str = "Work waiting";
/// What work waiting means, the mark's and the work line's tooltip.
pub const WORK_TIP_TEXT: &str = "Work a run committed or left in its worktree that is not pushed or merged yet. It stays until you push, merge or discard it.";
/// A run waiting to start: held, or started with its intent queued.
pub const WAITING_TO_START_TEXT: &str = "Waiting to start";

/// What the app knows of a run's intent: its state, and its open agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntentSeen {
    pub state: IntentState,
    pub open_agent: Option<AgentId>,
}

/// One row of History.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRowVm {
    pub id: RoutineRunId,
    pub when: String,
    pub who: &'static str,
    pub state: &'static str,
    pub sentence: String,
    pub cancel: bool,
    pub intent: Option<IntentId>,
    /// The run's agent while it is open in the agents' state.
    pub chat: Option<AgentId>,
    /// The run has work not yet pushed or merged.
    pub work_waiting: bool,
}

/// Who started a run: `You`, `Schedule`, `Late`.
pub fn who_text(by: StartedBy) -> &'static str {
    match by {
        StartedBy::Person => "You",
        StartedBy::Schedule => "Schedule",
        StartedBy::CatchUp => "Late",
    }
}

/// Whether a run waits to start: held, or started with its intent queued.
fn waits(run: &RoutineRun, intent: Option<&IntentSeen>) -> bool {
    run.state == RunState::Held
        || (run.state == RunState::Started
            && intent.is_some_and(|seen| seen.state == IntentState::Queued))
}

/// A run's state word.
pub fn state_text(run: &RoutineRun, intent: Option<&IntentSeen>) -> &'static str {
    if waits(run, intent) {
        WAITING_TO_START_TEXT
    } else {
        run_state_text(run.state)
    }
}

/// A missed row's sentence: `Missed {n} runs, {first} – {last}: {reason}`,
/// or `Missed 1 run, {at}: {reason}`.
pub fn missed_text(run: &RoutineRun, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let last = run.due_at.unwrap_or(run.created_at);
    let reason = run.reason.as_deref().unwrap_or_default();
    let said = if run.missed_count > 1 {
        let first = run.first_missed.unwrap_or(last);
        format!(
            "Missed {} runs, {} – {}",
            run.missed_count,
            moment_text(first, now, zone),
            moment_text(last, now, zone)
        )
    } else {
        format!("Missed 1 run, {}", moment_text(last, now, zone))
    };
    if reason.is_empty() {
        said
    } else {
        format!("{said}: {reason}")
    }
}

/// History's rows, in the order given (newest first).
pub fn run_rows(
    runs: &[RoutineRun],
    intents: &dyn Fn(IntentId) -> Option<IntentSeen>,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Vec<RunRowVm> {
    runs.iter()
        .map(|run| {
            let seen = run.intent_id.and_then(intents);
            let state = state_text(run, seen.as_ref());
            let sentence = if run.state == RunState::Missed {
                missed_text(run, now, zone)
            } else {
                match run.reason.as_deref() {
                    Some(reason) if !reason.is_empty() => format!("{state}: {reason}"),
                    _ => state.to_owned(),
                }
            };
            let when = run.due_at.or(run.started_at).unwrap_or(run.created_at);
            RunRowVm {
                id: run.id,
                when: moment_text(when, now, zone),
                who: who_text(run.started_by),
                state,
                sentence,
                cancel: waits(run, seen.as_ref()),
                intent: run.intent_id,
                chat: seen.and_then(|seen| seen.open_agent),
                work_waiting: false,
            }
        })
        .collect()
}
