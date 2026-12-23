//! The routine clock's rules, with no store: which due times a tick finds
//! on time, which it found missed, whether it makes a catch-up, and how
//! long a held run may wait.

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::routine::{
    MissedRuns, RunReason, CATCH_UP_CLEAR_HOURS, CATCH_UP_WITHIN_HOURS, HELD_BOUND_HOURS,
    ON_TIME_GRACE_SECONDS,
};

use crate::schedule::due::{years_before, Schedule};

/// The due times a tick found missed: one row, with their count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissedSpan {
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
    pub count: u32,
    pub reason: RunReason,
}

/// What one routine's tick writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickPlan {
    /// Due times found no more than the grace after them.
    pub on_time: Vec<DateTime<Utc>>,
    pub missed: Option<MissedSpan>,
    /// The last missed due time, when a catch-up is made for it.
    pub catch_up: Option<DateTime<Utc>>,
    pub considered_until: DateTime<Utc>,
    pub next_due_at: Option<DateTime<Utc>>,
}

/// One routine's tick at `now`, from its `considered_until`: the due times
/// in (`considered_until`, `now`], each on time or missed (missed `why`),
/// and the catch-up. A clock that went back finds nothing, and moves
/// nothing back. A missed span is walked over the last `NEVER_RUNS_YEARS`
/// only.
pub fn plan_tick(
    schedule: &Schedule,
    considered_until: DateTime<Utc>,
    now: DateTime<Utc>,
    missed: MissedRuns,
    why: RunReason,
) -> TickPlan {
    if now <= considered_until {
        return TickPlan {
            on_time: Vec::new(),
            missed: None,
            catch_up: None,
            considered_until,
            next_due_at: schedule.next_after(considered_until),
        };
    }
    let from = years_before(now).map_or(considered_until, |bound| bound.max(considered_until));
    let grace = TimeDelta::seconds(ON_TIME_GRACE_SECONDS);
    let mut on_time = Vec::new();
    let mut span: Option<MissedSpan> = None;
    for due in schedule.due_between(from, now) {
        if now - due <= grace {
            on_time.push(due);
            continue;
        }
        match span.as_mut() {
            Some(span) => {
                span.last = due;
                span.count = span.count.saturating_add(1);
            }
            None => {
                span = Some(MissedSpan {
                    first: due,
                    last: due,
                    count: 1,
                    reason: why,
                });
            }
        }
    }
    let next_due_at = schedule.next_after(now);
    let catch_up = span.and_then(|span| {
        let recent = now - span.last < TimeDelta::hours(CATCH_UP_WITHIN_HOURS);
        let clear =
            next_due_at.is_none_or(|next| next >= now + TimeDelta::hours(CATCH_UP_CLEAR_HOURS));
        (missed == MissedRuns::Once && on_time.is_empty() && recent && clear).then_some(span.last)
    });
    TickPlan {
        on_time,
        missed: span,
        catch_up,
        considered_until: now,
        next_due_at,
    }
}

/// How long a run held at `due` may wait: 12 hours, or until the routine's
/// next due time, whichever is first. A deleted or newer routine's (no
/// schedule) waits 12 hours.
pub fn held_bound(schedule: Option<&Schedule>, due: DateTime<Utc>) -> DateTime<Utc> {
    let twelve = due + TimeDelta::hours(HELD_BOUND_HOURS);
    schedule
        .and_then(|s| s.next_after(due))
        .map_or(twelve, |next| next.min(twelve))
}

#[cfg(test)]
mod tests;
