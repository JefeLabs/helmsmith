//! The notices of a routine's runs, by the badge's rule.

use chrono::{DateTime, Utc};
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState, StartedBy};
use helmsmith_routines_model::notice_vm::{more_notice, needs_you, notice_of};

fn t(text: &str) -> DateTime<Utc> {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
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

const STATES: [RunState; 7] = [
    RunState::Starting,
    RunState::Held,
    RunState::Started,
    RunState::Skipped,
    RunState::NotRun,
    RunState::Missed,
    RunState::Failed,
];

/// The daemon's `runs_need_you`, written out as its SQL says it:
/// `(state IN ('not_run', 'failed', 'missed') OR (state = 'skipped' AND
/// reason_code = 'last_run_waiting')) AND (reason_code IS NULL OR
/// reason_code NOT IN ('runs_not_built', 'cancelled', 'routine_paused',
/// 'routine_changed', 'routine_deleted'))`.
fn the_daemon_s_where(state: &str, code: Option<&str>) -> bool {
    let counted_state = ["not_run", "failed", "missed"].contains(&state)
        || (state == "skipped" && code == Some("last_run_waiting"));
    let left_out = [
        "runs_not_built",
        "cancelled",
        "routine_paused",
        "routine_changed",
        "routine_deleted",
    ];
    counted_state && code.is_none_or(|code| !left_out.contains(&code))
}

/// A wire value's name, as the daemon stores it.
fn name(value: serde_json::Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("a string"))
        .to_owned()
}

fn state_name(state: RunState) -> String {
    name(serde_json::to_value(state).unwrap_or_else(|e| panic!("{e}")))
}

fn reason_name(reason: RunReason) -> String {
    name(serde_json::to_value(reason).unwrap_or_else(|e| panic!("{e}")))
}

#[test]
fn needs_you_is_the_daemon_s_rule() {
    let mut checked = 0;
    for state in STATES {
        let reasons = std::iter::once(None).chain(RunReason::ALL.into_iter().map(Some));
        for reason in reasons {
            let code = reason.map(reason_name);
            let expected = the_daemon_s_where(&state_name(state), code.as_deref());
            assert_eq!(
                needs_you(&run(state, reason)),
                expected,
                "{state:?} with {reason:?}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, STATES.len() * (RunReason::ALL.len() + 1));
}

#[test]
fn each_state_has_its_notice() {
    let body = |run: &RoutineRun| notice_of(run).map(|notice| notice.body);
    assert_eq!(
        body(&run(RunState::Started, None)).as_deref(),
        Some("Started on schedule.")
    );
    let mut late = run(RunState::Started, None);
    late.started_by = StartedBy::CatchUp;
    assert_eq!(
        body(&late).as_deref(),
        Some("Started late, after a missed run.")
    );
    let mut missed = run(RunState::Missed, Some(RunReason::Asleep));
    missed.missed_count = 1;
    let asleep = RunReason::Asleep.sentence();
    assert_eq!(body(&missed), Some(format!("Missed a run: {asleep}")));
    missed.missed_count = 4;
    assert_eq!(body(&missed), Some(format!("Missed 4 runs: {asleep}")));
    let held_too_long = RunReason::HeldTooLong.sentence();
    assert_eq!(
        body(&run(RunState::NotRun, Some(RunReason::HeldTooLong))),
        Some(format!("Not run: {held_too_long}"))
    );
    let refused = RunReason::SendRefused.sentence();
    assert_eq!(
        body(&run(RunState::Failed, Some(RunReason::SendRefused))),
        Some(format!("Could not start: {refused}"))
    );
    let waiting = RunReason::LastRunWaiting.sentence();
    assert_eq!(
        body(&run(RunState::Skipped, Some(RunReason::LastRunWaiting))),
        Some(format!("Skipped: {waiting}"))
    );
    let notice = notice_of(&run(RunState::Started, None)).unwrap_or_else(|| panic!("a notice"));
    assert_eq!(notice.title, "Start of day");
    let counted = more_notice(1);
    assert_eq!(
        (
            counted.tag.as_str(),
            counted.title.as_str(),
            counted.body.as_str()
        ),
        ("routine-runs-more", "Routines", "1 more routine run")
    );
    assert_eq!(more_notice(5).body, "5 more routine runs");
}

#[test]
fn the_person_s_own_acts_are_not_told() {
    for reason in [
        RunReason::Cancelled,
        RunReason::RoutinePaused,
        RunReason::RoutineChanged,
        RunReason::RoutineDeleted,
        RunReason::RunsNotBuilt,
    ] {
        for state in [
            RunState::NotRun,
            RunState::Skipped,
            RunState::Missed,
            RunState::Failed,
        ] {
            assert_eq!(
                notice_of(&run(state, Some(reason))),
                None,
                "{state:?} {reason:?}"
            );
        }
    }
}

#[test]
fn a_run_now_s_start_is_not_told_and_its_failure_is() {
    let mut started = run(RunState::Started, None);
    started.automatic = false;
    started.started_by = StartedBy::Person;
    assert_eq!(notice_of(&started), None);
    let mut failed = run(RunState::Failed, Some(RunReason::IntentNotMade));
    failed.automatic = false;
    failed.started_by = StartedBy::Person;
    assert!(notice_of(&failed).is_some(), "the person did not do that");
}

#[test]
fn held_and_starting_runs_say_nothing() {
    for state in [RunState::Starting, RunState::Held] {
        assert_eq!(notice_of(&run(state, None)), None);
        assert_eq!(notice_of(&run(state, Some(RunReason::AtOnce))), None);
    }
}

#[test]
fn debug_prints_the_tag_only() {
    let made = run(RunState::NotRun, Some(RunReason::HeldTooLong));
    let notice = notice_of(&made).unwrap_or_else(|| panic!("a notice"));
    let printed = format!("{notice:?}");
    assert!(printed.contains(&format!("routine-run-{}", made.id)));
    assert!(!printed.contains("Start of day"));
    assert!(!printed.contains(RunReason::HeldTooLong.sentence()));
}
