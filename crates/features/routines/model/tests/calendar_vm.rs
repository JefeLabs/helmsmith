//! The calendar's items and the week's layout.

mod common;

use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::routine::{
    CutWhy, MissedTime, Routine, RunOutcome, RunReason, RunState, ScheduleCut, ScheduleSpan,
    StartedBy,
};
use helmsmith_routines_model::calendar::day_starts;
use helmsmith_routines_model::calendar_vm::{
    day_heading, items, outcome_filled, outcome_token, week_title, CalendarInput, CalendarItem,
};

use common::{d, due, offset, routine, run, span, t};

/// The week of Monday 2027-01-11, in −05:00.
fn week() -> ScheduleSpan {
    span(day_starts(d("2027-01-11"), 7, &offset(-5)))
}

fn items_of(span: &ScheduleSpan, routines: &[Routine]) -> Vec<CalendarItem> {
    items(&CalendarInput {
        span,
        routines,
        now: t("2027-01-13T19:30:00Z"),
        zone: &offset(-5),
    })
}

fn texts(items: &[CalendarItem]) -> Vec<&str> {
    items.iter().map(|item| item.text.as_str()).collect()
}

#[test]
fn a_block_says_its_routine_time_state_and_reason() {
    let start = routine("Start of day");
    let triage = routine("Triage");
    let mut week = week();
    week.due
        .push(due(start.id, "Start of day", &["2027-01-14T13:50:00Z"]));
    let not_run = run(
        start.id,
        "Start of day",
        RunState::NotRun,
        "2027-01-11T13:50:00Z",
        Some(RunReason::ProgramHeld),
    );
    let mut by_hand = run(
        triage.id,
        "Triage",
        RunState::Started,
        "2027-01-12T15:12:00Z",
        None,
    );
    by_hand.started_by = StartedBy::Person;
    by_hand.automatic = false;
    by_hand.due_at = None;
    let mut late = run(
        start.id,
        "Start of day",
        RunState::Started,
        "2027-01-12T13:50:00Z",
        None,
    );
    late.started_by = StartedBy::CatchUp;
    late.started_at = Some(t("2027-01-12T14:05:00Z"));
    let queued = run(
        start.id,
        "Start of day",
        RunState::Started,
        "2027-01-13T13:50:00Z",
        None,
    );
    let mut missed = run(
        start.id,
        "Start of day",
        RunState::Missed,
        "2027-01-08T13:50:00Z",
        Some(RunReason::NotRunning),
    );
    missed.first_missed = Some(t("2027-01-08T13:50:00Z"));
    missed.due_at = Some(t("2027-01-15T13:50:00Z"));
    missed.missed_count = 1;
    week.queued.push(queued.id);
    week.missed.push(MissedTime {
        run: missed.id,
        at: t("2027-01-15T13:50:00Z"),
    });
    week.runs = vec![missed, not_run, by_hand, late, queued];
    let items = items_of(&week, &[start, triage]);
    assert_eq!(
        texts(&items),
        [
            "Start of day, 8:50 AM: Not run: this routine's program is held on this runtime",
            "Start of day, 9:05 AM, late: Started",
            "Triage, 10:12 AM, by you: Started",
            "Start of day, 8:50 AM: Waiting to start",
            "Start of day, 8:50 AM: Due",
            "Start of day, 8:50 AM: Missed: Helmsmith was not running.",
        ]
    );
    let outcomes: Vec<RunOutcome> = items.iter().map(|item| item.outcome).collect();
    assert_eq!(
        outcomes,
        [
            RunOutcome::NotRun,
            RunOutcome::Ran,
            RunOutcome::Ran,
            RunOutcome::Waiting,
            RunOutcome::Due,
            RunOutcome::Missed,
        ]
    );
    assert!(items[2].by_hand);
    assert!(!items[1].by_hand);
    assert_eq!(items[1].at, t("2027-01-12T14:05:00Z"));
    assert_eq!(
        items[4].key,
        format!(
            "due-{}-{}",
            items[4].routine,
            t("2027-01-14T13:50:00Z").timestamp()
        )
    );
    assert_eq!(items[0].key, format!("run-{}", week.runs[1].id));
    assert_eq!(
        items[5].key,
        format!(
            "missed-{}-{}",
            week.runs[0].id,
            t("2027-01-15T13:50:00Z").timestamp()
        )
    );
}

#[test]
fn items_at_or_after_the_cut_are_left_out() {
    let start = routine("Start of day");
    let mut week = week();
    week.due.push(due(
        start.id,
        "Start of day",
        &[
            "2027-01-11T13:50:00Z",
            "2027-01-12T13:50:00Z",
            "2027-01-13T13:50:00Z",
        ],
    ));
    week.runs.push(run(
        start.id,
        "Start of day",
        RunState::Skipped,
        "2027-01-14T13:50:00Z",
        None,
    ));
    week.cut = Some(ScheduleCut {
        at: t("2027-01-12T13:50:00Z"),
        why: CutWhy::Full,
    });
    let items = items_of(&week, &[start]);
    let at: Vec<_> = items.iter().map(|item| item.at).collect();
    assert_eq!(at, [t("2027-01-11T13:50:00Z")]);
}

#[test]
fn items_of_a_routine_not_listed_keep_their_own_label() {
    let listed = routine("Nightly deps");
    let gone = RoutineId::new();
    let mut week = week();
    week.due
        .push(due(listed.id, "Old name", &["2027-01-11T13:50:00Z"]));
    week.due
        .push(due(gone, "Start of day", &["2027-01-12T13:50:00Z"]));
    week.runs.push(run(
        gone,
        "Triage",
        RunState::Skipped,
        "2027-01-13T13:50:00Z",
        None,
    ));
    let items = items_of(&week, &[listed]);
    assert_eq!(
        texts(&items),
        [
            "Nightly deps, 8:50 AM: Due",
            "Start of day, 8:50 AM: Due",
            "Triage, 8:50 AM: Skipped",
        ]
    );
}

#[test]
fn each_outcome_has_its_token_and_fill() {
    let painted: Vec<(&str, bool)> = RunOutcome::ALL
        .into_iter()
        .map(|o| (outcome_token(o), outcome_filled(o)))
        .collect();
    assert_eq!(
        painted,
        [
            ("muted-foreground", false),
            ("status-ok", true),
            ("status-info", true),
            ("status-warn", true),
            ("status-error", false),
            ("status-error", true),
        ]
    );
}

#[test]
fn a_week_s_title_and_day_headings() {
    assert_eq!(week_title(d("2027-01-11")), "Jan 11 – 17, 2027");
    assert_eq!(week_title(d("2027-03-29")), "Mar 29 – Apr 4, 2027");
    assert_eq!(week_title(d("2026-12-28")), "Dec 28, 2026 – Jan 3, 2027");
    assert_eq!(day_heading(d("2027-01-11")), "Mon 11");
}
