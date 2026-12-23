//! The schedule's part of a routine's form: when a routine runs, read back
//! from the routine and written as the schedule to send.

use helmsmith_protocol::routine::{MissedRuns, RoutineSchedule, SchedulePreset};

use crate::form_vm::{FieldProblem, When};

/// The form's When for a routine's schedule: on demand, else its lines as
/// Custom, one per row.
pub fn when_of(schedule: Option<&RoutineSchedule>, _preset: Option<&SchedulePreset>) -> When {
    match schedule {
        None => When::OnDemand,
        Some(schedule) => When::Custom(schedule.times.join("\n")),
    }
}

/// The schedule to send: none on demand; Custom's non-blank lines, trimmed,
/// in `zone` with `missed`.
///
/// # Errors
/// The problems by field.
pub fn schedule_of(
    when: &When,
    zone: &str,
    missed: MissedRuns,
) -> Result<Option<RoutineSchedule>, Vec<FieldProblem>> {
    let times = match when {
        When::OnDemand => return Ok(None),
        When::Custom(text) => text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    Ok(Some(RoutineSchedule {
        zone: zone.trim().to_owned(),
        times,
        missed,
    }))
}
