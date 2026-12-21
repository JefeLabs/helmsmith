mod common;

use std::time::Duration;

use common::*;
use helmsmith_flows_service::engine::{StartReason, StepEvent};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_flows_service::runs::FlowRunError;
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_protocol::flow_run::{NeedsYouReason, RunState, StepState};
use serde_json::json;

#[tokio::test]
async fn the_run_s_lock_is_free_while_the_runner_works() {
    let w = RunWorld::new().await;
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    // `start a 1` is held, and an exit of its attempt is committed, and `report` returns, all the same.
    let reported = tokio::time::timeout(
        Duration::from_secs(10),
        w.runs
            .exits()
            .report(run_id, "a", 1, StepEvent::Exited(ok("made"))),
    )
    .await;
    assert!(
        matches!(reported, Ok(Ok(()))),
        "report waited on the runner"
    );
    // Its success is committed: its work's merge is owed, behind the start.
    let stored = w.store.stored_run(run_id).await.must().must();
    assert_eq!(
        stored
            .steps
            .iter()
            .find(|r| r.step_id == "a")
            .map(|r| (r.state, r.output_text.as_deref())),
        Some((StepState::Running, Some("made")))
    );
    assert_eq!(w.runner.calls(), ["start a 1"]);
    drop(held);
    within("the run's begin", begun).await.must().must();
}

/// `a` then `b`, one after the other.
fn two_agents() -> serde_json::Value {
    flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    )
}

/// After a drain of `run_id` that never finished: `a`'s exit starts `b`,
/// and Stop stops it, each within 10 seconds.
async fn the_next_caller_drains(w: &RunWorld, run_id: helmsmith_protocol::ids::FlowRunId) {
    tokio::time::timeout(
        Duration::from_secs(10),
        w.runs
            .exits()
            .report(run_id, "a", 1, StepEvent::Exited(ok("made"))),
    )
    .await
    .must()
    .must();
    tokio::time::timeout(Duration::from_secs(10), w.runs.stop(run_id))
        .await
        .must()
        .must();
    assert_eq!(w.runner.calls(), ["start a 1", "start b 1", "stop b 1"]);
}

#[tokio::test]
async fn a_drain_dropped_midway_leaves_the_outbox_to_the_next_caller() {
    let w = RunWorld::new().await;
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(two_agents());
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    // The drain is dropped while the runner works on `start a 1`.
    begun.abort();
    let ended = tokio::time::timeout(Duration::from_secs(10), begun)
        .await
        .must();
    assert!(ended.is_err_and(|e| e.is_cancelled()));
    drop(held);
    the_next_caller_drains(&w, run_id).await;
}

#[tokio::test]
async fn a_drain_that_panics_leaves_the_outbox_to_the_next_caller() {
    let w = RunWorld::new().await;
    w.runner.panic_on_start("a");
    let runs = w.runs.clone();
    let new = w.new_run(two_agents());
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    let ended = tokio::time::timeout(Duration::from_secs(10), begun)
        .await
        .must();
    assert!(ended.is_err_and(|e| e.is_panic()));
    let run_id = w.only_run_id().await;
    the_next_caller_drains(&w, run_id).await;
}

/// Asks for something of the run that takes its lock (a retry, which a run
/// that has not failed refuses), and fails unless it answers within 10
/// seconds.
async fn the_lock_is_free(w: &RunWorld, run_id: helmsmith_protocol::ids::FlowRunId) {
    let asked = tokio::time::timeout(Duration::from_secs(10), w.runs.retry(run_id, "a")).await;
    assert!(
        matches!(asked, Ok(Err(FlowRunError::WrongState(_)))),
        "the run's lock was held while the runner worked"
    );
}

#[tokio::test]
async fn the_run_s_lock_is_free_while_a_stop_is_delivered() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let held = w.runner.hold_stops();
    let runs = w.runs.clone();
    let stopping = tokio::spawn(async move { runs.stop(run.id).await });
    wait_until("stop a 1 reached the runner", || {
        w.runner.calls() == ["start a 1", "stop a 1"]
    })
    .await;
    the_lock_is_free(&w, run.id).await;
    drop(held);
    let stopped = tokio::time::timeout(Duration::from_secs(10), stopping)
        .await
        .must()
        .must()
        .must();
    assert_eq!(stopped.state, RunState::Stopped);
    assert!(w.store.owed_stops().await.must().is_empty());
}

