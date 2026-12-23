//! A monitor's operation, run when one of its alerts opens: each check that
//! needs no slow work, made under the evaluation lock, and the call it writes
//! `not_run` with its reason; then the run of a claimed call, off the lock
//! (the records, the repository, the place, the disk, the program's checks,
//! the agent or the intent), which ends its call `started`, `not_run` or
//! `failed`. Over the fixture of `common/operations.rs`, whose monitor
//! service runs on a clock 25 hours behind the real time and is evaluated by
//! each test.

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use common::logs::logs;
use helmsmith_programs_service::Use;
use helmsmith_protocol::agent::{AgentProgram, Isolation};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::OperationCallId;
use helmsmith_protocol::intent::{CreateIntentRequest, IntentFilter, Phase, SeedInput};
use helmsmith_protocol::limits::{DiskReading, MemoryReading, PlanStatus, PlanWindow, GIB};
use helmsmith_protocol::monitor::MonitorKind;
use helmsmith_protocol::program::HoldReason;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, CapSetting, NewPromptOperation, OnAlert, OperationOutcome,
};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::limits::rows::limits::LimitRows;
use helmsmith_runtime::operations::rows::operations::OperationRows;
use helmsmith_runtime::operations::CallAnswer;
use helmsmith_runtime::store::Store;
use operations_support::{
    dataset_op, ops_fixture_with_follow_ups, ops_fixture_with_follow_ups_and_programs,
    ops_fixture_with_follow_ups_no_intents, ops_fixture_with_follow_ups_on,
    ops_fixture_with_follow_ups_sandboxed, ops_fixture_with_follow_ups_sandboxed_refused,
    records_call, row_op, shape_row_op, ticket_monitor, wait_for_requests, wait_until_calls,
    wait_until_settled, REFUSED_ENV, WAIT,
};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tokio_util::sync::CancellationToken;

/// What a call refused by the slot of 3 says while it waits.
const WAITS_AT_ONCE: &str = "waits for a free slot: 3 automatic runs are already starting or \
                             working on this daemon, the most it runs at once";
/// What a waiting call says when its alert ended first.
const ALERT_ENDED: &str = "not run: the alert recovered or was muted before a slot was free";

fn gib(free: u64, total: u64) -> MemoryReading {
    MemoryReading {
        available_bytes: free * GIB,
        total_bytes: total * GIB,
    }
}

#[tokio::test]
async fn an_automatic_chat_run_in_a_folder_of_this_computer_is_not_run() {
    let fx = ops_fixture_with_follow_ups(3).await; // worktree agents, no sandbox
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert!(calls.iter().all(|c| c.state == CallState::NotRun
        && c.reason.as_deref()
            == Some("not run: an automatic run starts an agent only in a container, or in a sandbox as a worktree agent; this daemon's new agents of this repository work in a folder of this computer")));
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    // Refused before the cap.
    assert_eq!(
        fx.operations()
            .follow_up(&monitor)
            .await
            .unwrap()
            .unwrap()
            .runs_last_day,
        0
    );
}

#[tokio::test]
async fn an_automatic_run_never_probes_a_held_program() {
    let fx = ops_fixture_with_follow_ups_and_programs(5).await;
    // The fixture's program service reads the real clock: a hold whose end has passed.
    fx.programs()
        .set_hold(
            AgentProgram::ClaudeCode,
            HoldReason::Failing,
            Some(Utc::now() - TimeDelta::minutes(1)),
            None,
        )
        .await
        .unwrap();
    // Now probing: a person's message would probe.
    fx.programs().expire_due().await;
    assert!(fx
        .programs()
        .admit(AgentProgram::ClaudeCode, Use::Message)
        .is_ok());
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id.clone(),
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 3).await;
    assert!(calls.iter().all(|c| c.state == CallState::NotRun
        && c.reason.as_deref()
            == Some("not run: Claude Code is held on this runtime and is being tried again")));
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    // A person's call is let through as a person's message is.
    assert!(matches!(
        fx.operations()
            .call(&op.id, records_call(&["T1"]))
            .await
            .unwrap(),
        CallAnswer::Started(_)
    ));
}

#[tokio::test]
async fn an_automatic_intent_run_never_probes_the_polish_program() {
    // The default program, which runs every polish pass, is probing; the operation names another.
    let fx = ops_fixture_with_follow_ups_and_programs(3).await;
    fx.programs()
        .set_hold(
            AgentProgram::ClaudeCode,
            HoldReason::Failing,
            Some(Utc::now() - TimeDelta::minutes(1)),
            None,
        )
        .await
        .unwrap();
    fx.programs().expire_due().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            program: Some(AgentProgram::Codex),
            ..row_op("Plan", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert!(calls.iter().all(|c| c.reason.as_deref()
        == Some("not run: Claude Code is held on this runtime and is being tried again")));
    assert!(fx
        .state
        .intents
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
    assert!(fx.harness.structured_calls().is_empty()); // no polish pass ran
}

#[tokio::test]
async fn a_limits_hold_and_spacing_hold_automatic_runs() {
    // T1 and T3 open; a memory floor also spaces starts.
    let fx = ops_fixture_with_follow_ups_sandboxed(3).await;
    fx.set_defaults(|d| d.limits.memory_min_free_gb = Some(4))
        .await;
    fx.probe.set_memory(Some(gib(1, 32)));
    fx.limits.sample_now().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let held = wait_until_settled(&fx, &monitor, 2).await;
    assert!(held.iter().all(|c| c.reason.as_deref()
        == Some(
            "not run: this daemon's limits hold new agents now: the free memory is under the limit"
        )));
    // Memory freed, and an agent started just now: the limits' clock is fixed, so within the minute.
    fx.probe.set_memory(Some(gib(16, 32)));
    fx.limits.sample_now().await;
    fx.limits.note_start().await;
    fx.open_tickets(&["T2"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert_eq!(
        wait_until_settled(&fx, &monitor, 3).await[0]
            .reason
            .as_deref(),
        Some(
            "not run: this daemon's limits hold new agents now: an agent started less than a minute ago"
        )
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_automatic_chat_run_still_starting_spaces_the_next() {
    // T1 open; a memory floor spaces starts, and holds nothing.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    fx.set_defaults(|d| d.limits.memory_min_free_gb = Some(4))
        .await;
    fx.probe.set_memory(Some(gib(16, 32)));
    fx.limits.sample_now().await;
    fx.insert_automatic_calls(1, OperationOutcome::Chat, CallState::Starting, 0)
        .await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: this daemon's limits hold new agents now: another automatic run is still starting its agent")
    );
}

#[tokio::test]
async fn three_automatic_chat_runs_starting_hold_a_fourth() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    fx.insert_automatic_calls(3, OperationOutcome::Chat, CallState::Starting, 0)
        .await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        (calls[0].state, calls[0].reason.as_deref()),
        (CallState::Waiting, Some(WAITS_AT_ONCE))
    );
}

#[tokio::test]
async fn the_limit_on_agents_working_at_once_holds_an_automatic_run() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    fx.set_defaults(|d| d.queue_limit = Some(2)).await;
    fx.insert_automatic_calls(2, OperationOutcome::Chat, CallState::Starting, 0)
        .await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        (calls[0].state, calls[0].reason.as_deref()),
        (
            CallState::Waiting,
            Some(
                "waits for a free slot: this daemon already has 2 agents working, its limit on \
                 agents working at once"
            )
        )
    );
}

#[tokio::test]
async fn three_automatic_intents_starting_hold_a_fourth() {
    let fx = ops_fixture_with_follow_ups(2).await; // T1 open
    fx.insert_automatic_calls(3, OperationOutcome::Intent, CallState::Starting, 0)
        .await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: 3 intents made by automatic runs are already being polished on this daemon, the most it polishes at once")
    );
}

