use std::cell::Cell;

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::ids::{FlowRunId, IntentId, MessageId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{
    BusyWindow, CutWhy, MissedRuns, OutcomeCounts, RoutineRun, RoutineSchedule, RunReason,
    RunState, ScheduleDays, ScheduleSpan, StartedBy, LABEL_MAX, SCHEDULE_ANSWER_MAX_BYTES,
    SCHEDULE_COUNT_MAX, SCHEDULE_DAYS_STARTS_MAX, SCHEDULE_RUNS_MAX, SCHEDULE_TIMES_MAX,
    SCHEDULE_WEEK_STARTS_MAX,
};

use super::*;

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

/// `days` day starts every 24 hours from `first`, and the end of the last.
fn days_from(first: &str, days: usize) -> Vec<DateTime<Utc>> {
    let first = t(first);
    (0..=days)
        .map(|n| first + TimeDelta::hours(24) * i32::try_from(n).unwrap_or(0))
        .collect()
}

fn schedule(zone: &str, lines: &[&str]) -> Schedule {
    Schedule::parse(&RoutineSchedule {
        zone: zone.to_owned(),
        times: lines.iter().map(|l| (*l).to_owned()).collect(),
        missed: MissedRuns::Once,
    })
    .unwrap_or_else(|e| panic!("{lines:?}: {}", e.message))
}

/// A routine the clock keeps, last looked at long before the span.
fn routine(zone: &str, lines: &[&str]) -> SpanRoutine {
    SpanRoutine {
        id: RoutineId::new(),
        label: "Start of day".to_owned(),
        schedule: Some(schedule(zone, lines)),
        ahead: true,
        considered_until: Some(t("2027-01-01T00:00:00Z")),
        created_at: t("2026-12-01T00:00:00Z"),
        updated_at: t("2026-12-01T00:00:00Z"),
        runs_a_day: CapSetting::Default,
    }
}

/// A routine with no times ahead: its rows only.
fn quiet(zone: &str, lines: &[&str]) -> SpanRoutine {
    SpanRoutine {
        ahead: false,
        ..routine(zone, lines)
    }
}

/// A run of `routine` in `state`: a scheduled or catch-up run due (and
/// made) at `at`, or a run by hand pressed at `at`; started at `at` when its
/// state is one that started.
fn run(routine: RoutineId, state: RunState, by: StartedBy, at: DateTime<Utc>) -> RoutineRun {
    let started = matches!(
        state,
        RunState::Starting | RunState::Started | RunState::Failed
    );
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine,
        label: "Start of day".to_owned(),
        flow_type: FlowTypeName::Solo,
        started_by: by,
        automatic: by != StartedBy::Person,
        state,
        due_at: (by != StartedBy::Person).then_some(at),
        started_at: started.then_some(at),
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: None,
        reason: None,
        created_at: at,
        updated_at: at,
    }
}

fn missed_row(
    routine: RoutineId,
    first: DateTime<Utc>,
    last: DateTime<Utc>,
    count: u32,
    made: DateTime<Utc>,
) -> RoutineRun {
    RoutineRun {
        first_missed: Some(first),
        missed_count: count,
        reason_code: Some(RunReason::NotRunning),
        created_at: made,
        updated_at: made,
        ..run(routine, RunState::Missed, StartedBy::Schedule, last)
    }
}

struct Case {
    starts: Vec<DateTime<Utc>>,
    routines: Vec<SpanRoutine>,
    runs: Vec<RoutineRun>,
    missed: Vec<RoutineRun>,
    queued: Vec<RoutineRunId>,
    rows_complete_until: Option<DateTime<Utc>>,
    max_count: usize,
    max_times: usize,
    max_runs: usize,
}

