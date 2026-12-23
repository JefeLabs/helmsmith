//! What the Routines view draws of its list: one row per routine, by label;
//! the view's header; and the mark on its button, the runs that need the
//! person.

use std::num::NonZeroU32;

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::times::{moment_text, LocalZone};
use helmsmith_desktop_model::words::shown_text;
use helmsmith_desktop_model::workspaces::RuntimeShape;
use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::intent::{FlowType, FlowTypeName};
use helmsmith_protocol::routine::{Routine, RunState, LABEL_MAX};

use crate::routines::RoutinesModel;
use crate::schedule_words::schedule_text;

/// The full view's button, and the view's name.
pub const ROUTINES_NAME: &str = "Routines";
/// The header's button that opens a new routine's form.
pub const NEW_ROUTINE_LABEL: &str = "New routine";
/// While the first read is out.
pub const READING_TEXT: &str = "Reading the routines…";
/// A first read that failed.
pub const READ_FAILED_TEXT: &str = "Could not read the routines.";
/// Its button.
pub const TRY_AGAIN_LABEL: &str = "Try again";
/// A list with none.
pub const EMPTY_TEXT: &str = "No routines yet.";
/// A paused routine's row, in place of its next time.
pub const PAUSED_TEXT: &str = "Paused";
/// The mark of a routine a newer Helmsmith made, and its flow type's word.
pub const NEWER_TEXT: &str = "Made by a newer Helmsmith";
/// The mark of a routine saved through the API since a person last opened it.
pub const CHANGED_OUTSIDE_TEXT: &str = "Changed outside the app";
pub const RUN_NOW_LABEL: &str = "Run now";
pub const PAUSE_LABEL: &str = "Pause";
pub const RESUME_LABEL: &str = "Resume";
pub const EDIT_LABEL: &str = "Edit";
pub const DELETE_LABEL: &str = "Delete…";
/// The flow types' words (decision 441's final names).
pub const SOLO_TEXT: &str = "Solo";
pub const CREW_TEXT: &str = "Crew";
pub const FLEET_TEXT: &str = "Fleet";

/// The view's header: "Routines on {runtime}".
pub fn header_text(runtime: &str) -> String {
    format!("Routines on {runtime}")
}

/// A label on one clean line, as the list and the form's title show it.
pub fn shown_label(label: &str) -> String {
    shown_text(label, LABEL_MAX)
}

/// "Next {moment}".
pub fn next_text(moment: &str) -> String {
    format!("Next {moment}")
}

/// "1 run needs you", "{n} runs need you".
pub fn need_you_text(count: u32) -> String {
    if count == 1 {
        "1 run needs you".to_owned()
    } else {
        format!("{count} runs need you")
    }
}

/// A flow type's word; a type a newer build wrote says so.
pub fn flow_type_text(flow_type: &FlowType) -> &'static str {
    match flow_type.name() {
        Some(FlowTypeName::Solo) => SOLO_TEXT,
        Some(FlowTypeName::Crew) => CREW_TEXT,
        Some(FlowTypeName::Fleet) => FLEET_TEXT,
        None => NEWER_TEXT,
    }
}

/// A run's state, as a word.
pub fn run_state_text(state: RunState) -> &'static str {
    match state {
        RunState::Starting => "Starting",
        RunState::Held => "Waiting to start",
        RunState::Started => "Started",
        RunState::Skipped => "Skipped",
        RunState::NotRun => "Not run",
        RunState::Missed => "Missed",
        RunState::Failed => "Failed",
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutineRowVm {
    pub id: RoutineId,
    /// On one clean line ([`shown_text`]).
    pub label: String,
    pub schedule: String,
    pub flow_type: &'static str,
    pub shape: RuntimeShape,
    /// `Next {moment}`, `Paused`, or `None` for an on-demand routine.
    pub next: Option<String>,
    /// The last run's state word.
    pub last_run: Option<String>,
    pub needs_you: Option<String>,
    pub newer: bool,
    pub changed_outside: bool,
    pub enabled: bool,
    /// It has a schedule: its row has a switch.
    pub scheduled: bool,
    pub can_run_now: bool,
    pub can_edit: bool,
    /// Not connected: the rows last known, greyed.
    pub greyed: bool,
}

/// The list's rows, by label (ASCII case ignored, then id); none while the
/// routines are not known.
pub fn rows(
    model: &RoutinesModel,
    connected: bool,
    shape: RuntimeShape,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Vec<RoutineRowVm> {
    let mut rows: Vec<RoutineRowVm> = model
        .routines()
        .unwrap_or_default()
        .iter()
        .map(|routine| row(routine, connected, shape, now, zone))
        .collect();
    rows.sort_by(|a, b| {
        (a.label.to_ascii_lowercase(), a.id).cmp(&(b.label.to_ascii_lowercase(), b.id))
    });
    rows
}

fn row(
    routine: &Routine,
    connected: bool,
    shape: RuntimeShape,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> RoutineRowVm {
    let spec = &routine.spec;
    let scheduled = spec.schedule.is_some();
    let next = match (scheduled, routine.enabled, routine.next_due_at) {
        (false, _, _) => None,
        (true, false, _) => Some(PAUSED_TEXT.to_owned()),
        (true, true, Some(at)) => Some(next_text(&moment_text(at, now, zone))),
        (true, true, None) if routine.newer => Some(PAUSED_TEXT.to_owned()),
        (true, true, None) => None,
    };
    RoutineRowVm {
        id: routine.id,
        label: shown_label(&spec.label),
        schedule: schedule_text(spec.schedule.as_ref(), routine.preset.as_ref()),
        flow_type: flow_type_text(&spec.flow_type),
        shape,
        next,
        last_run: routine
            .last_run
            .as_ref()
            .map(|run| run_state_text(run.state).to_owned()),
        needs_you: (routine.runs_need_you > 0).then(|| need_you_text(routine.runs_need_you)),
        newer: routine.newer,
        changed_outside: routine.changed_outside_app,
        enabled: routine.enabled,
        scheduled,
        can_run_now: connected && !routine.newer,
        can_edit: connected && !routine.newer,
        greyed: !connected,
    }
}

/// The mark on the view's button: the runs that need the person, and its
/// words; `None` at 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewMarkVm {
    pub count: NonZeroU32,
    pub words: String,
}

/// The mark of `model`'s runs that need the person; none at 0.
pub fn mark(model: &RoutinesModel) -> Option<ViewMarkVm> {
    let count = NonZeroU32::new(model.runs_need_you())?;
    Some(ViewMarkVm {
        count,
        words: need_you_text(count.get()),
    })
}