#[tokio::test]
async fn the_run_s_lock_is_free_while_an_act_is_delivered() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let held = w.runner.hold_acts();
    let runs = w.runs.clone();
    let acting = tokio::spawn(async move { runs.step_done(run.id, "a").await });
    wait_until("act a 1 done reached the runner", || {
        w.runner.calls() == ["start a 1", "act a 1 done"]
    })
    .await;
    the_lock_is_free(&w, run.id).await;
    drop(held);
    tokio::time::timeout(Duration::from_secs(10), acting)
        .await
        .must()
        .must()
        .must();
    assert_eq!(w.runner.acted().len(), 1);
}

#[tokio::test]
async fn a_refusal_is_discarded_once_its_attempt_was_written_again() {
    let w = RunWorld::new().await;
    w.runner.refuse_start("a", "No room.");
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    // The attempt is still live, but its row is no longer as its start
    // wrote it.
    within(
        "the report",
        w.runs.exits().report(
            run_id,
            "a",
            1,
            StepEvent::NeedsYou {
                reason: NeedsYouReason::Agent,
                message: "Which table?".into(),
            },
        ),
    )
    .await
    .must();
    drop(held);
    tokio::time::timeout(Duration::from_secs(10), begun)
        .await
        .must()
        .must()
        .must();
    let run = w.runs.get(run_id, false).await.must();
    assert_eq!(
        (run.steps[1].state, run.steps[1].error_name.as_deref()),
        (StepState::NeedsYou, None)
    );
}

#[tokio::test]
async fn a_refusal_is_applied_only_while_its_attempt_is_unchanged() {
    let w = RunWorld::new().await;
    w.runner.refuse_start("b", "No room.");
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("t", "b")],
    ));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    let before = w.store.stored_run(run_id).await.must().must();
    within(
        "the exit's report",
        w.runs
            .exits()
            .report(run_id, "a", 1, StepEvent::Exited(ok("made"))),
    )
    .await
    .must();
    let after = w.store.stored_run(run_id).await.must().must();
    assert!(after.run.version > before.run.version);
    let b = |stored: &helmsmith_flows_service::rows::runs::StoredRun| {
        stored.steps.iter().find(|r| r.step_id == "b").cloned()
    };
    assert_eq!(b(&after), b(&before));
    drop(held);
    within("the run's begin", begun).await.must().must();
    let run = w.runs.get(run_id, false).await.must();
    let b = &run.steps[2];
    assert_eq!(
        (b.state, b.error_name.as_deref(), b.error_message.as_deref()),
        (StepState::Failed, Some("StartRefused"), Some("No room."))
    );

    // The refused attempt itself exited before its start returned: the
    // refusal is discarded.
    let w = RunWorld::new().await;
    let (log, _capturing) = capture_log();
    w.runner.refuse_start("a", "No room.");
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    within(
        "the exit's report",
        w.runs
            .exits()
            .report(run_id, "a", 1, StepEvent::Exited(ok("made"))),
    )
    .await
    .must();
    drop(held);
    within("the run's begin", begun).await.must().must();
    let lines = floored(log.lines("start refusal discarded"));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("DEBUG"), "{lines:?}");
    assert!(
        lines[0].contains(&run_id.to_string())
            && lines[0].contains("step=a")
            && lines[0].contains("attempt=1"),
        "{lines:?}"
    );
    let run = w.runs.get(run_id, false).await.must();
    assert_eq!(
        (run.steps[1].state, run.steps[1].error_name.as_deref()),
        (StepState::Done, None)
    );
}

#[tokio::test]
async fn a_second_exit_of_one_attempt_is_dropped() {
    let w = RunWorld::new().await;
    let (log, _capturing) = capture_log();
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("first output")).await;
    let before = w.store.stored_run(run.id).await.must().must();
    w.exit(&run, "a", 1, ok("second output")).await;
    w.exit(&run, "a", 9, ok("ninth output")).await;
    assert_eq!(w.store.stored_run(run.id).await.must().must(), before);
    let lines = floored(log.lines("exit dropped"));
    assert_eq!(lines.len(), 2, "{lines:?}");
    for (line, attempt) in lines.iter().zip(["attempt=1", "attempt=9"]) {
        assert!(line.contains("DEBUG"), "{line}");
        assert!(
            line.contains(&run.id.to_string()) && line.contains("step=a") && line.contains(attempt),
            "{line}"
        );
        assert!(!line.contains("output"), "{line}");
    }
}

