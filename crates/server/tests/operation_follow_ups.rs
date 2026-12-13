//! A monitor's operation, checked when one of its alerts opens: each check
//! that needs no slow work, made under the evaluation lock, and the call it
//! writes `not_run` with its reason. Over the fixture of
//! `common/operations.rs`, whose monitor service runs on a clock 25 hours
//! behind the real time and is evaluated by each test.

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use chrono::{TimeDelta, Utc};
use operations_support::{
    ops_fixture_with_follow_ups, ops_fixture_with_follow_ups_and_programs,
    ops_fixture_with_follow_ups_no_intents, ops_fixture_with_follow_ups_on,
    ops_fixture_with_follow_ups_sandboxed, records_call, row_op, ticket_monitor,
    wait_until_settled,
};
use smithagents_core::agent::AgentProgram;
use smithagents_core::intent::{CreateIntentRequest, IntentFilter, SeedInput};
use smithagents_core::limits::{DiskReading, MemoryReading, PlanStatus, PlanWindow, GIB};
use smithagents_core::monitor::MonitorKind;
use smithagents_core::program::HoldReason;
use smithagents_core::prompt_operation::{
    CallState, CapSetting, NewPromptOperation, OnAlert, OperationOutcome,
};
use smithagents_server::operations::CallAnswer;
use smithagents_server::programs::Use;
use smithagents_server::store::Store;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tokio_util::sync::CancellationToken;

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
        calls[0].reason.as_deref(),
        Some("not run: 3 automatic runs are already starting or working on this daemon, the most it runs at once")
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
        calls[0].reason.as_deref(),
        Some(
            "not run: this daemon already has 2 agents working, its limit on agents working at once"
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
