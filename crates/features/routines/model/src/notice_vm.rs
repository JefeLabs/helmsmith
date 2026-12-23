//! The notices of a routine's runs: what a live run update tells the
//! person, by the badge's rule. Only what the person did not do themselves
//! is told: a run that needs them, and a start the schedule made.

use std::fmt;

use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState, StartedBy};

use crate::list_vm::shown_label;

/// The most runs a burst posts one by one; the rest are one count.
pub const MAX_RUN_NOTICES: usize = 3;
/// The count's tag and title.
pub const MORE_TAG: &str = "routine-runs-more";
pub const MORE_TITLE: &str = "Routines";

/// One notice: its tag (a later notice of the same run replaces it), title
/// and body.
#[derive(Clone, PartialEq, Eq)]
pub struct NoticeVm {
    pub tag: String,
    pub title: String,
    pub body: String,
}

impl fmt::Debug for NoticeVm {
    /// The tag only: the title is a label, the body a daemon's sentence.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoticeVm").field("tag", &self.tag).finish()
    }
}

/// The reasons the badge leaves out: the person's own acts, the routine's
/// own changes, and a Helmsmith that does not run routines.
const NOT_COUNTED: [RunReason; 5] = [
    RunReason::RunsNotBuilt,
    RunReason::Cancelled,
    RunReason::RoutinePaused,
    RunReason::RoutineChanged,
    RunReason::RoutineDeleted,
];

/// Whether the run counts in the daemon's `runs_need_you`: the same rule as
/// its `WHERE`.
pub fn needs_you(run: &RoutineRun) -> bool {
    let state = matches!(
        run.state,
        RunState::NotRun | RunState::Failed | RunState::Missed
    ) || (run.state == RunState::Skipped
        && run.reason_code == Some(RunReason::LastRunWaiting));
    state
        && !run
            .reason_code
            .is_some_and(|code| NOT_COUNTED.contains(&code))
}

/// The run's tag: a later state of the same run replaces its notice.
pub fn notice_tag(run: &RoutineRun) -> String {
    format!("routine-run-{}", run.id)
}

/// The reason a notice says: the daemon's sentence, else its code's.
fn reason(run: &RoutineRun) -> Option<String> {
    run.reason
        .clone()
        .filter(|reason| !reason.is_empty())
        .or_else(|| run.reason_code.map(|code| code.sentence().to_owned()))
}

/// `{lead}: {reason}`, or `{lead}.` with none.
fn with_reason(lead: &str, run: &RoutineRun) -> String {
    match reason(run) {
        Some(reason) => format!("{lead}: {reason}"),
        None => format!("{lead}."),
    }
}

/// The notice of a run a live event brought, or None when it says nothing.
pub fn notice_of(run: &RoutineRun) -> Option<NoticeVm> {
    let started = run.state == RunState::Started && run.automatic;
    if !needs_you(run) && !started {
        return None;
    }
    let body = match run.state {
        RunState::Started if run.started_by == StartedBy::CatchUp => {
            "Started late, after a missed run.".to_owned()
        }
        RunState::Started => "Started on schedule.".to_owned(),
        RunState::Missed if run.missed_count > 1 => {
            with_reason(&format!("Missed {} runs", run.missed_count), run)
        }
        RunState::Missed => with_reason("Missed a run", run),
        RunState::NotRun => with_reason("Not run", run),
        RunState::Failed => with_reason("Could not start", run),
        RunState::Skipped => with_reason("Skipped", run),
        RunState::Starting | RunState::Held => return None,
    };
    Some(NoticeVm {
        tag: notice_tag(run),
        title: shown_label(&run.label),
        body,
    })
}

/// The count of the runs a burst did not post one by one.
pub fn more_notice(count: usize) -> NoticeVm {
    let body = if count == 1 {
        "1 more routine run".to_owned()
    } else {
        format!("{count} more routine runs")
    };
    NoticeVm {
        tag: MORE_TAG.to_owned(),
        title: MORE_TITLE.to_owned(),
        body,
    }
}