#[tokio::test]
async fn a_refused_start_is_a_start_refused_error() {
    let w = RunWorld::new().await;
    w.runner
        .refuse_start("a", "This runtime has no Claude Code.");
    let run = w
        .begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let a = &run.steps[1];
    assert_eq!(
        (a.state, a.error_name.as_deref(), a.error_message.as_deref()),
        (
            StepState::Failed,
            Some("StartRefused"),
            Some("This runtime has no Claude Code.")
        )
    );
    assert_eq!(
        (run.state, run.failure.as_deref()),
        (
            RunState::Failed,
            Some("a ended with StartRefused, and the flow has no path for it.")
        )
    );
}

#[tokio::test]
async fn a_panic_in_the_engine_fails_the_run_with_its_code() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.runs.panic_next_apply();
    w.exit(&run, "a", 1, ok("made")).await;
    let after = w.run(&run).await;
    assert_eq!(
        (after.state, after.failure.as_deref()),
        (
            RunState::Failed,
            Some("The run stopped on an error in Helmsmith: panic.")
        )
    );
    assert!(!after.nodes.as_ref().must().contains_key("a"));
    assert_eq!(w.runner.started().len(), 1);
    let stored = w.store.stored_run(run.id).await.must().must();
    w.exit(&run, "a", 1, ok("made")).await;
    assert_eq!(w.store.stored_run(run.id).await.must().must(), stored);
}

#[tokio::test]
async fn a_run_s_rows_and_its_view_agree() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b"), agent("c")],
            vec![seq("t", "a"), seq("a", "b"), error_edge("b", "c", &[])],
        ))
        .await;
    w.clock.advance(chrono::TimeDelta::seconds(5));
    w.exit(&run, "a", 1, ok("made again")).await;
    w.clock.advance(chrono::TimeDelta::seconds(5));
    w.exit(&run, "b", 1, err("Boom")).await;
    w.exit(&run, "c", 1, ok("checked")).await;
    let view = w.runs.get(run.id, false).await.must();
    let stored = w.store.stored_run(run.id).await.must().must();
    assert_eq!((view.state, view.executions), (RunState::Done, 4));
    assert_eq!(view.output, Some(json!("checked")));
    for step in &view.steps {
        let rows: Vec<_> = stored
            .steps
            .iter()
            .filter(|r| r.step_id == step.id)
            .collect();
        assert_eq!(step.attempts.len(), rows.len(), "{}", step.id);
        for (attempt, row) in step.attempts.iter().zip(&rows) {
            assert_eq!(
                (
                    attempt.attempt,
                    attempt.state,
                    attempt.started_at,
                    attempt.ended_at,
                    attempt.error_name.as_deref()
                ),
                (
                    row.attempt,
                    row.state,
                    row.started_at,
                    row.ended_at,
                    row.error_name.as_deref()
                ),
                "{}",
                step.id
            );
        }
    }
    assert_eq!(view.steps[1].output_preview.as_deref(), Some("made again"));
    assert_eq!(
        view.steps[2].attempts[0].error_name.as_deref(),
        Some("Boom")
    );
    assert_eq!(
        (view.steps[1].started_at, view.steps[1].ended_at),
        (
            Some(t("2026-12-29T10:00:00Z")),
            Some(t("2026-12-29T10:00:05Z"))
        )
    );
    assert_eq!(
        (view.steps[2].kind.as_str(), view.steps[0].kind.as_str()),
        ("agent", "trigger")
    );
}

#[tokio::test]
async fn a_held_step_shows_its_note_on_a_failed_run() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b"), agent("c"), agent("d")],
            vec![seq("t", "a"), seq("t", "b"), seq("b", "c"), seq("c", "d")],
        ))
        .await;
    w.exit(&run, "a", 1, err("Boom")).await;
    w.exit(&run, "b", 1, ok("from b")).await;
    let view = w.runs.get(run.id, false).await.must();
    assert_eq!(view.state, RunState::Failed);
    assert_eq!(
        (view.steps[3].state, view.steps[3].note.as_deref()),
        (
            StepState::Waiting,
            Some("Waiting: a failed, so nothing new starts until it is tried again.")
        )
    );
    assert_eq!(
        (view.steps[4].state, view.steps[4].note.as_deref()),
        (StepState::NotReached, None)
    );
}

