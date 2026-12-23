//! A routine's History rows.

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use helmsmith_protocol::ids::{AgentId, IntentId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{FlowTypeName, IntentState};
use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState, StartedBy};
use helmsmith_routines_model::history_vm::{run_rows, state_text, who_text, IntentSeen, RunRowVm};

fn t(text: &str) -> DateTime<Utc> {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap_or_else(|| panic!("UTC"))
}

fn run(state: RunState, reason: Option<RunReason>) -> RoutineRun {
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: RoutineId::new(),
        label: "Start of day".into(),
        flow_type: FlowTypeName::Solo,
        started_by: StartedBy::Schedule,
        automatic: true,
        state,
        due_at: Some(t("2027-01-11T08:50:00Z")),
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
        reason_code: reason,
        reason: reason.map(|r| r.sentence().to_owned()),
        created_at: t("2027-01-11T08:50:00Z"),
        updated_at: t("2027-01-11T08:50:00Z"),
    }
}

fn rows(runs: &[RoutineRun], seen: Option<IntentSeen>) -> Vec<RunRowVm> {
    run_rows(runs, &|_| seen, t("2027-01-12T09:00:00Z"), &utc())
}

#[test]
fn every_state_has_its_words() {
    let words: Vec<&str> = [
        RunState::Starting,
        RunState::Held,
        RunState::Started,
        RunState::Skipped,
        RunState::NotRun,
        RunState::Missed,
        RunState::Failed,
    ]
    .into_iter()
    .map(|state| state_text(&run(state, None), None))
    .collect();
    assert_eq!(
        words,
        [
            "Starting",
            "Waiting to start",
            "Started",
            "Skipped",
            "Not run",
            "Missed",
            "Failed"
        ]
    );
    let row = &rows(&[run(RunState::NotRun, Some(RunReason::HeldTooLong))], None)[0];
    assert_eq!(
        row.sentence,
        format!("Not run: {}", RunReason::HeldTooLong.sentence())
    );
    assert_eq!(row.when, "Jan 11 at 8:50 AM");
    assert_eq!(
        rows(&[run(RunState::Started, None)], None)[0].sentence,
        "Started"
    );
}

#[test]
fn who_started_it() {
    assert_eq!(who_text(StartedBy::Person), "You");
    assert_eq!(who_text(StartedBy::Schedule), "Schedule");
    assert_eq!(who_text(StartedBy::CatchUp), "Late");
}

#[test]
fn a_missed_row_says_its_span_and_reason() {
    let mut missed = run(RunState::Missed, Some(RunReason::NotRunning));
    missed.missed_count = 3;
    missed.first_missed = Some(t("2027-01-09T08:50:00Z"));
    let row = &rows(&[missed], None)[0];
    assert_eq!(
        row.sentence,
        format!(
            "Missed 3 runs, Jan 9 at 8:50 AM – Jan 11 at 8:50 AM: {}",
            RunReason::NotRunning.sentence()
        )
    );
}

#[test]
fn a_single_missed_run_says_one_time() {
    let mut missed = run(RunState::Missed, Some(RunReason::Asleep));
    missed.missed_count = 1;
    let row = &rows(&[missed], None)[0];
    assert_eq!(
        row.sentence,
        format!(
            "Missed 1 run, Jan 11 at 8:50 AM: {}",
            RunReason::Asleep.sentence()
        )
    );
}

#[test]
fn held_rows_and_queued_runs_offer_cancel() {
    assert!(rows(&[run(RunState::Held, None)], None)[0].cancel);
    let mut started = run(RunState::Started, None);
    started.intent_id = Some(IntentId::new());
    let queued = IntentSeen {
        state: IntentState::Queued,
        open_agent: None,
    };
    assert!(rows(&[started.clone()], Some(queued))[0].cancel);
    let sent = IntentSeen {
        state: IntentState::Sent,
        open_agent: None,
    };
    assert!(
        !rows(&[started], Some(sent))[0].cancel,
        "an intent already sent"
    );
}

#[test]
fn a_queued_run_reads_waiting_to_start() {
    let mut started = run(RunState::Started, None);
    started.intent_id = Some(IntentId::new());
    let queued = IntentSeen {
        state: IntentState::Queued,
        open_agent: None,
    };
    assert_eq!(rows(&[started], Some(queued))[0].state, "Waiting to start");
}

#[test]
fn open_intent_is_offered_with_or_without_an_open_agent() {
    let mut started = run(RunState::Started, None);
    let intent = IntentId::new();
    started.intent_id = Some(intent);
    let agent = AgentId::new();
    let open = IntentSeen {
        state: IntentState::Sent,
        open_agent: Some(agent),
    };
    let row = &rows(&[started.clone()], Some(open))[0];
    assert_eq!((row.intent, row.chat), (Some(intent), Some(agent)));
    let closed = IntentSeen {
        state: IntentState::Resolved,
        open_agent: None,
    };
    let row = &rows(&[started], Some(closed))[0];
    assert_eq!(
        (row.intent, row.chat),
        (Some(intent), None),
        "a closed agent's chat is not offered"
    );
}

#[test]
fn a_reason_this_build_lacks_still_shows_its_sentence() {
    let mut failed = run(RunState::Failed, None);
    failed.reason_code = None;
    failed.reason = Some("A newer reason this build does not know.".into());
    let row = &rows(&[failed], None)[0];
    assert_eq!(
        row.sentence,
        "Failed: A newer reason this build does not know."
    );
    let _ = TimeDelta::zero();
}
