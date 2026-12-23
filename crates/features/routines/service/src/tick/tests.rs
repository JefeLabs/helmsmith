use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_protocol::routine::{MissedRuns, RoutineSchedule, RunReason};

use super::*;
use crate::clock::{Steps, TickKind};
use crate::schedule::due::Schedule;

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn schedule(zone: &str, line: &str) -> Schedule {
    Schedule::parse(&RoutineSchedule {
        zone: zone.to_owned(),
        times: vec![line.to_owned()],
        missed: MissedRuns::Once,
    })
    .unwrap_or_else(|p| panic!("{}", p.message))
}

/// New York, weekdays at 08:50.
fn weekdays() -> Schedule {
    schedule("America/New_York", "50 8 * * 1-5")
}

fn plan(s: &Schedule, considered_until: &str, now: &str) -> TickPlan {
    plan_tick(
        s,
        t(considered_until),
        t(now),
        MissedRuns::Once,
        RunReason::Late,
    )
}

#[test]
fn a_due_time_two_minutes_late_is_on_time() {
    // 08:49:30, 08:52:00 and 08:52:01 local on Monday 2027-01-11 (EST).
    let on_time = plan(&weekdays(), "2027-01-11T13:49:30Z", "2027-01-11T13:52:00Z");
    assert_eq!(on_time.on_time, [t("2027-01-11T13:50:00Z")]);
    assert_eq!(on_time.missed, None);
    assert_eq!(on_time.considered_until, t("2027-01-11T13:52:00Z"));
    assert_eq!(on_time.next_due_at, Some(t("2027-01-12T13:50:00Z")));
    let late = plan(&weekdays(), "2027-01-11T13:49:30Z", "2027-01-11T13:52:01Z");
    assert!(late.on_time.is_empty());
    let span = late.missed.unwrap_or_else(|| panic!("no missed span"));
    assert_eq!(span.count, 1);
    assert_eq!(span.reason, RunReason::Late);
}

#[test]
fn a_clock_going_back_fires_nothing() {
    let back = plan(&weekdays(), "2027-01-11T13:52:00Z", "2027-01-11T12:52:00Z");
    assert!(back.on_time.is_empty());
    assert_eq!(back.missed, None);
    assert_eq!(back.catch_up, None);
    assert_eq!(back.considered_until, t("2027-01-11T13:52:00Z"));
    assert_eq!(back.next_due_at, Some(t("2027-01-12T13:50:00Z")));
}

#[test]
fn a_night_asleep_is_one_missed_row_and_a_catch_up() {
    // Monday 08:00 local, then Wednesday 07:00 local.
    let night = plan(&weekdays(), "2027-01-11T13:00:00Z", "2027-01-13T12:00:00Z");
    assert_eq!(
        night.missed,
        Some(MissedSpan {
            first: t("2027-01-11T13:50:00Z"),
            last: t("2027-01-12T13:50:00Z"),
            count: 2,
            reason: RunReason::Late,
        })
    );
    // Tuesday's 08:50 is 22 hours old.
    assert_eq!(night.catch_up, None);
    // Tuesday 10:00 local.
    let morning = plan(&weekdays(), "2027-01-11T13:00:00Z", "2027-01-12T15:00:00Z");
    assert_eq!(morning.missed.map(|m| m.count), Some(2));
    assert_eq!(morning.catch_up, Some(t("2027-01-12T13:50:00Z")));
}

#[test]
fn no_catch_up_when_due_again_within_the_hour() {
    let hourly = schedule("UTC", "0 * * * *");
    let half_past = plan(&hourly, "2027-01-11T10:30:00Z", "2027-01-11T11:30:00Z");
    assert_eq!(half_past.missed.map(|m| m.count), Some(1));
    assert_eq!(half_past.catch_up, None);
}

#[test]
fn skip_never_catches_up() {
    let morning = plan_tick(
        &weekdays(),
        t("2027-01-11T13:00:00Z"),
        t("2027-01-12T15:00:00Z"),
        MissedRuns::Skip,
        RunReason::Asleep,
    );
    assert_eq!(morning.missed.map(|m| m.reason), Some(RunReason::Asleep));
    assert_eq!(morning.catch_up, None);
}

#[test]
fn months_down_is_one_missed_row() {
    let every = schedule("UTC", "*/15 * * * *");
    let back = plan(&every, "2027-01-01T00:00:00Z", "2027-04-01T00:05:00Z");
    assert_eq!(
        back.missed,
        Some(MissedSpan {
            first: t("2027-01-01T00:15:00Z"),
            last: t("2027-04-01T00:00:00Z"),
            count: 8_640,
            reason: RunReason::Late,
        })
    );
    assert!(back.on_time.is_empty());
    assert_eq!(back.catch_up, None);
    assert_eq!(back.next_due_at, Some(t("2027-04-01T00:15:00Z")));
}

#[test]
fn a_decade_down_counts_five_years() {
    let daily = schedule("UTC", "0 9 * * *");
    let back = plan(&daily, "2017-01-01T00:00:00Z", "2027-01-01T08:00:00Z");
    let span = back.missed.unwrap_or_else(|| panic!("no missed span"));
    assert_eq!(span.first, t("2022-01-01T09:00:00Z"));
    assert_eq!(span.last, t("2026-12-31T09:00:00Z"));
    assert_eq!(span.count, 1_826);
}

#[test]
fn a_held_run_is_bound_by_12_hours_or_the_next_due_time() {
    let four = schedule("UTC", "0 */4 * * *");
    assert_eq!(
        held_bound(Some(&four), t("2027-01-11T08:00:00Z")),
        t("2027-01-11T12:00:00Z")
    );
    assert_eq!(
        held_bound(Some(&weekdays()), t("2027-01-11T13:50:00Z")),
        t("2027-01-12T01:50:00Z")
    );
    assert_eq!(
        held_bound(None, t("2027-01-11T13:50:00Z")),
        t("2027-01-12T01:50:00Z")
    );
}

/// Steps `(wall seconds, monotonic seconds)` from a first reading.
fn kinds(steps: &[(i64, u64)]) -> Vec<TickKind> {
    let mut clock = Steps::new();
    let mut wall = t("2027-01-11T13:00:00Z");
    let mut mono = Duration::from_secs(100);
    let mut kinds = vec![clock.step(wall, mono)];
    for (dw, dm) in steps {
        wall += chrono::TimeDelta::seconds(*dw);
        mono += Duration::from_secs(*dm);
        kinds.push(clock.step(wall, mono));
    }
    kinds
}

const JUMP: (i64, u64) = (2 * 3600, 1);

#[test]
fn the_wake_rule() {
    use TickKind::{AfterWake, First, Normal, Wake};
    assert_eq!(kinds(&[(30, 30)]), [First, Normal]);
    assert_eq!(
        kinds(&[JUMP, (30, 30), (30, 30)]),
        [First, Wake, AfterWake, Normal]
    );
    assert_eq!(
        kinds(&[JUMP, (5, 5), (5, 5), (5, 5), (5, 5), (5, 5)]),
        [First, Wake, Wake, Wake, Wake, AfterWake, Normal]
    );
    assert_eq!(
        kinds(&[JUMP, (5, 5), (5, 5), JUMP, (5, 5), (5, 5), (5, 5), (5, 5)]),
        [First, Wake, Wake, Wake, Wake, Wake, Wake, Wake, AfterWake]
    );
    assert_eq!(kinds(&[(-3600, 30)]), [First, Normal]);
    assert_eq!(
        kinds(&[JUMP, (-3600, 30), (5, 5)]),
        [First, Wake, Normal, Normal]
    );
}