#[tokio::test]
async fn the_engine_logs_no_output_and_no_input() {
    let w = RunWorld::new().await;
    let (log, _capturing) = capture_log();
    let value = flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    );
    let flow_text = serde_json::to_string(&value).must();
    let mut new = w.new_run(value);
    new.input = json!({"intent": {"title": "secret-ish text"}});
    new.trigger_output = "secret-ish text".into();
    let run = w.runs.begin_unchecked(new).await.must();
    w.exit(&run, "a", 1, ok("token-like value")).await;
    w.exit(&run, "a", 1, ok("token-like value")).await;
    w.runner.refuse_start("zz", "unused");
    w.exit(&run, "b", 1, err("Boom")).await;
    let lines = floored(log.lines(""));
    for line in &lines {
        for secret in [
            "secret-ish",
            "token-like",
            flow_text.as_str(),
            "\"kind\":\"agent\"",
        ] {
            assert!(!line.contains(secret), "a log line holds what it must not");
        }
    }
    assert!(matches!(w.runner.started()[0].3, StartReason::First));
}

#[tokio::test]
async fn a_stop_never_overtakes_the_start_it_ends() {
    let w = RunWorld::new().await;
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    let stopped = tokio::time::timeout(Duration::from_secs(10), w.runs.stop(run_id))
        .await
        .must()
        .must();
    assert_eq!(stopped.state, RunState::Stopped);
    let stored = w.store.stored_run(run_id).await.must().must();
    let a = stored.steps.iter().find(|r| r.step_id == "a").must();
    assert_eq!(
        (a.state, a.note.as_deref(), a.stop_owed),
        (StepState::Failed, Some("Stopped with the run."), true)
    );
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(w.runner.calls(), ["start a 1"]);
    drop(held);
    within("the run's begin", begun).await.must().must();
    assert_eq!(w.runner.calls(), ["start a 1", "stop a 1"]);
    assert!(w.store.owed_stops().await.must().is_empty());
}

#[tokio::test]
async fn a_refusal_after_stop_is_discarded() {
    let w = RunWorld::new().await;
    let (log, _capturing) = capture_log();
    w.runner.refuse_start("a", "No room.");
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    let run_id = w.only_run_id().await;
    within("the stop", w.runs.stop(run_id)).await.must();
    let after_stop = w.store.stored_run(run_id).await.must().must();
    drop(held);
    within("the run's begin", begun).await.must().must();
    let lines = floored(log.lines("start refusal discarded"));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("DEBUG")
            && lines[0].contains(&run_id.to_string())
            && lines[0].contains("step=a")
            && lines[0].contains("attempt=1"),
        "{lines:?}"
    );
    let stored = w.store.stored_run(run_id).await.must().must();
    let a = |s: &helmsmith_flows_service::rows::runs::StoredRun| {
        s.steps
            .iter()
            .find(|r| r.step_id == "a")
            .map(|r| (r.state, r.error_name.clone(), r.note.clone()))
    };
    assert_eq!(a(&stored), a(&after_stop));
    assert_eq!(w.runner.calls(), ["start a 1", "stop a 1"]);
}

#[tokio::test]
async fn every_change_publishes_one_flow_run_updated() {
    let w = RunWorld::new().await;
    let updates = |w: &RunWorld| -> Vec<helmsmith_protocol::flow_run::FlowRun> {
        carried(&w.bus)
            .into_iter()
            .filter_map(|kind| match kind {
                helmsmith_protocol::event::EventKind::FlowRunUpdated { run } => Some(*run),
                _ => None,
            })
            .collect()
    };
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    assert_eq!(updates(&w).len(), 1);
    // A success is two changes: its merge owed, then its work merged.
    w.exit(&run, "a", 1, ok("made")).await;
    assert_eq!(updates(&w).len(), 3);
    w.exit(&run, "b", 1, ok("checked")).await;
    let all = updates(&w);
    assert_eq!(all.len(), 5);
    assert_eq!(all[4].state, RunState::Done);
    assert!(all.iter().all(|r| r.nodes.is_none()));
    w.runs.get(run.id, true).await.must();
    w.runs.of_intent(w.intent).await.must();
    assert_eq!(updates(&w).len(), 5);
}

