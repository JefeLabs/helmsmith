//! The shared gate with the real operations and routines over one store:
//! the slot of 3 and the day's 50 shared, a routine's run leaving the last
//! free slot to an alert's waiting call, alerts filling all three, runs by
//! hand never counted in the slot, and no intents lock ever waited on under
//! the starts lock. Operations' own calls are written as rows; the alerts'
//! minute that starts a waiting call is operation_follow_ups.rs's.
#![cfg(unix)]

mod common;
#[path = "common/routine_world.rs"]
mod routine_world;

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::ids::{AlertId, OperationCallId, RoutineId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, OperationCall, OperationOutcome,
};
use helmsmith_protocol::routine::{RunReason, RunState};
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::operations::rows::operations::OperationRows;
use helmsmith_runtime::operations::SlotUser;
use helmsmith_runtime::routines::RoutineError;
use routine_world::{world, RunWorld};
use serde_json::json;

/// `n` automatic chat calls of a made-up alert each, in `state`, made at
/// `at`.
async fn calls(
    w: &RunWorld,
    n: usize,
    state: CallState,
    at: DateTime<Utc>,
) -> Vec<OperationCallId> {
    let mut ids = Vec::new();
    for _ in 0..n {
        let call = OperationCall {
            id: OperationCallId::new(),
            operation_id: "made-up:op".into(),
            label: "Triage".into(),
            started_by: CallStarter::Alert {
                alert_id: AlertId::new(),
                monitor_id: "m1".into(),
                automatic: true,
            },
            state,
            outcome: OperationOutcome::Chat,
            agent_id: None,
            intent_id: None,
            records: vec![],
            record_count: 0,
            left_out: 0,
            reason: None,
            created_at: at,
            updated_at: at,
        };
        let written = w.store.insert_call(&call, &[], true).await;
        assert!(written.unwrap_or_else(|e| panic!("writes the call: {e}")));
        ids.push(call.id);
    }
    ids
}

/// `n` routines due at 08:50, each run started with its turn held open.
async fn working_routines(w: &mut RunWorld, n: usize) -> Vec<RoutineId> {
    w.turns.hold();
    let mut ids = Vec::new();
    for k in 0..n {
        ids.push(
            w.make(&format!("Working {k}"), &w.web.clone(), json!({}))
                .await,
        );
    }
    w.pass_to_due().await;
    for id in &ids {
        let row = w.settled(*id).await;
        assert_eq!(row.state, RunState::Started, "{:?}", row.reason);
    }
    ids
}

async fn slot_code(w: &RunWorld, user: SlotUser) -> Option<&'static str> {
    w.gate
        .slot_refusal(w.routines_now(), user)
        .await
        .unwrap_or_else(|e| panic!("checks: {e}"))
        .map(|r| r.code)
}

#[tokio::test]
async fn operations_and_routines_share_the_three() {
    let mut w = world().await;
    working_routines(&mut w, 1).await;
    let now = w.routines_now();
    calls(&w, 2, CallState::Starting, now).await;
    assert_eq!(
        slot_code(&w, SlotUser::Alert).await,
        Some("automatic_at_once")
    );
    // A due time of another routine is held.
    let other = w
        .make(
            "Nightly deps",
            &w.web.clone(),
            json!({"schedule": {"zone": "America/New_York", "times": ["55 8 * * 1-5"]}}),
        )
        .await;
    w.pass_and_tick(Duration::from_secs(5 * 60)).await;
    let row = w.settled(other).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::Held, Some(RunReason::AtOnce))
    );
    w.turns.release(10);
}

#[tokio::test]
async fn routines_leave_the_next_free_slot_to_a_waiting_alert() {
    let mut w = world().await;
    working_routines(&mut w, 2).await;
    let now = w.routines_now();
    calls(&w, 1, CallState::Waiting, now).await;
    assert_eq!(slot_code(&w, SlotUser::Routine).await, Some("alert_waits"));
    assert_eq!(
        slot_code(&w, SlotUser::Alert).await,
        None,
        "the alert's slot"
    );
    let other = w
        .make(
            "Nightly deps",
            &w.web.clone(),
            json!({"schedule": {"zone": "America/New_York", "times": ["55 8 * * 1-5"]}}),
        )
        .await;
    w.pass_and_tick(Duration::from_secs(5 * 60)).await;
    let row = w.settled(other).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::Held, Some(RunReason::AlertWaits))
    );
    w.turns.release(10);
}

