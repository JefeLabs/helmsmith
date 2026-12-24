//! What the calendar's tests share: instants, fixed offsets, and a zone with
//! one clock change.
#![allow(dead_code)]

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use helmsmith_desktop_model::times::LocalZone;

/// An instant from its RFC 3339 text.
pub fn t(text: &str) -> DateTime<Utc> {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// A date from `YYYY-MM-DD`.
pub fn d(text: &str) -> NaiveDate {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// A fixed offset of `hours` east of UTC.
pub fn offset(hours: i32) -> FixedOffset {
    FixedOffset::east_opt(hours * 3600).unwrap_or_else(|| panic!("offset {hours}"))
}

/// A zone with one clock change: `before` until `at`, `after` from it on.
#[derive(Debug, Clone, Copy)]
pub struct Changing {
    pub before: FixedOffset,
    pub after: FixedOffset,
    pub at: DateTime<Utc>,
}

impl LocalZone for Changing {
    fn local(&self, at: DateTime<Utc>) -> DateTime<chrono::FixedOffset> {
        if at < self.at {
            at.with_timezone(&self.before)
        } else {
            at.with_timezone(&self.after)
        }
    }
}

/// New York's spring change of 2027: −05:00 to −04:00 at 2027-03-14T07:00Z.
pub fn spring_2027() -> Changing {
    Changing {
        before: offset(-5),
        after: offset(-4),
        at: t("2027-03-14T07:00:00Z"),
    }
}

/// New York's fall change of 2026: −04:00 to −05:00 at 2026-11-01T06:00Z.
pub fn fall_2026() -> Changing {
    Changing {
        before: offset(-4),
        after: offset(-5),
        at: t("2026-11-01T06:00:00Z"),
    }
}

use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{
    DayFacts, RoutineDue, RoutineRun, RunReason, RunState, ScheduleSpan, StartedBy,
};

/// A week's answer for `starts` with nothing in it.
pub fn span(starts: Vec<DateTime<Utc>>) -> ScheduleSpan {
    let days = starts.len().saturating_sub(1);
    ScheduleSpan {
        starts,
        due: Vec::new(),
        runs: Vec::new(),
        missed: Vec::new(),
        queued: Vec::new(),
        days: vec![
            DayFacts {
                complete: true,
                ..DayFacts::default()
            };
            days
        ],
        cut: None,
    }
}

/// `routine`'s due times, under `label`.
pub fn due(routine: RoutineId, label: &str, at: &[&str]) -> RoutineDue {
    RoutineDue {
        routine,
        label: label.to_owned(),
        at: at.iter().map(|text| t(text)).collect(),
    }
}

/// A run of `routine` by the schedule, due and made at `at`, in `state`,
/// with `reason`'s sentence.
pub fn run(
    routine: RoutineId,
    label: &str,
    state: RunState,
    at: &str,
    reason: Option<RunReason>,
) -> RoutineRun {
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine,
        label: label.to_owned(),
        flow_type: FlowTypeName::Solo,
        started_by: StartedBy::Schedule,
        automatic: true,
        state,
        due_at: Some(t(at)),
        started_at: (state == RunState::Started || state == RunState::Starting).then(|| t(at)),
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: reason,
        reason: reason.map(|r| r.sentence().to_owned()),
        created_at: t(at),
        updated_at: t(at),
    }
}

/// A listed routine, due weekdays at 08:50 in UTC.
pub fn routine(label: &str) -> helmsmith_protocol::routine::Routine {
    let spec = serde_json::json!({
        "label": label,
        "prompt": "Plan the day",
        "schedule": {"zone": "UTC", "times": ["50 8 * * 1-5"]},
    });
    helmsmith_protocol::routine::Routine {
        id: RoutineId::new(),
        spec: serde_json::from_value(spec).unwrap_or_else(|e| panic!("{e}")),
        enabled: true,
        newer: false,
        next_due_at: None,
        changed_by: helmsmith_protocol::routine::ChangedBy::App,
        changed_outside_app: false,
        last_run: None,
        runs_need_you: 0,
        created_at: t("2027-01-10T08:00:00Z"),
        updated_at: t("2027-01-10T08:00:00Z"),
        preset: None,
    }
}