impl Case {
    fn new(starts: Vec<DateTime<Utc>>) -> Case {
        Case {
            starts,
            routines: Vec::new(),
            runs: Vec::new(),
            missed: Vec::new(),
            queued: Vec::new(),
            rows_complete_until: None,
            max_count: SCHEDULE_COUNT_MAX,
            max_times: SCHEDULE_TIMES_MAX,
            max_runs: SCHEDULE_RUNS_MAX,
        }
    }

    fn input(&self) -> SpanInput<'_> {
        SpanInput {
            starts: &self.starts,
            routines: &self.routines,
            runs: &self.runs,
            missed: &self.missed,
            queued: &self.queued,
            rows_complete_until: self.rows_complete_until,
            max_count: self.max_count,
            max_times: self.max_times,
            max_runs: self.max_runs,
        }
    }

    fn span(&self) -> ScheduleSpan {
        span_of(&self.input(), &mut || false)
    }

    fn days(&self) -> ScheduleDays {
        days_of(&self.input(), &mut || false)
    }
}

/// Every due time of the answer, ascending.
fn all_due(span: &ScheduleSpan) -> Vec<DateTime<Utc>> {
    let mut times: Vec<_> = span.due.iter().flat_map(|d| d.at.clone()).collect();
    times.sort_unstable();
    times
}

fn run_ids(span: &ScheduleSpan) -> Vec<RoutineRunId> {
    span.runs.iter().map(|r| r.id).collect()
}

fn missed_at(span: &ScheduleSpan) -> Vec<DateTime<Utc>> {
    span.missed.iter().map(|m| m.at).collect()
}

/// Weekdays at 8:50 AM in New York: 13:50 UTC in January.
const WEEKDAYS_850: &[&str] = &["50 8 * * 1-5"];
/// The week of Monday 11 January 2027, by New York's midnights.
const NY_MONDAY: &str = "2027-01-11T05:00:00Z";

// ---------------------------------------------------------------------------
// Due times

#[test]
fn due_times_are_the_clock_s_in_the_span() {
    let mut case = Case::new(days_from(NY_MONDAY, 7));
    case.routines = vec![routine("America/New_York", WEEKDAYS_850)];
    let span = case.span();
    assert_eq!(span.starts, case.starts);
    assert_eq!(span.due.len(), 1);
    assert_eq!(span.due[0].routine, case.routines[0].id);
    assert_eq!(span.due[0].label, "Start of day");
    let expected: Vec<_> = (11..=15)
        .map(|d| t(&format!("2027-01-{d}T13:50:00Z")))
        .collect();
    assert_eq!(span.due[0].at, expected);
    assert_eq!(span.cut, None);
}

#[test]
fn a_due_time_at_the_first_start_is_in_and_at_the_last_is_out() {
    let mut case = Case::new(days_from("2027-01-11T00:00:00Z", 2));
    case.routines = vec![routine("UTC", &["0 0 * * *"])];
    assert_eq!(
        all_due(&case.span()),
        [t("2027-01-11T00:00:00Z"), t("2027-01-12T00:00:00Z")]
    );
}

#[test]
fn due_times_across_a_change_are_the_clock_s() {
    let mut spring = Case::new(vec![t("2027-03-14T05:00:00Z"), t("2027-03-15T04:00:00Z")]);
    spring.routines = vec![routine("America/New_York", &["30 2 * * *"])];
    assert_eq!(all_due(&spring.span()), [t("2027-03-14T07:00:00Z")]);

    let mut fall = Case::new(vec![t("2027-11-07T04:00:00Z"), t("2027-11-08T05:00:00Z")]);
    fall.routines = vec![routine("America/New_York", &["30 1 * * *"])];
    assert_eq!(all_due(&fall.span()), [t("2027-11-07T05:30:00Z")]);
}