#[tokio::test]
async fn a_record_with_an_automatic_run_of_the_operation_today_is_skipped() {
    let fx = ops_fixture_with_follow_ups(4).await; // T1, T3 open
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id.clone(),
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // A failed run counts; a run not run does not.
    fx.insert_automatic_call_on(&op.id, "T1", CallState::Failed, 2)
        .await;
    fx.insert_automatic_call_on(&op.id, "T3", CallState::NotRun, 2)
        .await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let skipped: Vec<_> = wait_until_settled(&fx, &monitor, 1)
        .await
        .into_iter()
        .filter(|c| {
            c.reason.as_deref()
                == Some("not run: this record already had an automatic run of this operation in the last 24 hours")
        })
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].records[0].id, "T1");
}

#[tokio::test]
async fn automatic_intents_switched_off_make_nothing() {
    let fx = ops_fixture_with_follow_ups_no_intents(1).await; // T1 open
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Plan", "{row.title}")
        })
        .await
        .unwrap();
    let set = fx
        .operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id.clone(),
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        set.note.as_deref(),
        Some("an automatic run of this operation will not run: on this daemon it makes no intent by itself; run it by hand from the alert's row")
    );
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: an automatic run of this operation makes no intent on this daemon; run it by hand from the alert's row")
    );
    assert!(fx
        .state
        .intents
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
    // By hand it still makes one.
    assert!(matches!(
        fx.operations()
            .call(&op.id, records_call(&["T1"]))
            .await
            .unwrap(),
        CallAnswer::Started(_)
    ));
}

#[tokio::test]
async fn an_operation_gone_from_its_plugin_is_not_run_and_says_why() {
    // A person's count monitor over the `desk` plugin's `case` resource, given the `tickets`
    // plugin's shape operation `tickets:sweep_all` (shape `ticket`, dataset); then `tickets` is
    // disabled, so its operations are no longer listed, while `desk` still syncs and alerts.
    let fx = ops_fixture_with_follow_ups(5).await;
    let monitor = fx.count_monitor_on_desk_cases().await; // alerts at 1
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: "tickets:sweep_all".into(),
                run_cap: CapSetting::Default,
            },
        )
        .await
        .unwrap();
    fx.state
        .plugins
        .set_enabled("tickets", false)
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        (calls[0].state, calls[0].reason.as_deref()),
        (
            CallState::NotRun,
            Some("not run: the operation this monitor names no longer exists")
        )
    );
    let follow_up = fx.operations().follow_up(&monitor).await.unwrap().unwrap();
    assert_eq!(
        follow_up.note.as_deref(),
        Some("the operation this monitor names no longer exists")
    );
}

#[tokio::test]
async fn a_muted_monitor_runs_nothing() {
    // Unmuted, each open ticket's alert would be written `not_run` here (a folder of this computer).
    let fx = ops_fixture_with_follow_ups(5).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::Default,
            },
        )
        .await
        .unwrap();
    fx.monitors().mute(&monitor, None).await.unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert!(fx.calls_of(&monitor).await.is_empty());
}

#[tokio::test]
async fn the_engine_s_first_pass_asks_the_operation_of_each_alert_it_opens() {
    // The service is given its follow-ups before it starts, as the daemon gives them: the
    // first pass, which evaluates every monitor at once, opens no alert its operation misses.
    let fx = ops_fixture_with_follow_ups(3).await; // worktree agents, no sandbox
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    let engine = fx.monitors().start(CancellationToken::new());
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    engine.shutdown().await;
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|c| c.state == CallState::NotRun));
}

#[tokio::test]
async fn a_follow_up_s_runs_of_the_day_are_counted_on_the_monitors_clock() {
    // The monitors' clock runs 25 hours behind the real time: the day is theirs.
    let fx = ops_fixture_with_follow_ups(1).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // A run 2 hours before the monitors' now is of their day; one 25 hours before is not.
    fx.insert_automatic_call_of(&monitor, CallState::Failed, 2)
        .await;
    fx.insert_automatic_call_of(&monitor, CallState::Failed, 25)
        .await;
    let one = fx.operations().follow_up(&monitor).await.unwrap().unwrap();
    assert_eq!(one.runs_last_day, 1);
    let listed = fx.operations().follow_ups().await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|f| (f.monitor_id.as_str(), f.runs_last_day))
            .collect::<Vec<_>>(),
        [(monitor.as_str(), 1)]
    );
}

