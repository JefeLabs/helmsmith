//! The routines' model: a read makes the routines known, an event asks for
//! another, a run's update moves its row and its routine's last run, a read
//! begun before an event never undoes it, History's pages, the runs that
//! need the person, the daemon's read time and runs-seen sent once a read.

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{
    Routine, RoutineRun, RoutineRunsPage, Routines, RunReason, RunState, StartedBy,
};
use helmsmith_routines_model::routines::{RoutinesAction, RoutinesModel, RoutinesRead};

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn routine(label: &str, need: u32) -> Routine {
    let spec = serde_json::from_value(serde_json::json!({
        "label": label, "prompt": "Plan the day: {\"a\": 1}"
    }))
    .unwrap_or_else(|e| panic!("{e}"));
    Routine {
        id: RoutineId::new(),
        spec,
        enabled: true,
        newer: false,
        next_due_at: None,
        changed_by: helmsmith_protocol::routine::ChangedBy::App,
        changed_outside_app: false,
        last_run: None,
        runs_need_you: need,
        created_at: t("2027-01-10T08:00:00Z"),
        updated_at: t("2027-01-10T08:00:00Z"),
        preset: None,
    }
}

fn run(routine: RoutineId, state: RunState, at: &str) -> RoutineRun {
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine,
        label: "Start of day".into(),
        flow_type: FlowTypeName::Solo,
        started_by: StartedBy::Schedule,
        automatic: true,
        state,
        due_at: Some(t(at)),
        started_at: None,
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
        created_at: t(at),
        updated_at: t(at),
    }
}

fn read(number: u64, routines: Vec<Routine>, at: &str) -> RoutinesAction {
    RoutinesAction::Read(RoutinesRead {
        number,
        routines: Some(Routines {
            routines,
            flow_types: vec![FlowTypeName::Solo],
            read_at: t(at),
        }),
        failure: None,
    })
}

fn failed(number: u64) -> RoutinesAction {
    RoutinesAction::Read(RoutinesRead {
        number,
        routines: None,
        failure: Some("The daemon did not answer.".into()),
    })
}

fn updated(run: &RoutineRun) -> EventKind {
    EventKind::RoutineRunUpdated(Box::new(run.clone()))
}

#[test]
fn a_read_makes_the_routines_known_and_a_failed_one_leaves_them_unknown() {
    let mut model = RoutinesModel::default();
    assert_eq!(model.routines(), None, "unknown before a read");
    assert!(model.flow_types().is_empty());
    model.apply(failed(1));
    assert_eq!(
        model.routines(),
        None,
        "a failed first read leaves them unknown"
    );
    assert_eq!(model.failure(), Some("The daemon did not answer."));
    let start = routine("Start of day", 0);
    model.apply(read(2, vec![start.clone()], "2027-01-10T09:00:00Z"));
    assert_eq!(model.routines(), Some(std::slice::from_ref(&start)));
    assert_eq!(model.flow_types(), [FlowTypeName::Solo]);
    assert_eq!(model.failure(), None);
    model.apply(failed(3));
    assert_eq!(
        model.routines(),
        Some(std::slice::from_ref(&start)),
        "a failed read keeps the last known"
    );
    assert_eq!(model.failure(), Some("The daemon did not answer."));
}

#[test]
fn routines_changed_asks_for_a_read() {
    let mut model = RoutinesModel::default();
    model.apply(read(1, vec![routine("Triage", 0)], "2027-01-10T09:00:00Z"));
    assert!(!model.reread_wanted());
    assert!(model.apply_event(&EventKind::RoutinesChanged {}));
    assert!(model.reread_wanted());
    model.apply(RoutinesAction::ReadStarted(2));
    assert!(!model.reread_wanted(), "a read begun clears the mark");
}