#[test]
fn a_due_time_the_clock_has_considered_is_never_due_again() {
    let mut case = Case::new(days_from(NY_MONDAY, 7));
    let mut r = routine("America/New_York", WEEKDAYS_850);
    let seam = t("2027-01-13T14:00:00Z");
    r.considered_until = Some(seam);
    let tuesday = run(
        r.id,
        RunState::Started,
        StartedBy::Schedule,
        t("2027-01-12T13:50:00Z"),
    );
    case.runs = vec![tuesday.clone()];
    case.routines = vec![r];
    let span = case.span();
    let due = all_due(&span);
    assert!(due.iter().all(|at| *at > seam), "{due:?}");
    assert_eq!(due, [t("2027-01-14T13:50:00Z"), t("2027-01-15T13:50:00Z")]);
    assert_eq!(run_ids(&span), [tuesday.id]);
}

#[test]
fn an_unset_seam_is_the_routine_s_creation() {
    let mut case = Case::new(days_from(NY_MONDAY, 7));
    let mut r = routine("America/New_York", WEEKDAYS_850);
    r.considered_until = None;
    r.created_at = t("2027-01-12T12:00:00Z");
    case.routines = vec![r];
    let expected: Vec<_> = (12..=15)
        .map(|d| t(&format!("2027-01-{d}T13:50:00Z")))
        .collect();
    assert_eq!(all_due(&case.span()), expected);
}

#[test]
fn paused_and_newer_routines_have_no_times_ahead() {
    let mut case = Case::new(days_from(NY_MONDAY, 7));
    let kept = routine("America/New_York", WEEKDAYS_850);
    let mut paused = quiet("America/New_York", WEEKDAYS_850);
    paused.label = "Nightly deps".to_owned();
    case.routines = vec![kept.clone(), paused];
    let span = case.span();
    assert_eq!(span.due.len(), 1);
    assert_eq!(span.due[0].routine, kept.id);
    assert_eq!(span.due[0].label, "Start of day");
    assert_eq!(span.due[0].at.len(), 5);
}

// ---------------------------------------------------------------------------
// Runs

#[test]
fn runs_are_in_the_span_by_their_shown_time() {
    let mut case = Case::new(days_from("2027-01-11T00:00:00Z", 2));
    let r = quiet("UTC", &["0 0 * * *"]);
    let first = run(
        r.id,
        RunState::Started,
        StartedBy::Schedule,
        t("2027-01-11T00:00:00Z"),
    );
    let last = run(
        r.id,
        RunState::Started,
        StartedBy::Schedule,
        t("2027-01-13T00:00:00Z"),
    );
    let mut early = run(
        r.id,
        RunState::Started,
        StartedBy::Person,
        t("2027-01-10T23:00:00Z"),
    );
    early.started_at = Some(t("2027-01-11T01:00:00Z"));
    let pressed = run(
        r.id,
        RunState::Started,
        StartedBy::Person,
        t("2027-01-11T10:12:00Z"),
    );
    case.runs = vec![first.clone(), last, early, pressed.clone()];
    case.routines = vec![r];
    assert_eq!(run_ids(&case.span()), [first.id, pressed.id]);
}

#[test]
fn a_catch_up_is_drawn_when_it_started() {
    let mut case = Case::new(days_from("2027-01-11T00:00:00Z", 2));
    let r = quiet("UTC", &["0 20 * * *"]);
    let mut late = run(
        r.id,
        RunState::Started,
        StartedBy::CatchUp,
        t("2027-01-11T06:00:00Z"),
    );
    late.due_at = Some(t("2027-01-10T20:00:00Z"));
    late.started_at = Some(t("2027-01-11T06:05:00Z"));
    case.runs = vec![late.clone()];
    case.routines = vec![r];
    let span = case.span();
    assert_eq!(run_ids(&span), [late.id]);
    assert_eq!(span.days[0].counts.ran, 1);
}