#[tokio::test]
async fn alerts_may_fill_all_three() {
    let mut w = world().await;
    working_routines(&mut w, 2).await;
    // No alert waits: a third alert's call may start.
    assert_eq!(slot_code(&w, SlotUser::Alert).await, None);
    let now = w.routines_now();
    calls(&w, 1, CallState::Starting, now).await;
    let other = w
        .make(
            "Nightly deps",
            &w.web.clone(),
            json!({"schedule": {"zone": "America/New_York", "times": ["55 8 * * 1-5"]}}),
        )
        .await;
    w.pass_and_tick(Duration::from_secs(5 * 60)).await;
    let row = w.settled(other).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::Held, Some(RunReason::AtOnce))
    );
    w.turns.release(10);
}

#[tokio::test]
async fn a_waiting_alert_ends_with_its_alert() {
    let mut w = world().await;
    working_routines(&mut w, 2).await;
    let now = w.routines_now();
    let waiting = calls(&w, 1, CallState::Waiting, now).await;
    assert_eq!(slot_code(&w, SlotUser::Routine).await, Some("alert_waits"));
    // The alert recovered: its call ends, and routines may use all three.
    let mut call = w
        .store
        .call(waiting[0])
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the call"));
    call.state = CallState::NotRun;
    call.reason = Some("not run: the alert recovered or was muted before a slot was free".into());
    let ended = w.store.update_waiting_call(&call, None).await;
    assert!(ended.unwrap_or_else(|e| panic!("writes: {e}")));
    assert_eq!(slot_code(&w, SlotUser::Routine).await, None);
    w.turns.release(10);
}

#[tokio::test]
async fn operations_and_routines_share_the_fifty() {
    let w = world().await;
    let now = w.routines_now();
    let hour_ago = now - TimeDelta::hours(1);
    calls(&w, 30, CallState::Started, hour_ago).await;
    let id = w
        .make(
            "Start of day",
            &w.web.clone(),
            json!({"runs_a_day": "no_limit"}),
        )
        .await;
    for _ in 0..20 {
        sqlx::query(
            "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
             state, started_at, created_at, updated_at) VALUES (?, ?, 'Start of day', 'solo', \
             'person', 0, 'failed', ?, ?, ?)",
        )
        .bind(helmsmith_protocol::ids::RoutineRunId::new().to_string())
        .bind(id.to_string())
        .bind(helmsmith_runtime::store::ts(hour_ago))
        .bind(helmsmith_runtime::store::ts(hour_ago))
        .bind(helmsmith_runtime::store::ts(hour_ago))
        .execute(w.store.writer())
        .await
        .unwrap_or_else(|e| panic!("writes a run: {e}"));
    }
    let refused = w
        .gate
        .day_refusal(now)
        .await
        .unwrap_or_else(|e| panic!("checks: {e}"));
    assert_eq!(refused.map(|r| r.code), Some("automatic_ceiling"));
    assert!(matches!(
        w.routines.run_now(id).await,
        Err(RoutineError::Cap { own: false, .. })
    ));
}