#[tokio::test]
async fn a_held_program_is_not_run_with_its_hold_s_own_words() {
    let fx = ops_fixture_with_follow_ups_and_programs(3).await; // T1, T3 open
    fx.programs()
        .set_hold(
            AgentProgram::ClaudeCode,
            HoldReason::Limit,
            Some(Utc::now() + TimeDelta::hours(1)),
            None,
        )
        .await
        .unwrap();
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert!(calls.iter().all(|c| c.state == CallState::NotRun
        && c.reason.as_deref()
            == Some("not run: Claude Code's usage limit is reached, so its agents wait. Settings, Agent defaults, says when Claude Code is tried again, and has Try again.")));
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_plan_limit_holds_an_automatic_run() {
    let fx = ops_fixture_with_follow_ups(3).await; // T1, T3 open
    fx.set_defaults(|d| d.limits.hold_on_plan_limit = true)
        .await;
    fx.state
        .store
        .save_plan_window(&PlanWindow {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            status: PlanStatus::Rejected,
            utilization: None,
            resets_at: Some(Utc::now() + TimeDelta::hours(1)),
            seen_at: Utc::now(),
        })
        .await
        .unwrap();
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert!(calls.iter().all(|c| {
        c.reason.as_deref()
            == Some(
                "not run: this daemon's limits hold new agents now: Claude Code's plan limit is reached"
            )
    }));
    assert!(fx
        .state
        .intents
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn the_disk_of_the_operation_s_repository_holds_an_automatic_run() {
    let fx = ops_fixture_with_follow_ups(3).await; // T1, T3 open
    fx.set_defaults(|d| d.limits.disk_min_free_gb = Some(10))
        .await;
    // Every disk has room but the repository's.
    fx.probe.set_disks(Some(disk(500)));
    fx.probe.set_disk(&fx.repo.path, Some(disk(1)));
    fx.limits.sample_now().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            repository: Some(fx.repo.id),
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert!(calls.iter().all(|c| c.reason.as_deref()
        == Some("not run: this daemon's limits hold new agents now: the free disk space of this repository's folder is under the limit")));
}

#[tokio::test]
async fn an_operation_that_no_longer_applies_to_its_edited_monitor_is_not_run() {
    let fx = ops_fixture_with_follow_ups(6).await; // T1, T3, T5 open
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // Made a count monitor alerting at 3: the edit evaluates it at once, and its alert opens.
    fx.monitors()
        .update(&monitor, ticket_monitor(MonitorKind::Count))
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: the operation no longer applies to what this monitor watches")
    );
}

#[tokio::test]
async fn an_automatic_run_whose_placeholder_an_override_took_away_is_not_run() {
    let fx = ops_fixture_with_follow_ups_sandboxed(3).await; // T1, T3 open
    fx.assignee_override(true).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "Triage {row.assignee}: {row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // Taken away after the follow-up was set: each run checks it again.
    fx.assignee_override(false).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    let reason = "not run: the prompt names {row.assignee}, which is not a built-in member or a \
                  field of what the operation applies to";
    assert!(
        calls
            .iter()
            .all(|c| c.state == CallState::NotRun && c.reason.as_deref() == Some(reason)),
        "{calls:?}"
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx.harness.requests().is_empty());
}

#[tokio::test]
async fn an_automatic_run_over_a_shape_reads_a_role_its_record_leaves_unfilled_as_empty() {
    // C1 and C2 open. The override gives the shape `ticket` the role `assignee` (the tickets'
    // `body`); `desk`'s cases, of that shape too, give it no field, and name no repository.
    let fx = ops_fixture_with_follow_ups_sandboxed(3).await;
    fx.assignee_override(true).await;
    let monitor = fx.each_monitor_on_desk_cases().await;
    let op = NewPromptOperation {
        repository: Some(fx.repo.id),
        ..shape_row_op("Triage", "Triage {row.assignee}: {row.title}")
    };
    follow_up(&fx, &monitor, op).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert!(
        calls.iter().all(|c| c.state == CallState::Started),
        "{calls:?}"
    );
    let mut prompts: Vec<String> = wait_for_requests(&fx.harness, 2)
        .await
        .into_iter()
        .map(|r| r.prompt)
        .collect();
    prompts.sort();
    assert!(
        prompts[0].starts_with("Triage : Case 1") && prompts[1].starts_with("Triage : Case 2"),
        "{prompts:?}"
    );
}

#[tokio::test]
async fn an_automatic_run_over_a_shape_whose_role_no_resource_gives_any_more_is_not_run() {
    // C1 and C2 open. The override gave the shape `ticket` the role `assignee` when the follow-up
    // was set, then is taken away: no resource of the shape gives it a field now.
    let fx = ops_fixture_with_follow_ups_sandboxed(3).await;
    fx.assignee_override(true).await;
    let monitor = fx.each_monitor_on_desk_cases().await;
    let op = NewPromptOperation {
        repository: Some(fx.repo.id),
        ..shape_row_op("Triage", "Triage {row.assignee}: {row.title}")
    };
    follow_up(&fx, &monitor, op).await;
    fx.assignee_override(false).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    let reason = "not run: the prompt names {row.assignee}, which is not a built-in member or a \
                  field of what the operation applies to";
    assert!(
        calls
            .iter()
            .all(|c| c.state == CallState::NotRun && c.reason.as_deref() == Some(reason)),
        "{calls:?}"
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx.harness.requests().is_empty());
}

#[tokio::test]
async fn an_unreadable_intent_of_an_automatic_run_counts_as_polishing() {
    // T1 open. The intent of an automatic run, still in its first pass (its program's starts are
    // held, so no pass writes it), then made unreadable; two more automatic runs still starting.
    let (_dir, fx, raw) = follow_ups_on_a_file(2).await;
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    let intent = fx
        .state
        .intents
        .create(CreateIntentRequest {
            repo_id: Some(fx.repo.id),
            kind: None,
            seed: SeedInput::Text("Made-up seed".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        })
        .await
        .unwrap();
    fx.insert_automatic_call_with_intent(intent.id).await;
    sqlx::query("UPDATE intents SET phase_json = '{\"kind\":\"marker_7c1d\"}' WHERE id = ?")
        .bind(intent.id.to_string())
        .execute(&raw)
        .await
        .unwrap();
    fx.insert_automatic_calls(2, OperationOutcome::Intent, CallState::Starting, 0)
        .await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: 3 intents made by automatic runs are already being polished on this daemon, the most it polishes at once")
    );
    drop(held);
}

#[tokio::test]
async fn an_alert_runs_its_operation_once_whatever_follows() {
    let fx = ops_fixture_with_follow_ups_sandboxed(5).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id.clone(),
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // T1, T3, T5 open: three alerts.
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_calls(&fx, &monitor, 3, CallState::Started).await;
    // Each turn's task has reached the harness.
    wait_for_requests(&fx.harness, 3).await;
    for c in &calls {
        let agent = fx
            .state
            .store
            .get_agent(c.agent_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (agent.isolation, agent.sandbox.map(|s| s.provider)),
            (Isolation::Worktree, Some(SandboxKind::StrandsBox))
        );
    }
    let first_alert = fx.alert_of(&monitor, "T3").await;
    // Nothing changed.
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    fx.monitors().mute_alert(first_alert, None).await.unwrap();
    fx.monitors().unmute_alert(first_alert).await.unwrap();
    fx.restart_monitors().await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert_eq!(fx.calls_of(&monitor).await.len(), 3);
    assert_eq!(fx.harness.requests().len(), 3);
    let call = fx
        .calls_of(&monitor)
        .await
        .into_iter()
        .find(|c| matches!(c.started_by, CallStarter::Alert { alert_id, .. } if alert_id == first_alert))
        .unwrap();
    assert_eq!(call.records[0].id, "T3");
}

#[tokio::test]
async fn an_alert_whose_call_was_purged_does_not_run_again() {
    // T1 and T3 open; a memory floor holds every start, so each alert's call is not run.
    let fx = ops_fixture_with_follow_ups_sandboxed(3).await;
    fx.set_defaults(|d| d.limits.memory_min_free_gb = Some(4))
        .await;
    fx.probe.set_memory(Some(gib(1, 32)));
    fx.limits.sample_now().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    wait_until_settled(&fx, &monitor, 2).await;
    // The calls are purged while their alerts stay open, and nothing holds a run any more.
    let before = Utc::now() + TimeDelta::days(31);
    assert_eq!(
        fx.state.store.purge_operation_calls(before).await.unwrap(),
        2
    );
    fx.probe.set_memory(Some(gib(16, 32)));
    fx.limits.sample_now().await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    // An alert runs its operation when it opens, and these opened before.
    assert!(fx.calls_of(&monitor).await.is_empty());
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_storm_of_intents_polishes_at_most_three_at_once() {
    // The subscriber is set before anything logs.
    let logs = logs();
    // 60 open tickets of 120; the `intent` outcome. The polish program's starts are held through
    // the evaluation, so no intent made leaves its first pass before every alert is decided.
    let fx = ops_fixture_with_follow_ups(120).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "Prompt-5e5e {row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    drop(held);
    let calls = wait_until_settled(&fx, &monitor, 60).await;
    let started: Vec<_> = calls
        .iter()
        .filter(|c| c.state == CallState::Started)
        .collect();
    let refused: Vec<_> = calls
        .iter()
        .filter(|c| c.state == CallState::NotRun)
        .collect();
    assert_eq!((started.len(), refused.len()), (3, 57));
    assert!(refused.iter().all(|c| c.reason.as_deref() == Some("not run: 3 intents made by automatic runs are already being polished on this daemon, the most it polishes at once")));
    let seed = fx
        .state
        .intents
        .get(started[0].intent_id.unwrap())
        .await
        .unwrap()
        .seed
        .text;
    // What must stay out of the log was there.
    assert!(seed.starts_with("Prompt-5e5e Ticket "));
    let text = logs.text();
    assert!(
        text.contains("a monitor's operation started")
            && text.contains("a monitor's operation was not run")
    );
    assert!(
        !text.contains("Prompt-5e5e") && !text.contains("Ticket 1"),
        "the log holds no prompt or title"
    );
}

#[tokio::test]
async fn three_intents_being_polished_hold_a_fourth() {
    // T1, T3 and T5 open. The polish program's starts are held, so each intent made stays in
    // its first pass and each call is `started`, none `starting`, when T2 opens.
    let fx = ops_fixture_with_follow_ups(6).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    for call in wait_until_calls(&fx, &monitor, 3, CallState::Started).await {
        let intent = fx.state.intents.get(call.intent_id.unwrap()).await.unwrap();
        assert!(matches!(intent.phase, Phase::Polishing { .. }));
    }
    fx.open_tickets(&["T2"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 4).await;
    assert_eq!(calls[0].records[0].id, "T2");
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: 3 intents made by automatic runs are already being polished on this daemon, the most it polishes at once")
    );
    drop(held);
}

#[tokio::test]
async fn at_most_three_automatic_chat_runs_at_once_with_no_queue_limit() {
    // Five open.
    let fx = ops_fixture_with_follow_ups_sandboxed(10).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // The runs wait, `starting`.
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = fx.calls_of(&monitor).await;
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.state == CallState::Starting)
            .count(),
        3
    );
    let waiting: Vec<_> = calls
        .iter()
        .filter(|c| c.state == CallState::Waiting)
        .collect();
    assert_eq!(waiting.len(), 2);
    assert!(waiting
        .iter()
        .all(|c| c.reason.as_deref() == Some(WAITS_AT_ONCE)));
    drop(held);
    assert_eq!(
        wait_until_calls(&fx, &monitor, 3, CallState::Started)
            .await
            .len(),
        3
    );
}

#[tokio::test]
async fn three_started_automatic_chat_runs_hold_a_fourth() {
    // T1, T3 and T5 open. Each run's turn stays in flight through the test, so each call is
    // `started`, none `starting`, when T2 opens.
    let fx = ops_fixture_with_follow_ups_sandboxed(6).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    wait_until_calls(&fx, &monitor, 3, CallState::Started).await;
    fx.open_tickets(&["T2"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 4).await;
    assert_eq!(calls[0].records[0].id, "T2");
    assert_eq!(
        (calls[0].state, calls[0].reason.as_deref()),
        (CallState::Waiting, Some(WAITS_AT_ONCE))
    );
}

#[tokio::test]
async fn the_limit_on_agents_working_at_once_holds_automatic_runs() {
    let fx = ops_fixture_with_follow_ups_sandboxed(10).await;
    fx.set_defaults(|d| d.queue_limit = Some(2)).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    drop(held);
    let calls = wait_until_settled(&fx, &monitor, 5).await;
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.state == CallState::Started)
            .count(),
        2
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.state == CallState::Waiting
                && c.reason.as_deref()
                    == Some(
                        "waits for a free slot: this daemon already has 2 agents working, its \
                         limit on agents working at once"
                    ))
            .count(),
        3
    );
    // Nothing queued, nothing retried before the monitors' next minute.
    assert_eq!(fx.queue_len().await, 0);
}