#[test]
fn a_run_update_moves_the_last_run_and_its_history_row() {
    let mut model = RoutinesModel::default();
    let start = routine("Start of day", 0);
    let id = start.id;
    model.apply(read(1, vec![start], "2027-01-10T09:00:00Z"));
    let held = run(id, RunState::Held, "2027-01-10T08:50:00Z");
    model.apply(RoutinesAction::RunsRead {
        routine: id,
        page: RoutineRunsPage {
            runs: vec![held.clone()],
            more: false,
        },
        older: false,
    });
    let mut started = held.clone();
    started.state = RunState::Started;
    started.updated_at = t("2027-01-10T08:51:00Z");
    assert!(model.apply_event(&updated(&started)));
    let rows = &model
        .runs(id)
        .unwrap_or_else(|| panic!("History read"))
        .runs;
    assert_eq!(rows, &[started.clone()], "its row replaced in place");
    assert_eq!(
        model.routine(id).and_then(|r| r.last_run.clone()),
        Some(started.clone())
    );
    let next = run(id, RunState::Starting, "2027-01-11T08:50:00Z");
    model.apply_event(&updated(&next));
    let rows = &model
        .runs(id)
        .unwrap_or_else(|| panic!("History read"))
        .runs;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], next, "a newer run goes on top");
    assert_eq!(
        model.routine(id).and_then(|r| r.last_run.clone()),
        Some(next)
    );
}

#[test]
fn an_older_run_never_replaces_a_newer_last_run() {
    let mut model = RoutinesModel::default();
    let mut start = routine("Start of day", 0);
    let newer = run(start.id, RunState::Started, "2027-01-11T08:50:00Z");
    start.last_run = Some(newer.clone());
    let id = start.id;
    model.apply(read(1, vec![start], "2027-01-11T09:00:00Z"));
    let older = run(id, RunState::NotRun, "2027-01-10T08:50:00Z");
    model.apply_event(&updated(&older));
    assert_eq!(
        model.routine(id).and_then(|r| r.last_run.clone()),
        Some(newer)
    );
}

#[test]
fn a_read_begun_before_an_event_never_undoes_the_event() {
    let mut model = RoutinesModel::default();
    let mut start = routine("Start of day", 0);
    let held = run(start.id, RunState::Held, "2027-01-10T08:50:00Z");
    start.last_run = Some(held.clone());
    let id = start.id;
    model.apply(read(1, vec![start.clone()], "2027-01-10T08:55:00Z"));
    model.apply(RoutinesAction::ReadStarted(2));
    let mut started = held.clone();
    started.state = RunState::Started;
    model.apply_event(&updated(&started));
    // The read began before the event: it still holds the held run.
    model.apply(read(2, vec![start], "2027-01-10T08:55:30Z"));
    assert_eq!(
        model.routine(id).and_then(|r| r.last_run.clone()),
        Some(started)
    );
}

#[test]
fn a_page_of_older_runs_is_appended_once() {
    let mut model = RoutinesModel::default();
    let start = routine("Start of day", 0);
    let id = start.id;
    model.apply(read(1, vec![start], "2027-01-12T09:00:00Z"));
    let newest = run(id, RunState::Started, "2027-01-12T08:50:00Z");
    let middle = run(id, RunState::Started, "2027-01-11T08:50:00Z");
    let oldest = run(id, RunState::Missed, "2027-01-10T08:50:00Z");
    let page = |runs: Vec<RoutineRun>, more| RoutineRunsPage { runs, more };
    model.apply(RoutinesAction::RunsRead {
        routine: id,
        page: page(vec![newest.clone(), middle.clone()], true),
        older: false,
    });
    assert!(model.runs(id).is_some_and(|held| held.more));
    model.apply(RoutinesAction::RunsRead {
        routine: id,
        page: page(vec![middle.clone(), oldest.clone()], false),
        older: true,
    });
    let held = model.runs(id).unwrap_or_else(|| panic!("History read"));
    assert_eq!(
        held.runs,
        [newest, middle, oldest],
        "each run once, in order"
    );
    assert!(!held.more, "more is the last page's");
}

#[test]
fn runs_need_you_is_the_sum() {
    let mut model = RoutinesModel::default();
    assert_eq!(model.runs_need_you(), 0);
    model.apply(read(
        1,
        vec![routine("A", 2), routine("B", 0), routine("C", 3)],
        "2027-01-10T09:00:00Z",
    ));
    assert_eq!(model.runs_need_you(), 5);
}

#[test]
fn read_at_is_the_newest_read_s() {
    let mut model = RoutinesModel::default();
    assert_eq!(model.read_at(), None);
    model.apply(read(2, vec![], "2027-01-10T09:05:00Z"));
    assert_eq!(model.read_at(), Some(t("2027-01-10T09:05:00Z")));
    model.apply(read(1, vec![], "2027-01-10T09:00:00Z"));
    assert_eq!(
        model.read_at(),
        Some(t("2027-01-10T09:05:00Z")),
        "an answer numbered lower never moves it back"
    );
    model.apply(read(3, vec![], "2027-01-10T09:10:00Z"));
    assert_eq!(model.read_at(), Some(t("2027-01-10T09:10:00Z")));
}