#[test]
fn a_queued_run_is_listed() {
    let mut case = Case::new(days_from("2027-01-11T00:00:00Z", 1));
    let r = quiet("UTC", &["0 9 * * *"]);
    let waits = run(
        r.id,
        RunState::Started,
        StartedBy::Schedule,
        t("2027-01-11T09:00:00Z"),
    );
    case.queued = vec![waits.id, RoutineRunId::new()];
    case.runs = vec![waits.clone()];
    case.routines = vec![r];
    let span = case.span();
    assert_eq!(span.queued, [waits.id]);
    assert_eq!(span.days[0].counts.waiting, 1);
    assert_eq!(span.days[0].counts.ran, 0);
}

// ---------------------------------------------------------------------------
// Missed rows

/// A daily 08:50 UTC routine with no times ahead, and its row of the three
/// times missed from 11 to 13 January.
fn missed_case(first_start: &str, count: u32) -> (Case, RoutineRun) {
    let mut case = Case::new(days_from(first_start, 7));
    let r = quiet("UTC", &["50 8 * * *"]);
    let row = missed_row(
        r.id,
        t("2027-01-11T08:50:00Z"),
        t("2027-01-13T08:50:00Z"),
        count,
        t("2027-01-13T09:00:00Z"),
    );
    case.missed = vec![row.clone()];
    case.routines = vec![r];
    (case, row)
}

#[test]
fn a_missed_row_is_drawn_at_each_of_its_times() {
    let (case, row) = missed_case("2027-01-11T00:00:00Z", 3);
    let span = case.span();
    assert_eq!(
        missed_at(&span),
        [
            t("2027-01-11T08:50:00Z"),
            t("2027-01-12T08:50:00Z"),
            t("2027-01-13T08:50:00Z"),
        ]
    );
    assert!(span.missed.iter().all(|m| m.run == row.id));
    assert_eq!(run_ids(&span), [row.id]);
    assert_eq!(span.days[0].counts.missed, 1);
    assert_eq!(span.days[2].counts.missed, 1);

    let (later, _) = missed_case("2027-01-12T00:00:00Z", 3);
    assert_eq!(
        missed_at(&later.span()),
        [t("2027-01-12T08:50:00Z"), t("2027-01-13T08:50:00Z")]
    );
}

#[test]
fn a_missed_row_of_a_changed_routine_is_drawn_at_its_first_and_last() {
    let (mut case, row) = missed_case("2027-01-11T00:00:00Z", 3);
    case.routines[0].updated_at = t("2027-01-14T00:00:00Z");
    case.routines[0].schedule = Some(schedule("UTC", &["0 12 * * *"]));
    let span = case.span();
    assert_eq!(
        missed_at(&span),
        [t("2027-01-11T08:50:00Z"), t("2027-01-13T08:50:00Z")]
    );
    assert_eq!(run_ids(&span), [row.id]);
}

#[test]
fn a_missed_row_whose_count_differs_is_drawn_at_its_first_and_last() {
    let (case, _) = missed_case("2027-01-11T00:00:00Z", 2);
    assert_eq!(
        missed_at(&case.span()),
        [t("2027-01-11T08:50:00Z"), t("2027-01-13T08:50:00Z")]
    );
}

#[test]
fn a_huge_missed_row_is_drawn_at_its_first_and_last() {
    let mut case = Case::new(days_from("2027-01-11T00:00:00Z", 2));
    let r = quiet("UTC", &["*/15 * * * *"]);
    let first = t("2027-01-11T01:00:00Z");
    let last = t("2027-01-12T23:00:00Z");
    case.missed = vec![missed_row(r.id, first, last, 35_000, last)];
    case.routines = vec![r];
    let asks = Cell::new(0u32);
    let span = span_of(&case.input(), &mut || {
        asks.set(asks.get() + 1);
        false
    });
    assert_eq!(missed_at(&span), [first, last]);
    assert!(asks.get() < 10, "asked {} times", asks.get());
}

// ---------------------------------------------------------------------------
// The facts

const MONDAY: &str = "2027-01-11T00:00:00Z";

fn at_9(minute: u32) -> DateTime<Utc> {
    t(MONDAY) + TimeDelta::hours(9) + TimeDelta::minutes(i64::from(minute))
}

