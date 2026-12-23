//! What the calendar's week draws: each due time, run and missed time as an
//! item in this computer's zone, with its outcome and its words.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use helmsmith_desktop_model::times::LocalZone;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    Routine, RoutineRun, RunOutcome, RunState, ScheduleSpan, StartedBy,
};

use crate::history_vm::{state_text, WAITING_TO_START_TEXT};
use crate::list_vm::{run_state_text, shown_label};

/// The switch's words.
pub const LIST_LABEL: &str = "List";
pub const CALENDAR_LABEL: &str = "Calendar";
/// The toolbar's words.
pub const WEEK_LABEL: &str = "Week";
pub const MONTH_LABEL: &str = "Month";
pub const TODAY_LABEL: &str = "Today";
pub const PREVIOUS_WEEK_LABEL: &str = "Previous week";
pub const NEXT_WEEK_LABEL: &str = "Next week";
pub const PREVIOUS_MONTH_LABEL: &str = "Previous month";
pub const NEXT_MONTH_LABEL: &str = "Next month";
/// While a read is out and nothing is drawn yet.
pub const CALENDAR_READING_TEXT: &str = "Reading the calendar…";
/// A read that failed; plan 2's `Try again` follows it.
pub const CALENDAR_FAILED_TEXT: &str = "Could not read the calendar.";
/// A due time's word.
pub const DUE_TEXT: &str = "Due";
/// Who started a run, in a block's text: a run by hand, a catch-up.
pub const BY_YOU_TEXT: &str = ", by you";
pub const LATE_TEXT: &str = ", late";

/// What the week's items are read from.
pub struct CalendarInput<'a> {
    pub span: &'a ScheduleSpan,
    pub routines: &'a [Routine],
    pub now: DateTime<Utc>,
    pub zone: &'a dyn LocalZone,
}

/// One due time, run or missed time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarItem {
    /// `due-{routine}-{unix}`, `run-{run}` or `missed-{run}-{unix}`.
    pub key: String,
    pub routine: RoutineId,
    pub at: DateTime<Utc>,
    pub outcome: RunOutcome,
    pub by_hand: bool,
    /// The block's name and tooltip.
    pub text: String,
}

/// The token an outcome is painted in.
pub fn outcome_token(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Due => "muted-foreground",
        RunOutcome::Ran => "status-ok",
        RunOutcome::Waiting => "status-info",
        RunOutcome::Skipped => "status-warn",
        RunOutcome::Missed | RunOutcome::NotRun => "status-error",
    }
}

/// Whether an outcome's block is filled; else outlined.
pub fn outcome_filled(outcome: RunOutcome) -> bool {
    !matches!(outcome, RunOutcome::Due | RunOutcome::Missed)
}

/// A time on the calendar: `8:50 AM`.
pub fn time_text(at: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    zone.local(at).format("%-I:%M %p").to_string()
}

/// A block's name and tooltip: `{label}, {time}{who}: {word}`, then
/// `: {reason}` when there is one.
fn block_text(label: &str, time: &str, who: &str, word: &str, reason: Option<&str>) -> String {
    match reason.filter(|reason| !reason.is_empty()) {
        Some(reason) => format!("{label}, {time}{who}: {word}: {reason}"),
        None => format!("{label}, {time}{who}: {word}"),
    }
}

/// The span's items before its cut, ascending by `at`; a run whose routine
/// is not listed keeps its own label.
pub fn items(input: &CalendarInput<'_>) -> Vec<CalendarItem> {
    let span = input.span;
    let listed: HashMap<RoutineId, String> = input
        .routines
        .iter()
        .map(|routine| (routine.id, shown_label(&routine.spec.label)))
        .collect();
    let label_of = |routine: RoutineId, own: &str| {
        listed
            .get(&routine)
            .cloned()
            .unwrap_or_else(|| shown_label(own))
    };
    let zone = input.zone;
    let mut items = Vec::new();
    for due in &span.due {
        let label = label_of(due.routine, &due.label);
        items.extend(due.at.iter().map(|at| CalendarItem {
            key: format!("due-{}-{}", due.routine, at.timestamp()),
            routine: due.routine,
            at: *at,
            outcome: RunOutcome::Due,
            by_hand: false,
            text: block_text(&label, &time_text(*at, zone), "", DUE_TEXT, None),
        }));
    }
    let runs: HashMap<RoutineRunId, &RoutineRun> =
        span.runs.iter().map(|run| (run.id, run)).collect();
    for run in span.runs.iter().filter(|run| run.state != RunState::Missed) {
        let queued = span.queued.contains(&run.id);
        let word = if queued {
            WAITING_TO_START_TEXT
        } else {
            state_text(run, None)
        };
        let who = match run.started_by {
            StartedBy::Schedule => "",
            StartedBy::Person => BY_YOU_TEXT,
            StartedBy::CatchUp => LATE_TEXT,
        };
        let at = run.shown_at();
        let label = label_of(run.routine_id, &run.label);
        items.push(CalendarItem {
            key: format!("run-{}", run.id),
            routine: run.routine_id,
            at,
            outcome: run.outcome(queued),
            by_hand: run.started_by == StartedBy::Person,
            text: block_text(
                &label,
                &time_text(at, zone),
                who,
                word,
                run.reason.as_deref(),
            ),
        });
    }
    for missed in &span.missed {
        let Some(run) = runs.get(&missed.run) else {
            continue;
        };
        let label = label_of(run.routine_id, &run.label);
        items.push(CalendarItem {
            key: format!("missed-{}-{}", run.id, missed.at.timestamp()),
            routine: run.routine_id,
            at: missed.at,
            outcome: RunOutcome::Missed,
            by_hand: false,
            text: block_text(
                &label,
                &time_text(missed.at, zone),
                "",
                run_state_text(RunState::Missed),
                run.reason.as_deref(),
            ),
        });
    }
    if let Some(cut) = &span.cut {
        items.retain(|item| item.at < cut.at);
    }
    items.sort_by(|a, b| (a.at, &a.key).cmp(&(b.at, &b.key)));
    items
}

/// A week's title: `Jan 11 – 17, 2027`, `Mar 29 – Apr 4, 2027`, or
/// `Dec 28, 2026 – Jan 3, 2027`.
pub fn week_title(first: NaiveDate) -> String {
    let last = first + TimeDelta::days(6);
    if first.year() != last.year() {
        format!(
            "{} – {}",
            first.format("%b %-d, %Y"),
            last.format("%b %-d, %Y")
        )
    } else if first.month() != last.month() {
        format!("{} – {}", first.format("%b %-d"), last.format("%b %-d, %Y"))
    } else {
        format!("{} – {}", first.format("%b %-d"), last.format("%-d, %Y"))
    }
}

/// A day's heading: `Mon 11`.
pub fn day_heading(day: NaiveDate) -> String {
    day.format("%a %-d").to_string()
}