#[test]
fn seen_is_sent_once_per_read() {
    let mut model = RoutinesModel::default();
    assert_eq!(model.seen_to_send(), None, "nothing before a read");
    model.apply(read(1, vec![], "2027-01-10T09:05:00Z"));
    assert_eq!(model.seen_to_send(), Some(t("2027-01-10T09:05:00Z")));
    model.apply(RoutinesAction::SeenSent(t("2027-01-10T09:05:00Z")));
    assert_eq!(model.seen_to_send(), None, "sent already");
    model.apply(read(2, vec![], "2027-01-10T09:06:00Z"));
    assert_eq!(
        model.seen_to_send(),
        Some(t("2027-01-10T09:06:00Z")),
        "a newer read"
    );
}

#[test]
fn debug_prints_no_label_or_prompt() {
    let mut model = RoutinesModel::default();
    let mut start = routine("Start of day", 1);
    let mut failed = run(start.id, RunState::Failed, "2027-01-10T08:50:00Z");
    failed.reason_code = Some(RunReason::IntentNotMade);
    failed.reason = Some("private-reason".into());
    start.last_run = Some(failed);
    model.apply(read(1, vec![start], "2027-01-10T09:00:00Z"));
    let printed = format!("{model:?}");
    assert!(!printed.contains("Start of day"), "{printed}");
    assert!(!printed.contains("Plan the day"), "{printed}");
    assert!(!printed.contains("private-reason"), "{printed}");
    assert!(
        printed.contains("routines: Some(1)"),
        "the counts: {printed}"
    );
    let _ = TimeDelta::zero();
}

#[test]
fn changes_counts_reloads_and_run_updates() {
    let mut model = RoutinesModel::default();
    let start = routine("Start of day", 0);
    assert_eq!(model.changes(), 0);
    model.apply(read(2, vec![start.clone()], "2027-01-11T09:00:00Z"));
    assert_eq!(model.changes(), 1);
    model.apply(failed(3));
    assert_eq!(model.changes(), 1, "a failed read is no reload");
    model.apply(read(1, vec![start.clone()], "2027-01-11T08:00:00Z"));
    assert_eq!(model.changes(), 1, "an older answer is no reload");
    let started = run(start.id, RunState::Started, "2027-01-12T13:50:00Z");
    model.apply_event(&updated(&started));
    assert_eq!(model.changes(), 2);
    model.apply(RoutinesAction::RunChanged(Box::new(started)));
    assert_eq!(model.changes(), 3);
}

#[test]
fn changed_in_sees_runs_in_the_range_and_every_reload() {
    let (from, to) = (t("2027-01-11T05:00:00Z"), t("2027-01-18T05:00:00Z"));
    let mut model = RoutinesModel::default();
    let start = routine("Start of day", 0);
    model.apply(read(1, vec![start.clone()], "2027-01-11T09:00:00Z"));
    let seen = model.changes();
    assert!(!model.changed_in(seen, from, to));
    model.apply_event(&updated(&run(
        start.id,
        RunState::Started,
        "2027-02-12T13:50:00Z",
    )));
    assert!(!model.changed_in(seen, from, to), "a run next month");
    let mut missed = run(start.id, RunState::Missed, "2027-01-20T13:50:00Z");
    missed.first_missed = Some(t("2027-01-09T13:50:00Z"));
    missed.missed_count = 12;
    model.apply_event(&updated(&missed));
    assert!(
        model.changed_in(seen, from, to),
        "a missed row across the week"
    );
    let seen = model.changes();
    model.apply_event(&updated(&run(
        start.id,
        RunState::Skipped,
        "2027-01-13T13:50:00Z",
    )));
    assert!(model.changed_in(seen, from, to));
    assert!(!model.changed_in(model.changes(), from, to));
    let seen = model.changes();
    model.apply(read(2, vec![start.clone()], "2027-01-11T10:00:00Z"));
    assert!(model.changed_in(seen, t("2030-01-01T00:00:00Z"), t("2030-01-08T00:00:00Z")));
    // Past the last 64 changes, older is a change.
    let seen = model.changes();
    for i in 0..70 {
        model.apply_event(&updated(&run(
            start.id,
            RunState::Started,
            &format!("2027-03-01T{:02}:00:00Z", i % 24),
        )));
    }
    assert!(model.changed_in(seen, from, to));
}