#[test]
fn a_day_counts_its_items_by_outcome() {
    let mut case = Case::new(days_from(MONDAY, 1));
    let due = routine("UTC", &["0 9 * * *"]);
    let other = quiet("UTC", &["0 10 * * *"]);
    let id = other.id;
    case.runs = vec![
        run(id, RunState::Started, StartedBy::Schedule, at_9(5)),
        run(id, RunState::Held, StartedBy::Schedule, at_9(10)),
        run(id, RunState::Skipped, StartedBy::Schedule, at_9(15)),
        run(id, RunState::Failed, StartedBy::Schedule, at_9(20)),
    ];
    case.missed = vec![missed_row(id, at_9(30), at_9(30), 1, at_9(40))];
    case.routines = vec![due, other];
    let one = OutcomeCounts {
        due: 1,
        ran: 1,
        waiting: 1,
        skipped: 1,
        missed: 1,
        not_run: 1,
    };
    assert_eq!(case.span().days[0].counts, one);
    assert_eq!(case.days().days[0].counts, one);
}

#[test]
fn missed_and_skipped_times_never_make_a_busy_window() {
    let mut case = Case::new(days_from(MONDAY, 1));
    for _ in 0..4 {
        let r = quiet("UTC", &["0 9 * * *"]);
        case.missed
            .push(missed_row(r.id, at_9(0), at_9(0), 1, at_9(1)));
        case.runs
            .push(run(r.id, RunState::Skipped, StartedBy::Schedule, at_9(0)));
        case.routines.push(r);
    }
    let day = &case.span().days[0];
    assert_eq!(day.counts.missed, 4);
    assert_eq!(day.counts.skipped, 4);
    assert!(day.busy.is_empty(), "{:?}", day.busy);
}

#[test]
fn four_routines_across_an_hour_boundary_are_busy() {
    let lines = [
        ["50 9 * * *"],
        ["55 9 * * *"],
        ["0 10 * * *"],
        ["5 10 * * *"],
    ];
    let mut four = Case::new(days_from(MONDAY, 1));
    four.routines = lines.iter().map(|l| routine("UTC", l)).collect();
    let day = &four.span().days[0];
    assert_eq!(day.counts.due, 4);
    assert_eq!(
        day.busy,
        [BusyWindow {
            from: at_9(50),
            to: at_9(110),
            routines: 4,
        }]
    );
    assert_eq!(four.days().days[0].busy, day.busy);

    let mut three = Case::new(days_from(MONDAY, 1));
    three.routines = lines[..3].iter().map(|l| routine("UTC", l)).collect();
    assert!(three.span().days[0].busy.is_empty());

    let mut one = Case::new(days_from(MONDAY, 1));
    let r = quiet("UTC", &["0 9 * * *"]);
    one.runs = [50, 55, 60, 65]
        .into_iter()
        .map(|m| run(r.id, RunState::Started, StartedBy::Schedule, at_9(m)))
        .collect();
    one.routines = vec![r];
    let day = &one.span().days[0];
    assert_eq!(day.counts.ran, 4);
    assert!(day.busy.is_empty());
}

#[test]
fn a_run_by_hand_is_not_in_a_busy_window() {
    let mut case = Case::new(days_from(MONDAY, 1));
    case.routines = (0..3).map(|_| routine("UTC", &["0 9 * * *"])).collect();
    let by_hand = quiet("UTC", &["0 12 * * *"]);
    case.runs = vec![run(
        by_hand.id,
        RunState::Started,
        StartedBy::Person,
        at_9(10),
    )];
    case.routines.push(by_hand);
    let day = &case.span().days[0];
    assert_eq!((day.counts.due, day.counts.ran), (3, 1));
    assert!(day.busy.is_empty());
}