#[tokio::test]
async fn the_ceiling_counts_every_automatic_run_of_the_day() {
    let fx = ops_fixture_with_follow_ups(10).await;
    // A failed run counts; a run not run does not.
    fx.insert_automatic_calls(49, OperationOutcome::Intent, CallState::Failed, 1)
        .await;
    fx.insert_automatic_calls(20, OperationOutcome::Intent, CallState::NotRun, 1)
        .await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 5).await;
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.state == CallState::Started)
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.reason.as_deref()
                == Some(
                    "not run: this daemon already started 50 automatic runs in the last 24 hours, the most it starts"
                ))
            .count(),
        4
    );
}

#[tokio::test]
async fn the_run_cap_counts_the_last_24_hours_of_this_monitor() {
    // T1, T3 open.
    let fx = ops_fixture_with_follow_ups(3).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::Limit(1),
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.state == CallState::NotRun)
            .map(|c| c.reason.clone().unwrap())
            .collect::<Vec<_>>(),
        ["not run: this monitor's operation reached its run cap of 1 in the last 24 hours"]
    );
    // Up to the real time: the data is still fresh.
    fx.clock.advance(TimeDelta::hours(25));
    fx.open_tickets(&["T2"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert_eq!(
        wait_until_settled(&fx, &monitor, 3)
            .await
            .iter()
            .filter(|c| c.state == CallState::Started)
            .count(),
        2
    );
}

#[tokio::test]
async fn a_record_that_ran_within_the_day_is_not_run_again() {
    // T1 open.
    let fx = ops_fixture_with_follow_ups(2).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::Limit(2),
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    wait_until_settled(&fx, &monitor, 1).await;
    // The alert recovers.
    fx.close_tickets(&["T1"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    // A new alert for the same record.
    fx.open_tickets(&["T1"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    // Newest first.
    assert_eq!(
        calls[0].reason.as_deref(),
        Some("not run: this record already had an automatic run of this operation in the last 24 hours")
    );
    // The skip used none of the cap of 2.
    fx.open_tickets(&["T2"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert_eq!(
        wait_until_settled(&fx, &monitor, 3).await[0].state,
        CallState::Started
    );
}

#[tokio::test]
async fn a_started_automatic_chat_run_spaces_the_next() {
    // T1 open.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    // A memory floor spaces starts.
    fx.set_defaults(|d| d.limits.memory_min_free_gb = Some(4))
        .await;
    fx.probe.set_memory(Some(gib(16, 32)));
    fx.limits.sample_now().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert_eq!(
        wait_until_calls(&fx, &monitor, 1, CallState::Started)
            .await
            .len(),
        1
    );
    // Within the minute: the limits' clock is fixed.
    fx.open_tickets(&["T2"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    assert_eq!(
        wait_until_settled(&fx, &monitor, 2).await[0]
            .reason
            .as_deref(),
        Some(
            "not run: this daemon's limits hold new agents now: an agent started less than a minute ago"
        )
    );
}

#[tokio::test]
async fn a_burst_of_alerts_with_spacing_on_starts_one_chat_run() {
    // T1, T3, T5 open.
    let fx = ops_fixture_with_follow_ups_sandboxed(6).await;
    // A memory floor spaces starts.
    fx.set_defaults(|d| d.limits.memory_min_free_gb = Some(4))
        .await;
    fx.probe.set_memory(Some(gib(16, 32)));
    fx.limits.sample_now().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    // The claimed run stays `starting`.
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = fx.calls_of(&monitor).await;
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.state == CallState::Starting)
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.reason.as_deref()
                == Some(
                    "not run: this daemon's limits hold new agents now: another automatic run is still starting its agent"
                ))
            .count(),
        2
    );
    drop(held);
    assert_eq!(
        wait_until_calls(&fx, &monitor, 1, CallState::Started)
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn a_sandboxed_folder_agent_is_not_an_automatic_run_s_place() {
    // The repository is decided in the run: with T1 naming none, the newest agent's, a repository
    // without source control, whose new agents are folder agents in Strands Box. A record never
    // names such a repository, so the newest agent's is the only way to reach one.
    let fx = ops_fixture_with_follow_ups_sandboxed(1).await;
    fx.without_repository(&["T1"]).await;
    let plain = fx.add_plain_repo("notes").await;
    fx.agent_in(plain.id).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls[0].reason.as_deref(), Some("not run: an automatic run starts an agent only in a container, or in a sandbox as a worktree agent; this daemon's new agents of this repository work in a folder of this computer"));
    // Only the one the test made.
    assert_eq!(fx.state.store.list_agents(true).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_count_monitor_hands_its_matching_records_as_a_dataset() {
    let fx = ops_fixture_with_follow_ups_sandboxed(5).await;
    // Alerts at 3.
    let monitor = fx.count_monitor_on_open_tickets().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "Sort {count} tickets."))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::Default,
            },
        )
        .await
        .unwrap();
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let call = &wait_until_calls(&fx, &monitor, 1, CallState::Started).await[0];
    assert_eq!(call.record_count, 3);
    let sent = &wait_for_requests(&fx.harness, 1).await[0].prompt;
    assert!(sent.starts_with("Sort 3 tickets."));
    // A sandboxed agent is given them in the message.
    assert!(sent.contains("BEGIN RECORDS FROM Tickets"));
}

/// The reason of a run held by the disk of its repository's folder.
const REPO_DISK_HELD: &str = "not run: this daemon's limits hold new agents now: the free disk \
                              space of this repository's folder is under the limit";

#[tokio::test]
async fn the_disk_of_the_run_s_repository_holds_an_automatic_chat_run() {
    // T1 open, naming the fixture's repository. The operation names none, so the repository and
    // its disk are known only in the run.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    repository_disk_low(&fx).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    follow_up(&fx, &monitor, row_op("Triage", "{row.title}")).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls[0].reason.as_deref(), Some(REPO_DISK_HELD));
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_disk_of_the_run_s_repository_holds_an_automatic_intent_run() {
    // T1 open, naming the fixture's repository; the operation names none.
    let fx = ops_fixture_with_follow_ups(2).await;
    repository_disk_low(&fx).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = NewPromptOperation {
        outcome: OperationOutcome::Intent,
        ..row_op("Triage", "{row.title}")
    };
    follow_up(&fx, &monitor, op).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls[0].reason.as_deref(), Some(REPO_DISK_HELD));
    assert!(fx
        .state
        .intents
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_count_call_refused_in_the_run_names_its_records() {
    // T1, T3, T5 open: the count monitor alerts at 3, and the run is held by the disk of the
    // repository its records name.
    let fx = ops_fixture_with_follow_ups_sandboxed(5).await;
    repository_disk_low(&fx).await;
    let monitor = fx.count_monitor_on_open_tickets().await;
    follow_up(&fx, &monitor, dataset_op("Sweep", "Sort {count} tickets.")).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let call = &wait_until_settled(&fx, &monitor, 1).await[0];
    assert_eq!(call.reason.as_deref(), Some(REPO_DISK_HELD));
    let mut named: Vec<&str> = call.records.iter().map(|r| r.id.as_str()).collect();
    named.sort_unstable();
    assert_eq!((call.record_count, named), (3, vec!["T1", "T3", "T5"]));
}

#[tokio::test]
async fn a_refused_sign_in_holds_an_automatic_chat_run() {
    // T1 open. The sign-in is resolved only in the run, by its program's checks.
    let fx = ops_fixture_with_follow_ups_sandboxed_refused(2).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    follow_up(&fx, &monitor, row_op("Triage", "{row.title}")).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        calls[0].reason.as_deref(),
        Some(format!("not run: {REFUSED_ENV}").as_str())
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_automatic_intent_run_whose_polish_program_is_not_installed_is_not_run() {
    // T1 open. This daemon's default program, which polishes an intent, is not installed: the
    // program service looks only in the test's own folder, and its `claude` stand-in is taken out.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    fx.uninstall_claude();
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = NewPromptOperation {
        outcome: OperationOutcome::Intent,
        ..row_op("Triage", "{row.title}")
    };
    follow_up(&fx, &monitor, op).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(
        calls[0].reason.as_deref(),
        Some(
            "not run: Claude Code is not installed on this runtime: no claude where the daemon \
             looks for it. Install it in Settings, Agent defaults, then Check again there."
        )
    );
    assert!(fx
        .state
        .intents
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_automatic_intent_run_under_a_program_that_cannot_polish_is_not_run() {
    // T1, T3 open. agy is this daemon's default program, which would run the polish passes.
    let fx = ops_fixture_with_follow_ups(4).await;
    fx.set_defaults(|d| d.program = AgentProgram::Agy).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let op = NewPromptOperation {
        outcome: OperationOutcome::Intent,
        ..row_op("Plan", "{row.title}")
    };
    follow_up(&fx, &monitor, op).await;
    let sentence = "agy is not yet shown to keep its reads inside the repository's folder, so \
                    polish passes do not run under it. They run under this runtime's default \
                    program: choose Claude Code in Settings, Agent defaults, to polish.";
    let read = || async {
        fx.operations()
            .follow_up(&monitor)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("no follow-up"))
    };
    assert_eq!(read().await.note.as_deref(), Some(sentence));
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    let reason = format!("not run: {sentence}");
    assert!(
        calls
            .iter()
            .all(|c| c.state == CallState::NotRun && c.reason.as_deref() == Some(reason.as_str())),
        "{calls:?}"
    );
    assert!(fx
        .state
        .intents
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
    // No polish pass ran, and, refused before the claim, nothing counts toward the run cap.
    assert!(fx.harness.structured_calls().is_empty());
    assert_eq!(read().await.runs_last_day, 0);
    // Refused before the claim, no call was ever written `starting`: a claim publishes its call
    // so, as the refusal publishes each call `not_run`. No event of the test may be dropped.
    let ids: Vec<OperationCallId> = calls.iter().map(|c| c.id).collect();
    let published = |state: CallState| {
        let events = fx.published_all();
        ids.iter()
            .filter(|id| {
                events.iter().any(|e| {
                    matches!(&e.kind, EventKind::OperationCallUpdated(c)
                        if c.id == **id && c.state == state)
                })
            })
            .count()
    };
    let began = Instant::now();
    while published(CallState::NotRun) < ids.len() {
        assert!(
            began.elapsed() < WAIT,
            "the calls were not published not_run within {WAIT:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(published(CallState::Starting), 0, "a call was claimed");
}

/// Operation `new` made `monitor`'s, with no run cap.
async fn follow_up(fx: &operations_support::OpsFx, monitor: &str, new: NewPromptOperation) {
    let op = fx
        .operations()
        .create(new)
        .await
        .unwrap_or_else(|e| panic!("the operation was not made: {e}"));
    fx.operations()
        .set_follow_up(
            monitor,
            OnAlert {
                operation_id: op.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the follow-up was not set: {e}"));
}

/// A floor of 10 GiB of free disk space, which only the fixture's repository's folder is under.
async fn repository_disk_low(fx: &operations_support::OpsFx) {
    fx.set_defaults(|d| d.limits.disk_min_free_gb = Some(10))
        .await;
    fx.probe.set_disks(Some(disk(500)));
    fx.probe.set_disk(&fx.repo.path, Some(disk(1)));
    fx.limits.sample_now().await;
}

fn disk(free_gib: u64) -> DiskReading {
    DiskReading {
        available_bytes: free_gib * GIB,
        total_bytes: 1000 * GIB,
    }
}

/// The follow-ups fixture over a store in a file, and a second pool on that file.
async fn follow_ups_on_a_file(
    n: usize,
) -> (tempfile::TempDir, operations_support::OpsFx, SqlitePool) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db)
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap_or_else(|e| panic!("the second pool did not open: {e}"));
    (dir, ops_fixture_with_follow_ups_on(store, n).await, raw)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alert_waits_for_the_automatic_starts_lock() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap: CapSetting::NoLimit,
            },
        )
        .await
        .unwrap();
    let starts = fx.gate().starts().mutex();
    let held = starts.lock().await;
    let monitors = fx.monitors();
    let evaluated = monitor.clone();
    let pass = tokio::spawn(async move { monitors.evaluate_one(&evaluated).await });
    // The store answers from its own thread: yields alone would not give the pass time to
    // write, so it is given half a second as well.
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        fx.calls_of(&monitor).await.is_empty(),
        "a call was written with the lock held"
    );
    drop(held);
    tokio::time::timeout(WAIT, pass)
        .await
        .unwrap_or_else(|_| panic!("the pass ended once the lock was free"))
        .unwrap_or_else(|e| panic!("the pass ran: {e}"))
        .unwrap_or_else(|e| panic!("the pass evaluated: {e}"));
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls.len(), 1);
}

/// `n` automatic chat calls of the made-up monitor "busy", `starting`: each holds a slot.
async fn busy(fx: &operations_support::OpsFx, n: usize) {
    for _ in 0..n {
        fx.insert_automatic_call_of("busy", CallState::Starting, 0)
            .await;
    }
}

/// One of the "busy" calls ends `failed`: its slot is free.
async fn free_one(fx: &operations_support::OpsFx) {
    let mut call = fx
        .calls_of("busy")
        .await
        .into_iter()
        .find(|c| c.state == CallState::Starting)
        .unwrap_or_else(|| panic!("a busy call"));
    call.state = CallState::Failed;
    call.reason = Some("a made-up end".into());
    fx.state
        .store
        .update_call(&call)
        .await
        .unwrap_or_else(|e| panic!("the call was not written: {e}"));
}

/// An `each` monitor over the open tickets, running a row operation with no cap.
async fn triage_on_each(fx: &operations_support::OpsFx) -> String {
    triage_on_each_capped(fx, CapSetting::NoLimit).await
}

/// An `each` monitor over the open tickets, running a row operation with
/// the run cap `run_cap`.
async fn triage_on_each_capped(fx: &operations_support::OpsFx, run_cap: CapSetting) -> String {
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("the operation was not made: {e:?}"));
    fx.operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: row.id,
                run_cap,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the follow-up was not set: {e:?}"));
    monitor
}

/// T1's alert opened with the slot full: its call waits.
async fn waiting_on_t1(fx: &operations_support::OpsFx) -> (String, OperationCallId) {
    busy(fx, 3).await;
    let monitor = triage_on_each(fx).await;
    fx.monitors()
        .evaluate_one(&monitor)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not evaluated: {e:?}"));
    let calls = wait_until_settled(fx, &monitor, 1).await;
    assert_eq!(
        (calls[0].state, calls[0].reason.as_deref()),
        (CallState::Waiting, Some(WAITS_AT_ONCE))
    );
    (monitor, calls[0].id)
}

#[tokio::test]
async fn a_call_refused_by_the_slot_waits() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, _) = waiting_on_t1(&fx).await;
    let day_ago = fx.monitors_now() - TimeDelta::hours(24);
    let store = &fx.state.store;
    assert_eq!(
        store
            .automatic_runs_since(Some(&monitor), day_ago)
            .await
            .unwrap(),
        0,
        "not in the run cap"
    );
    assert_eq!(
        store.automatic_runs_since(None, day_ago).await.unwrap(),
        3,
        "not in the day's 50"
    );
    assert_eq!(
        store
            .automatic_in_flight(day_ago)
            .await
            .unwrap()
            .starting_chat,
        3,
        "not in the slot"
    );
    assert!(fx.gate().alert_waiting().await.unwrap());
}

#[tokio::test]
async fn a_waiting_call_starts_at_the_next_minute_with_a_free_slot() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    // Still full: the minute leaves it waiting.
    fx.monitors().minute().await.unwrap();
    assert_eq!(fx.calls_of(&monitor).await[0].state, CallState::Waiting);
    free_one(&fx).await;
    fx.monitors().minute().await.unwrap();
    let started = wait_until_calls(&fx, &monitor, 1, CallState::Started).await;
    assert_eq!(started[0].id, waiting, "the same row");
    assert!(started[0].agent_id.is_some(), "its agent was made");
    assert_eq!(fx.calls_of(&monitor).await.len(), 1);
    assert!(!fx.gate().alert_waiting().await.unwrap());
}

#[tokio::test]
async fn a_waiting_call_ends_when_its_alert_recovers_or_is_muted() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    fx.close_tickets(&["T1"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    fx.monitors().minute().await.unwrap();
    let call = fx.calls_of(&monitor).await;
    assert_eq!(
        (call[0].id, call[0].state, call[0].reason.as_deref()),
        (waiting, CallState::NotRun, Some(ALERT_ENDED))
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());

    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    fx.monitors().mute(&monitor, None).await.unwrap();
    fx.monitors().minute().await.unwrap();
    let call = fx.calls_of(&monitor).await;
    assert_eq!(
        (call[0].id, call[0].state, call[0].reason.as_deref()),
        (waiting, CallState::NotRun, Some(ALERT_ENDED))
    );
}

#[tokio::test]
async fn a_waiting_call_ends_after_its_window() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    fx.clock
        .advance(TimeDelta::hours(24) + TimeDelta::minutes(1));
    fx.monitors().minute().await.unwrap();
    let call = fx.calls_of(&monitor).await;
    assert_eq!(
        (call[0].id, call[0].state, call[0].reason.as_deref()),
        (
            waiting,
            CallState::NotRun,
            Some("not run: no slot was free within 24 hours of the alert")
        )
    );
}

#[tokio::test]
async fn a_retry_runs_every_check_again() {
    let fx = ops_fixture_with_follow_ups_and_programs(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    fx.programs()
        .set_hold(
            AgentProgram::ClaudeCode,
            HoldReason::Failing,
            Some(Utc::now() + TimeDelta::hours(1)),
            None,
        )
        .await
        .unwrap();
    free_one(&fx).await;
    fx.monitors().minute().await.unwrap();
    let call = fx.calls_of(&monitor).await;
    assert_eq!((call[0].id, call[0].state), (waiting, CallState::NotRun));
    let reason = call[0].reason.clone().unwrap_or_default();
    assert!(
        reason.starts_with("not run: Claude Code's last two runs failed"),
        "the hold's own sentence: {reason}"
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn one_record_never_gets_two_calls() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    // T1's alert recovers and opens again before any minute ran.
    fx.close_tickets(&["T1"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    fx.open_tickets(&["T1"]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 2).await;
    assert_eq!(calls[1].id, waiting);
    assert_eq!(
        (calls[0].state, calls[0].reason.as_deref()),
        (
            CallState::NotRun,
            Some(
                "not run: this record already had an automatic run of this operation in the \
                 last 24 hours"
            )
        )
    );
}

#[tokio::test]
async fn a_call_that_waited_counts_from_when_it_started() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    let operation = fx.calls_of(&monitor).await[0].operation_id.clone();
    // It waits 23 hours, then starts.
    fx.clock.advance(TimeDelta::hours(23));
    free_one(&fx).await;
    fx.monitors().minute().await.unwrap();
    let started = wait_until_calls(&fx, &monitor, 1, CallState::Started).await;
    assert_eq!(started[0].id, waiting);
    // Two hours later it was written 25 hours ago, and started 2 hours ago: it counts.
    fx.clock.advance(TimeDelta::hours(2));
    let day_ago = fx.monitors_now() - TimeDelta::hours(24);
    let store = &fx.state.store;
    assert_eq!(
        store
            .automatic_runs_since(Some(&monitor), day_ago)
            .await
            .unwrap(),
        1,
        "in the monitor's run cap"
    );
    assert_eq!(
        store.automatic_runs_since(None, day_ago).await.unwrap(),
        1,
        "in the day's 50"
    );
    let t1 = helmsmith_protocol::plugin::RecordRef {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
        id: "T1".into(),
    };
    assert!(
        store
            .automatic_run_on_record(&operation, &t1, day_ago, None)
            .await
            .unwrap(),
        "its record's run of the day"
    );
}

#[tokio::test]
async fn a_waiting_call_whose_operation_changed_ends() {
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    let operation = fx.calls_of(&monitor).await[0].operation_id.clone();
    fx.operations()
        .update(&operation, row_op("Triage again", "{row.title}"))
        .await
        .unwrap();
    free_one(&fx).await;
    fx.monitors().minute().await.unwrap();
    let call = fx.calls_of(&monitor).await;
    assert_eq!(
        (call[0].id, call[0].state, call[0].reason.as_deref()),
        (
            waiting,
            CallState::NotRun,
            Some("not run: the operation changed while it waited")
        )
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn other_refusals_never_wait() {
    // The slot full, and the monitor's run cap reached as well: the call is
    // not run with the cap's sentence, never waiting on a slot it could not
    // use.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    busy(&fx, 3).await;
    let monitor = triage_on_each_capped(&fx, CapSetting::Limit(1)).await;
    fx.insert_automatic_call_of(&monitor, CallState::Failed, 1)
        .await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let call = wait_until_settled(&fx, &monitor, 2)
        .await
        .into_iter()
        .find(|c| c.state != CallState::Failed)
        .unwrap_or_else(|| panic!("the alert's call"));
    assert_eq!(
        (call.state, call.reason.as_deref()),
        (
            CallState::NotRun,
            Some("not run: this monitor's operation reached its run cap of 1 in the last 24 hours")
        )
    );
    assert!(!fx.gate().alert_waiting().await.unwrap());

    // The slot full, and the day's 50 reached: not run with the ceiling's
    // sentence.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    busy(&fx, 3).await;
    for _ in 0..47 {
        fx.insert_automatic_call_of("earlier", CallState::Failed, 1)
            .await;
    }
    let monitor = triage_on_each(&fx).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls[0].state, CallState::NotRun, "{:?}", calls[0].reason);
    let reason = calls[0].reason.clone().unwrap_or_default();
    assert!(reason.contains("50"), "the ceiling's sentence: {reason}");
    assert!(!fx.gate().alert_waiting().await.unwrap());

    // A call that waited and whose cap was reached meanwhile ends at the
    // next minute, the slot still full.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await; // T1 open
    let (monitor, waiting) = waiting_on_t1(&fx).await;
    for _ in 0..47 {
        fx.insert_automatic_call_of("earlier", CallState::Failed, 1)
            .await;
    }
    fx.monitors().minute().await.unwrap();
    let call = fx.calls_of(&monitor).await;
    assert_eq!((call[0].id, call[0].state), (waiting, CallState::NotRun));
    assert!(!fx.gate().alert_waiting().await.unwrap());
}

#[tokio::test]
async fn a_younger_waiting_call_whose_alert_recovered_ends_behind_a_full_slot() {
    let fx = ops_fixture_with_follow_ups_sandboxed(3).await; // T1, T3 open
    busy(&fx, 3).await;
    let monitor = triage_on_each(&fx).await;
    fx.monitors()
        .evaluate_one(&monitor)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not evaluated: {e:?}"));
    wait_until_calls(&fx, &monitor, 2, CallState::Waiting).await;
    // The walk's order: oldest first. The younger call's ticket closes.
    let waiting = fx.state.store.waiting_calls().await.unwrap();
    let (older, younger) = (waiting[0].clone(), waiting[1].clone());
    let ticket = younger.records[0].id.clone();
    fx.close_tickets(&[ticket.as_str()]).await;
    fx.monitors().evaluate_one(&monitor).await.unwrap();
    // The slot is still full: the older waits on, the younger ends.
    fx.monitors().minute().await.unwrap();
    let calls = fx.calls_of(&monitor).await;
    let state_of = |id| {
        calls
            .iter()
            .find(|c| c.id == id)
            .map(|c| (c.state, c.reason.clone()))
            .unwrap_or_else(|| panic!("the call {id}"))
    };
    assert_eq!(state_of(older.id).0, CallState::Waiting);
    assert_eq!(
        state_of(younger.id),
        (CallState::NotRun, Some(ALERT_ENDED.to_owned()))
    );
}