#[tokio::test]
async fn a_run_by_hand_never_refuses_an_alert_by_the_slot() {
    let w = world().await;
    w.turns.hold();
    for k in 0..3 {
        let id = w
            .make(&format!("By hand {k}"), &w.web.clone(), json!({}))
            .await;
        let run = w
            .routines
            .run_now(id)
            .await
            .unwrap_or_else(|e| panic!("runs: {e:?}"));
        assert_eq!(run.state, RunState::Started, "{:?}", run.reason);
    }
    assert_eq!(slot_code(&w, SlotUser::Alert).await, None);
    w.turns.release(10);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alert_is_written_while_a_send_holds_the_intents_start_lock() {
    let mut w = world().await;
    let id = w.make("Start of day", &w.web.clone(), json!({})).await;
    // A routine's run started 13 hours ago, its intent still queued.
    let mut new = helmsmith_runtime::intents::NewRoutineIntent {
        origin: helmsmith_protocol::intent::RoutineRunOrigin {
            run_id: helmsmith_protocol::ids::RoutineRunId::new(),
            routine_id: id,
            label: "Start of day".into(),
            automatic: true,
            records: vec![],
            record_count: 0,
            model: None,
            effort: None,
        },
        title: "Start of day · Jan 10".into(),
        slug: "routine-20270110-abcdef".into(),
        message: "Plan my day".into(),
        kind: helmsmith_protocol::intent::IntentKind::Task,
        repo: w.web.id,
        more_repos: vec![],
        program: None,
    };
    let run_id = new.origin.run_id;
    let made = w
        .intents
        .make_routine_intent(new.clone())
        .await
        .unwrap_or_else(|e| panic!("makes the intent: {e}"));
    let mut queued = made.clone();
    queued.state = IntentState::Queued;
    queued.queued_at = Some(Utc::now());
    w.store
        .save_intent(&queued)
        .await
        .unwrap_or_else(|e| panic!("queues it: {e}"));
    let due = w.routines_now() - TimeDelta::hours(13);
    sqlx::query(
        "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
         state, due_at, started_at, intent_id, created_at, updated_at) VALUES (?, ?, \
         'Start of day', 'solo', 'schedule', 1, 'started', ?, ?, ?, ?, ?)",
    )
    .bind(run_id.to_string())
    .bind(id.to_string())
    .bind(helmsmith_runtime::store::ts(due))
    .bind(helmsmith_runtime::store::ts(due))
    .bind(made.id.to_string())
    .bind(helmsmith_runtime::store::ts(due))
    .bind(helmsmith_runtime::store::ts(due))
    .execute(w.store.writer())
    .await
    .unwrap_or_else(|e| panic!("writes the run: {e}"));
    new.slug = String::new();
    // A slow Send holds the intents' start lock.
    let intents = w.intents.clone();
    let send_holds = intents.hold_starts_for_test().await;
    let mut rc = w.rc.take().unwrap_or_else(|| panic!("the clock"));
    w.ticks.pass(Duration::from_secs(1));
    let ticking = tokio::spawn(async move {
        rc.tick().await;
        rc
    });
    // The tick reaches its bounds pass, whose withdraw waits on the start
    // lock (half a second: the store answers from its own thread).
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !ticking.is_finished(),
        "the tick waits for the intents' start lock"
    );
    // Meanwhile an alert's automatic call takes the starts lock, as the
    // monitors' evaluation does, and is written.
    let starts = w.gate.starts().mutex();
    let taken = tokio::time::timeout(Duration::from_secs(5), starts.lock()).await;
    assert!(
        taken.is_ok(),
        "the starts lock was free while the bounds waited"
    );
    drop(taken);
    let now = w.routines_now();
    calls(&w, 1, CallState::Starting, now).await;
    drop(send_holds);
    w.rc = Some(
        ticking
            .await
            .unwrap_or_else(|e| panic!("the tick ran: {e}")),
    );
    let row = w
        .rows(id)
        .await
        .into_iter()
        .find(|r| r.id == run_id)
        .unwrap_or_else(|| panic!("the run"));
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::NotRun, Some(RunReason::QueuedTooLong))
    );
}

#[tokio::test]
async fn a_carrier_that_panics_leaves_its_slot_to_an_alert_at_once() {
    let mut w = world().await;
    let id = w.make("Start of day", &w.web.clone(), json!({})).await;
    let now = w.routines_now();
    calls(&w, 2, CallState::Starting, now).await;
    w.solo
        .panic_make
        .store(true, std::sync::atomic::Ordering::SeqCst);
    w.pass_to_due().await;
    let row = w.settled(id).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::NotRun, Some(RunReason::CouldNotStart))
    );
    // The two calls and nothing else: an alert's run may start now.
    assert_eq!(slot_code(&w, SlotUser::Alert).await, None);
}