#[test]
fn a_day_s_starts_are_counted_as_the_gate_counts() {
    let mut capped = Case::new(days_from(MONDAY, 1));
    capped.routines = vec![routine("UTC", &["*/15 * * * *"])];
    assert_eq!(capped.span().days[0].starts, 24);
    capped.routines[0].runs_a_day = CapSetting::NoLimit;
    assert_eq!(capped.span().days[0].starts, 96);
    assert_eq!(capped.days().days[0].starts, 96);

    let mut past = Case::new(days_from(MONDAY, 2));
    let r = quiet("UTC", &["0 10 * * *"]);
    let id = r.id;
    let mut late = run(
        id,
        RunState::Started,
        StartedBy::Schedule,
        t("2027-01-11T23:00:00Z"),
    );
    late.started_at = Some(t("2027-01-12T01:00:00Z"));
    past.runs = vec![
        run(id, RunState::Started, StartedBy::Schedule, at_9(60)),
        run(id, RunState::Failed, StartedBy::Person, at_9(120)),
        run(id, RunState::Starting, StartedBy::Schedule, at_9(180)),
        late,
        run(id, RunState::Skipped, StartedBy::Schedule, at_9(240)),
        run(id, RunState::NotRun, StartedBy::Schedule, at_9(300)),
    ];
    past.missed = vec![missed_row(id, at_9(360), at_9(360), 1, at_9(361))];
    past.routines = vec![r];
    let days = past.span().days;
    assert_eq!((days[0].starts, days[1].starts), (3, 1));
}

#[test]
fn a_held_run_counts_toward_its_day() {
    let mut case = Case::new(days_from(MONDAY, 2));
    let r = quiet("UTC", &["0 10 * * *"]);
    case.runs = vec![run(r.id, RunState::Held, StartedBy::Schedule, at_9(60))];
    case.routines = vec![r];
    let days = case.span().days;
    assert_eq!((days[0].starts, days[1].starts), (1, 0));
    assert_eq!(days[0].counts.waiting, 1);
}

#[test]
fn a_held_run_by_hand_is_not_in_a_busy_window_and_counts_in_the_day() {
    let mut case = Case::new(days_from(MONDAY, 1));
    case.routines = (0..3).map(|_| routine("UTC", &["0 9 * * *"])).collect();
    let by_hand = quiet("UTC", &["0 12 * * *"]);
    case.runs = vec![run(by_hand.id, RunState::Held, StartedBy::Person, at_9(5))];
    case.routines.push(by_hand);
    let day = &case.span().days[0];
    assert!(day.busy.is_empty());
    assert_eq!(day.starts, 4);
    assert_eq!(day.counts.waiting, 1);
}

// ---------------------------------------------------------------------------
// The cut and the deadline

fn every_15(n: usize) -> Vec<SpanRoutine> {
    (0..n).map(|_| routine("UTC", &["*/15 * * * *"])).collect()
}

#[test]
fn a_full_week_cuts_its_blocks_and_counts_every_day() {
    let mut whole = Case::new(days_from(MONDAY, 1));
    whole.routines = every_15(3);
    let uncut = whole.span();
    assert_eq!(all_due(&uncut).len(), 288);

    whole.max_times = 100;
    let span = whole.span();
    let cut = span.cut.unwrap_or_else(|| panic!("cut"));
    assert_eq!(cut.why, CutWhy::Full);
    let due = all_due(&span);
    assert!(due.len() <= 100 && !due.is_empty(), "{}", due.len());
    assert!(due.iter().all(|at| *at < cut.at));
    let before: Vec<_> = all_due(&uncut)
        .into_iter()
        .filter(|at| *at < cut.at)
        .collect();
    assert_eq!(due, before);
    assert!(span.days.iter().all(|d| d.complete));
    assert_eq!(span.days, uncut.days);
}