#[tokio::test]
async fn a_refused_start_routes_its_error_edge_under_a_deferred_merge() {
    let w = RunWorld::new().await;
    w.runner.deferred();
    w.runner.refuse_start("a", "a could not start.");
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("x"), agent("a"), agent("fix")],
            vec![
                seq("t", "x"),
                seq("x", "a"),
                error_edge("a", "fix", &["StartRefused"]),
            ],
        ))
        .await;
    w.exit(&run, "x", 1, ok("made")).await;
    within("fix's start", async {
        while !w.runner.started().iter().any(|s| s.0 == "fix") {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let read = w.run(&run).await;
    assert_eq!(read.steps[2].error_name.as_deref(), Some("StartRefused"));
}

#[tokio::test]
async fn an_immediate_retry_starts_under_a_deferred_merge() {
    let w = RunWorld::new().await;
    w.runner.deferred();
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}})),
                agent("b"),
            ],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    assert!(w.runner.started().iter().any(|s| s.0 == "a" && s.1 == 2));
    w.exit(&run, "a", 2, ok("made")).await;
    within("b's start", async {
        while !w.runner.started().iter().any(|s| s.0 == "b") {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(w.run(&run).await.steps[1].state, StepState::Done);
}

#[tokio::test]
async fn an_ended_run_leaves_no_lock_or_outbox_behind() {
    let w = RunWorld::new().await;
    for _ in 0..20 {
        let run = w
            .begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
            .await;
        w.exit(&run, "a", 1, ok("made")).await;
        assert_eq!(w.run(&run).await.state, RunState::Done);
    }
    assert_eq!(w.runs.held_runs(), (0, 0));

    // A stop under way keeps its run's entries until it returns.
    let run = w
        .begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let held = w.runner.hold_stops();
    let runs = w.runs.clone();
    let stopping = tokio::spawn(async move { runs.stop(run.id).await });
    wait_until("the stop's call", || {
        w.runner.calls().iter().any(|c| c.starts_with("stop a"))
    })
    .await;
    assert_ne!(w.runs.held_runs(), (0, 0));
    drop(held);
    within("the stop", stopping).await.must().must();
    assert_eq!(w.runs.held_runs(), (0, 0));

    // A failed run forgotten, then retried: new entries, and it goes on.
    let mut intent = w.store.get_intent(w.intent).await.must().must();
    intent.state = helmsmith_protocol::intent::IntentState::Sent;
    w.store.save_intent(&intent).await.must();
    let run = w
        .begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    assert_eq!(w.run(&run).await.state, RunState::Failed);
    assert_eq!(w.runs.held_runs(), (0, 0));
    within("the retry", w.runs.retry(run.id, "a")).await.must();
    assert!(w.runner.started().iter().any(|s| s.0 == "a" && s.1 == 2));
    w.exit(&run, "a", 2, ok("made")).await;
    assert_eq!(w.run(&run).await.state, RunState::Done);
    assert_eq!(w.runs.held_runs(), (0, 0));

    // A refused action on a forgotten run makes an entry; the next tick
    // forgets it.
    assert!(w.runs.stop(run.id).await.is_err());
    assert!(w.runs.retry(run.id, "a").await.is_err());
    assert_ne!(w.runs.held_runs(), (0, 0));
    within("the tick", w.runs.fire_due()).await;
    assert_eq!(w.runs.held_runs(), (0, 0));
}

#[tokio::test]
async fn a_drain_dropped_midway_is_delivered_by_the_next_tick() {
    let w = RunWorld::new().await;
    let held = w.runner.hold_starts();
    let runs = w.runs.clone();
    let new = w.new_run(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("t", "b")],
    ));
    let begun = tokio::spawn(async move { runs.begin_unchecked(new).await });
    wait_until("start a 1 reached the runner", || {
        w.runner.calls() == ["start a 1"]
    })
    .await;
    // The drain is dropped while the runner works on `start a 1`.
    begun.abort();
    let ended = tokio::time::timeout(Duration::from_secs(10), begun)
        .await
        .must();
    assert!(ended.is_err_and(|e| e.is_cancelled()));
    drop(held);
    // No other caller: the next tick delivers what was left.
    within("the tick", w.runs.fire_due()).await;
    assert_eq!(w.runner.calls(), ["start a 1", "start b 1"]);
}