#[test]
fn too_many_runs_cut_the_blocks_at_the_first_left_out() {
    let mut case = Case::new(days_from(MONDAY, 1));
    let r = quiet("UTC", &["0 9 * * *"]);
    let runs: Vec<_> = (0..5)
        .map(|m| run(r.id, RunState::Started, StartedBy::Schedule, at_9(m)))
        .collect();
    case.runs = runs.clone();
    case.routines = vec![r];
    case.max_runs = 3;
    let span = case.span();
    assert_eq!(run_ids(&span), [runs[0].id, runs[1].id, runs[2].id]);
    let cut = span.cut.unwrap_or_else(|| panic!("cut"));
    assert_eq!((cut.at, cut.why), (runs[3].shown_at(), CutWhy::Full));
    assert_eq!(span.days[0].counts.ran, 5);
}

#[test]
fn a_month_past_the_count_is_cut_and_exact_before() {
    let mut case = Case::new(days_from(MONDAY, 3));
    case.routines = vec![routine("UTC", &["0 * * * *"])];
    case.max_count = 30;
    let days = case.days();
    assert!(days.days[0].complete);
    assert_eq!(days.days[0].counts.due, 24);
    assert!(!days.days[1].complete && !days.days[2].complete);
    let cut = days.cut.unwrap_or_else(|| panic!("cut"));
    assert_eq!((cut.at, cut.why), (t("2027-01-12T06:00:00Z"), CutWhy::Full));
}

#[test]
fn full_rows_cut_where_they_are_complete() {
    let mut case = Case::new(days_from(MONDAY, 3));
    let r = routine("UTC", &["0 * * * *"]);
    case.runs = (0..72)
        .map(|h| {
            let at = t(MONDAY) + TimeDelta::hours(h);
            run(r.id, RunState::Started, StartedBy::Person, at)
        })
        .collect();
    case.routines = vec![r];
    let x = t("2027-01-12T12:00:00Z");
    case.rows_complete_until = Some(x);
    let span = case.span();
    let cut = span.cut.unwrap_or_else(|| panic!("cut"));
    assert!(cut.at <= x);
    assert!(all_due(&span).iter().all(|at| *at < cut.at));
    assert!(span.runs.iter().all(|r| r.shown_at() < cut.at));
    assert_eq!(span.runs.len(), 36);
    let complete: Vec<_> = span.days.iter().map(|d| d.complete).collect();
    assert_eq!(complete, [true, false, false]);
    assert_eq!(case.days().cut, span.cut);
}

#[test]
fn a_spent_deadline_cuts_late_at_the_next_due_time() {
    let mut case = Case::new(days_from(MONDAY, 2));
    let r = routine("UTC", &["0 9 * * *"]);
    let early = run(
        r.id,
        RunState::Started,
        StartedBy::Person,
        at_9(0) - TimeDelta::hours(1),
    );
    case.runs = vec![early.clone()];
    case.routines = vec![r];
    let span = span_of(&case.input(), &mut || true);
    let cut = span.cut.unwrap_or_else(|| panic!("cut"));
    assert_eq!((cut.at, cut.why), (at_9(0), CutWhy::Late));
    assert!(span.due.is_empty());
    assert_eq!(run_ids(&span), [early.id]);
    assert!(span.days.iter().all(|d| !d.complete));
    let days = days_of(&case.input(), &mut || true);
    assert_eq!(days.cut, span.cut);
}

#[test]
fn an_answer_with_room_is_not_cut() {
    let (mut case, row) = missed_case(MONDAY, 3);
    let kept = routine("UTC", &["0 12 * * *"]);
    let ran = run(kept.id, RunState::Started, StartedBy::Schedule, at_9(0));
    case.runs = vec![ran.clone()];
    case.routines.push(kept);
    let span = case.span();
    assert_eq!(span.cut, None);
    assert_eq!(all_due(&span).len(), 7);
    assert_eq!(span.missed.len(), 3);
    assert_eq!(
        run_ids(&span),
        [row.id, ran.id],
        "a missed row by its first time"
    );
    assert!(span.days.iter().all(|d| d.complete));
    assert_eq!(case.days().cut, None);
}

/// A label's character at its most bytes: a label is counted in characters.
const LONGEST_LABEL: &str = "\u{1F600}";

/// The longest label and reason a run can carry, and every id it can hold.
fn longest_run(routine: RoutineId, at: DateTime<Utc>) -> RoutineRun {
    let reason = RunReason::ALL
        .into_iter()
        .map(RunReason::sentence)
        .max_by_key(|s| s.len())
        .unwrap_or_default();
    RoutineRun {
        label: LONGEST_LABEL.repeat(LABEL_MAX),
        flow_type: FlowTypeName::Fleet,
        reason_code: Some(RunReason::LastRunNotResolved),
        reason: Some(reason.to_owned()),
        intent_id: Some(IntentId::new()),
        flow_run_id: Some(FlowRunId::new()),
        flow_revision: Some("f".repeat(40)),
        goal_id: Some("g".repeat(36)),
        message_id: Some(MessageId::new()),
        record_count: u64::MAX,
        left_out: u64::MAX,
        ..run(routine, RunState::NotRun, StartedBy::Schedule, at)
    }
}

#[test]
fn a_week_at_both_caps_is_under_its_size() {
    let mut case = Case::new(days_from(MONDAY, 7));
    case.routines = (0..15)
        .map(|k| {
            let mut r = routine("UTC", &[&format!("{k}-59/15 * * * *")]);
            r.label = LONGEST_LABEL.repeat(LABEL_MAX);
            r
        })
        .collect();
    let id = case.routines[0].id;
    case.runs = (0..SCHEDULE_RUNS_MAX)
        .map(|m| {
            let minutes = i64::try_from(m).unwrap_or(0);
            longest_run(id, t(MONDAY) + TimeDelta::minutes(minutes))
        })
        .collect();
    let span = case.span();
    assert_eq!(all_due(&span).len(), SCHEDULE_TIMES_MAX);
    assert_eq!(span.runs.len(), SCHEDULE_RUNS_MAX);
    let bytes = serde_json::to_vec(&span)
        .unwrap_or_else(|e| panic!("{e}"))
        .len();
    // At least 15% of the cap is left for fields added later.
    let most = SCHEDULE_ANSWER_MAX_BYTES / 100 * 85;
    assert!(bytes <= most, "{bytes} bytes, over {most}");
}

// ---------------------------------------------------------------------------
// The starts' check

#[test]
fn check_starts_refuses_what_the_route_refuses() {
    let week = "the week's times need 2 to 9 day starts";
    let month = "the month's counts need 2 to 43 day starts";
    let order = "day starts go up, at most 26 hours apart";
    let monday = t(MONDAY);
    let hours = |h: i64| monday + TimeDelta::hours(h);
    let max = SCHEDULE_WEEK_STARTS_MAX;
    assert_eq!(check_starts(&[monday], max), Err(week));
    assert_eq!(check_starts(&days_from(MONDAY, 9), max), Err(week));
    let too_many = days_from(MONDAY, 43);
    assert_eq!(
        check_starts(&too_many, SCHEDULE_DAYS_STARTS_MAX),
        Err(month)
    );
    assert_eq!(
        check_starts(&[monday], SCHEDULE_DAYS_STARTS_MAX),
        Err(month)
    );
    assert_eq!(check_starts(&[monday, monday], max), Err(order));
    assert_eq!(check_starts(&[monday, hours(27)], max), Err(order));
    assert_eq!(check_starts(&[hours(24), monday], max), Err(order));
    assert_eq!(
        check_starts(&days_from(MONDAY, 42), SCHEDULE_DAYS_STARTS_MAX),
        Ok(())
    );

    let fall_back: Vec<_> = [0, 24, 48, 73, 97, 121, 145, 169]
        .into_iter()
        .map(|h| t("2027-11-05T04:00:00Z") + TimeDelta::hours(h))
        .collect();
    assert_eq!(check_starts(&fall_back, max), Ok(()));
}
