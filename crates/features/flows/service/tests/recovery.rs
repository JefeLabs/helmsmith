//! Runs taken up after a restart: a second `FlowRuns` over the same store
//! stands for the daemon started again, its fake runner told each attempt's
//! status first.

mod common;

use chrono::TimeDelta;
use common::*;
use helmsmith_flow_spec::StepKind;
use helmsmith_flows_service::engine::{AttemptStatus, StartReason, StepEvent};
use helmsmith_flows_service::rows::runs::{FlowRunRows, RunWrite};
use helmsmith_flows_service::runs::{FlowRunError, Recovered};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_kernel::store::Store;
use helmsmith_protocol::flow_run::{NeedsYouReason, RunState, StepState};
use helmsmith_protocol::ids::FlowRunId;
use serde_json::{json, Value};
use sqlx::Row;

fn one_agent() -> Value {
    flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")])
}

fn recovered(runs: u32, unreadable: u32, stops_sent: u32) -> Recovered {
    Recovered {
        runs,
        unreadable,
        stops_sent,
    }
}

#[tokio::test]
async fn a_step_the_runner_never_started_is_started_once() {
    let w = RunWorld::new().await;
    let run = w.begin(one_agent()).await;
    let after = w.restart();
    after.runner.set_status("a", 1, AttemptStatus::NotStarted);
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(1, 0, 0)
    );
    let started: Vec<(String, u32, String, StartReason)> = after.runner.started();
    assert_eq!(
        started,
        [(
            "a".to_owned(),
            1,
            "Do the thing.".to_owned(),
            StartReason::First
        )]
    );
    within("the recovery", after.runs.recover()).await.must();
    after.runner.set_status("a", 1, AttemptStatus::Running);
    assert_eq!(after.runner.started().len(), 1);
    assert_eq!(after.run(&run).await.executions, 2);
}

#[tokio::test]
async fn a_running_step_is_left_to_run_and_its_exit_still_counts() {
    let w = RunWorld::new().await;
    let run = w.begin(one_agent()).await;
    let after = w.restart();
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(1, 0, 0)
    );
    assert!(after.runner.started().is_empty());
    assert_eq!(
        states(&after.run(&run).await)[1],
        ("a".into(), StepState::Running, 1)
    );
    after.exit(&run, "a", 1, ok("made")).await;
    assert_eq!(after.run(&run).await.state, RunState::Done);
}

#[tokio::test]
async fn an_exit_while_the_daemon_was_down_is_applied() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    let after = w.restart();
    after
        .runner
        .set_status("a", 1, AttemptStatus::Exited(ok("done")));
    within("the recovery", after.runs.recover()).await.must();
    let started = after.runner.started();
    assert_eq!(started.len(), 1);
    assert_eq!(
        (started[0].0.as_str(), started[0].2.as_str()),
        ("b", "done")
    );
    after.exit(&run, "b", 1, ok("checked")).await;
    let ended = after.run(&run).await;
    assert_eq!(ended.state, RunState::Done);
    assert_eq!(ended.output, Some(json!("checked")));
}

#[tokio::test]
async fn a_step_that_needs_you_keeps_its_question() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 60000})),
            ],
            vec![seq("t", "a")],
        ))
        .await;
    // The agent's own turn begins: its time limit is armed.
    w.turn_began(&run, "a", 1).await;
    assert_eq!(w.runs.next_wake(), Some(t("2026-12-29T10:01:00Z")));
    let after = w.restart();
    after.runner.set_status(
        "a",
        1,
        AttemptStatus::NeedsYou {
            reason: NeedsYouReason::Agent,
            message: "Which colour?".into(),
        },
    );
    within("the recovery", after.runs.recover()).await.must();
    let read = after.run(&run).await;
    assert_eq!(
        (read.state, states(&read)[1].1),
        (RunState::NeedsYou, StepState::NeedsYou)
    );
    assert_eq!(read.needs_you.len(), 1);
    assert_eq!(read.needs_you[0].message, "Which colour?");
    let stored = after.store.stored_run(run.id).await.must().must();
    let a = stored.steps.iter().find(|r| r.step_id == "a").must();
    assert_eq!(a.deadline_at, None);
    assert_eq!(after.runs.next_wake(), None);
    // Asked again, the same question keeps the run as it is.
    let version = stored.run.version;
    within("the recovery", after.runs.recover()).await.must();
    assert_eq!(
        after
            .store
            .stored_run(run.id)
            .await
            .must()
            .must()
            .run
            .version,
        version
    );
}

#[tokio::test]
async fn what_the_runner_reported_while_it_was_asked_wins() {
    let w = RunWorld::new().await;
    let run = w.begin(one_agent()).await;
    let after = w.restart();
    let held = after.runner.hold_statuses();
    let runs = after.runs.clone();
    let recovering = tokio::spawn(async move { runs.recover().await });
    wait_until("status a 1 reached the runner", || {
        after.runner.calls().contains(&"status a 1".to_owned())
    })
    .await;
    // The runner answers `Running`, but the attempt asked the person
    // meanwhile: that is what holds.
    within(
        "the report",
        after.runs.exits().report(
            run.id,
            "a",
            1,
            StepEvent::NeedsYou {
                reason: NeedsYouReason::Agent,
                message: "Which colour?".into(),
            },
        ),
    )
    .await
    .must();
    drop(held);
    assert_eq!(
        within("the recovery", recovering).await.must().must(),
        recovered(1, 0, 0)
    );
    let read = after.run(&run).await;
    assert_eq!(states(&read)[1], ("a".into(), StepState::NeedsYou, 1));
}

#[tokio::test]
async fn a_stop_the_daemon_never_sent_is_sent_at_recovery() {
    let w = RunWorld::new().await;
    let run = w.begin(one_agent()).await;
    let held = w.runner.hold_stops();
    let runs = w.runs.clone();
    let stopping = tokio::spawn(async move { runs.stop(run.id).await });
    wait_until("stop a 1 reached the runner", || {
        w.runner.calls().contains(&"stop a 1".to_owned())
    })
    .await;
    let stored = w.store.stored_run(run.id).await.must().must();
    let a = stored.steps.iter().find(|r| r.step_id == "a").must();
    assert_eq!((a.state, a.stop_owed), (StepState::Failed, true));
    // The daemon went down with the stop never returned.
    stopping.abort();
    assert!(within("the stop", stopping).await.is_err());
    drop(held);
    let after = w.restart();
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(0, 0, 1)
    );
    assert_eq!(after.runner.stopped(), [("a".to_owned(), 1)]);
    assert!(after.store.owed_stops().await.must().is_empty());
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(0, 0, 0)
    );
    assert_eq!(after.runner.stopped().len(), 1);
}

#[tokio::test]
async fn a_deadline_that_passed_while_down_fires_at_once() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 60000})),
                with_policy(
                    agent("b"),
                    json!({"retry": {"maxAttempts": 2, "backoff": {"kind": "fixed", "ms": 60000}}}),
                ),
                agent("c"),
            ],
            vec![
                seq("t", "a"),
                seq("t", "b"),
                error_edge("a", "c", &["Timeout"]),
            ],
        ))
        .await;
    // The agent's own turn begins: its time limit is armed.
    w.turn_began(&run, "a", 1).await;
    w.exit(&run, "b", 1, err("Flaky")).await;
    let after = w.restart();
    after.clock.advance(TimeDelta::minutes(10));
    within("the recovery", after.runs.recover()).await.must();
    assert_eq!(after.runner.stopped(), [("a".to_owned(), 1)]);
    let started: Vec<(String, u32)> = after
        .runner
        .started()
        .into_iter()
        .map(|s| (s.0, s.1))
        .collect();
    assert_eq!(started.len(), 2, "{started:?}");
    assert!(started.contains(&("b".to_owned(), 2)), "{started:?}");
    assert!(started.contains(&("c".to_owned(), 1)), "{started:?}");
    let read = after.run(&run).await;
    assert_eq!(read.steps[1].error_name.as_deref(), Some("Timeout"));
    assert!(after.store.owed_stops().await.must().is_empty());
}

#[tokio::test]
async fn steps_made_ready_before_the_stop_run_after_it() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                transform("x", path("$.input")),
                agent("b"),
            ],
            vec![seq("t", "a"), seq("a", "x"), seq("a", "b")],
        ))
        .await;
    // As a daemon that stopped between a commit and its actions leaves it:
    // `x` and `b` made ready with their inputs, and `$.output` moved since.
    let stored = w.store.stored_run(run.id).await.must().must();
    let mut state: Value = serde_json::from_str(&stored.state_json).must();
    state["book"]["ready"] = json!([
        {"step": "x", "input": "", "reason": "first"},
        {"step": "b", "input": "from before", "reason": "first"},
    ]);
    state["flow"]["output"] = json!("later");
    let mut row = stored.run.clone();
    row.version += 1;
    let state = state.to_string();
    w.store
        .save_run(RunWrite {
            run: &row,
            steps: &[],
            state_json: &state,
        })
        .await
        .must();
    let after = w.restart();
    within("the recovery", after.runs.recover()).await.must();
    let started: Vec<(String, u32, String)> = after
        .runner
        .started()
        .into_iter()
        .map(|s| (s.0, s.1, s.2))
        .collect();
    assert_eq!(started, [("b".to_owned(), 1, "from before".to_owned())]);
    let read = after.run(&run).await;
    assert_eq!(states(&read)[2], ("x".into(), StepState::Done, 1));
    within("the recovery", after.runs.recover()).await.must();
    assert_eq!(after.runner.started().len(), 1);
}

/// Every column of every row of the three tables of run `id`, as text, in
/// a fixed order.
async fn rows_of(store: &Store, id: FlowRunId) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for query in [
        "SELECT * FROM flow_runs WHERE id = ?",
        "SELECT * FROM flow_steps WHERE run_id = ? ORDER BY step_id, attempt",
        "SELECT * FROM flow_run_state WHERE run_id = ?",
    ] {
        for row in sqlx::query(query)
            .bind(id.to_string())
            .fetch_all(store.reader())
            .await
            .must()
        {
            let mut columns = Vec::new();
            for i in 0..row.len() {
                let text = match row.try_get::<Option<String>, _>(i) {
                    Ok(text) => text,
                    Err(_) => row
                        .try_get::<Option<i64>, _>(i)
                        .ok()
                        .flatten()
                        .map(|n| n.to_string()),
                };
                columns.push(text.unwrap_or_else(|| "NULL".to_owned()));
            }
            all.push(columns);
        }
    }
    all
}

/// The columns of `flow_runs`, in the order `SELECT *` gives them.
async fn run_columns(store: &Store) -> Vec<String> {
    sqlx::query("SELECT name FROM pragma_table_info('flow_runs') ORDER BY cid")
        .fetch_all(store.reader())
        .await
        .must()
        .iter()
        .map(|row| row.try_get::<String, _>(0).must())
        .collect()
}

async fn raw(store: &Store, sql: &'static str, id: FlowRunId) {
    sqlx::query(sql)
        .bind(id.to_string())
        .execute(store.writer())
        .await
        .must();
}

/// Stops the run `id` this build cannot read, and checks that of its rows
/// (`was` before) only the run row's `state`, `ended_at` and `version`
/// changed: its step rows' `stop_owed` was set, then cleared once the stop
/// was sent.
async fn stopped_by_columns(after: &RunWorld, id: FlowRunId, was: &[Vec<String>]) {
    let stopped = within("the stop", after.runs.stop(id)).await.must();
    assert_eq!(stopped.state, RunState::Stopped);
    let now = rows_of(&after.store, id).await;
    assert_eq!(now.len(), was.len());
    assert_ne!(now[0], was[0]);
    let names = run_columns(&after.store).await;
    for (i, name) in names.iter().enumerate() {
        if !["state", "ended_at", "version"].contains(&name.as_str()) {
            assert_eq!(now[0][i], was[0][i], "{name}");
        }
    }
    assert_eq!(now[1..], was[1..]);
}

#[tokio::test]
async fn a_run_this_build_cannot_read_is_left_as_stored() {
    let w = RunWorld::new().await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(w.begin(one_agent()).await.id);
    }
    let unknown_kind = json!({"id": "demo", "nodes": [
        {"id": "t", "kind": "trigger"}, {"id": "a", "kind": "teleport"}],
        "edges": [{"from": "t", "to": "a"}]});
    let huge = flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"timeout": 1e300})),
        ],
        vec![seq("t", "a")],
    );
    raw(
        &w.store,
        "UPDATE flow_run_state SET state_json = json_set(state_json, '$.v', 2) WHERE run_id = ?",
        ids[0],
    )
    .await;
    sqlx::query("UPDATE flow_runs SET flow_json = ? WHERE id = ?")
        .bind(unknown_kind.to_string())
        .bind(ids[1].to_string())
        .execute(w.store.writer())
        .await
        .must();
    sqlx::query("UPDATE flow_runs SET flow_json = ? WHERE id = ?")
        .bind(huge.to_string())
        .bind(ids[2].to_string())
        .execute(w.store.writer())
        .await
        .must();
    raw(
        &w.store,
        "UPDATE flow_runs SET started_at = 'not a time' WHERE id = ?",
        ids[3],
    )
    .await;
    let mut before = Vec::new();
    for id in &ids {
        before.push(rows_of(&w.store, *id).await);
    }
    let after = w.restart();
    after.runner.not_running(StepKind::Agent);
    let (log, _capturing) = capture_log();
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(0, 5, 0)
    );
    // Not even asked of its attempts.
    assert!(
        after.runner.calls().is_empty(),
        "{:?}",
        after.runner.calls()
    );
    for (id, rows) in ids.iter().zip(&before) {
        assert_eq!(&rows_of(&after.store, *id).await, rows);
        let read = after.runs.get(*id, false).await.must();
        assert_eq!(
            read.failure.as_deref(),
            Some("This Helmsmith cannot read this run (it may be from a newer one).")
        );
        assert!(matches!(
            after.runs.retry(*id, "a").await,
            Err(FlowRunError::RunUnreadable)
        ));
    }
    let lines = floored(log.lines("a stored flow run cannot be read"));
    assert_eq!(lines.len(), 5, "{lines:?}");
    for (id, code) in ids.iter().zip([
        "state_unreadable",
        "flow_unreadable",
        "flow_unreadable",
        "row_unreadable",
        "step_unreadable",
    ]) {
        let line = lines.iter().find(|l| l.contains(&id.to_string())).must();
        assert!(line.contains("WARN") && line.contains(code), "{line}");
        assert!(
            !line.contains("teleport") && !line.contains("Do the thing"),
            "{line}"
        );
    }
    // Stop still ends them: the run row's state, end and version alone
    // change, and the runner is asked to stop each live attempt.
    for at in [0, 3] {
        stopped_by_columns(&after, ids[at], &before[at]).await;
    }
    assert_eq!(
        after.runner.stopped(),
        [("a".to_owned(), 1), ("a".to_owned(), 1)]
    );
    assert!(after.store.owed_stops().await.must().is_empty());
}

/// Whether the world's intent may be resolved now.
async fn may_resolve(w: &RunWorld) -> bool {
    let intent = w.store.get_intent(w.intent).await.must().must();
    w.runs.resolve_guard().may_resolve(&intent).await.is_ok()
}

#[tokio::test]
async fn a_column_of_the_wrong_type_makes_its_run_unreadable_not_an_error() {
    let w = RunWorld::new().await;
    // Begun one after the other, so the two that do not read are listed
    // first.
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(w.begin(one_agent()).await.id);
        w.clock.advance(TimeDelta::seconds(1));
    }
    // SQLite keeps text in an INTEGER column as text.
    raw(
        &w.store,
        "UPDATE flow_runs SET executions = 'many' WHERE id = ?",
        ids[0],
    )
    .await;
    raw(
        &w.store,
        "UPDATE flow_steps SET version = 'old' WHERE run_id = ?",
        ids[1],
    )
    .await;
    let after = w.restart();
    let (log, _capturing) = capture_log();
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(1, 2, 0)
    );
    // The run after them is taken up; they are not asked of.
    assert_eq!(after.runner.calls(), ["status a 1"]);
    let lines = floored(log.lines("a stored flow run cannot be read"));
    for id in &ids[..2] {
        let line = lines.iter().find(|l| l.contains(&id.to_string())).must();
        assert!(
            line.contains("WARN") && line.contains("row_unreadable"),
            "{line}"
        );
        assert!(!line.contains("many") && !line.contains("old"), "{line}");
    }
    for id in &ids[..2] {
        let read = after.runs.get(*id, false).await.must();
        assert_eq!(
            read.failure.as_deref(),
            Some("This Helmsmith cannot read this run (it may be from a newer one).")
        );
    }
    // Live by its state column, the intent waits on them until Stop, which
    // ends them by their columns.
    assert!(!may_resolve(&after).await);
    for id in &ids[..2] {
        let was = rows_of(&after.store, *id).await;
        stopped_by_columns(&after, *id, &was).await;
    }
    within("the stop", after.runs.stop(ids[2])).await.must();
    assert!(may_resolve(&after).await);
}

#[tokio::test]
async fn a_run_whose_taking_up_fails_is_skipped_and_the_next_is_taken_up() {
    let w = RunWorld::new().await;
    let first = w.begin(one_agent()).await.id;
    w.clock.advance(TimeDelta::seconds(1));
    let second = w.begin(one_agent()).await.id;
    // The first run's row cannot be written while the trigger stands.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER held BEFORE UPDATE ON flow_runs WHEN OLD.id = '{first}' \
         BEGIN SELECT RAISE(ABORT, 'held'); END"
    )))
    .execute(w.store.writer())
    .await
    .must();
    let after = w.restart();
    after.runner.set_status("a", 1, AttemptStatus::NotStarted);
    let (log, _capturing) = capture_log();
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(1, 1, 0)
    );
    assert_eq!(
        after.runner.calls(),
        ["status a 1", "status a 1", "start a 1"]
    );
    let lines = floored(log.lines("a live flow run could not be taken up"));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("WARN") && lines[0].contains(&first.to_string()),
        "{lines:?}"
    );
    assert!(!lines[0].contains("held"), "{lines:?}");
    assert_eq!(after.runs.get(second, false).await.must().executions, 2);
}

#[tokio::test]
async fn ended_runs_are_not_taken_up() {
    let w = RunWorld::new().await;
    let run = w.begin(one_agent()).await;
    w.exit(&run, "a", 1, ok("made")).await;
    assert_eq!(w.run(&run).await.state, RunState::Done);
    // Its state would not read: an ended run's is never read.
    raw(
        &w.store,
        "UPDATE flow_run_state SET state_json = json_set(state_json, '$.v', 2) WHERE run_id = ?",
        run.id,
    )
    .await;
    let before = rows_of(&w.store, run.id).await;
    let after = w.restart();
    let (log, _capturing) = capture_log();
    assert_eq!(
        within("the recovery", after.runs.recover()).await.must(),
        recovered(0, 0, 0)
    );
    assert!(after.runner.calls().is_empty());
    assert_eq!(rows_of(&after.store, run.id).await, before);
    assert!(log.lines("a stored flow run cannot be read").is_empty());
}

#[tokio::test]
async fn a_run_s_output_is_counted_at_a_rebuild() {
    let w = RunWorld::new().await;
    let mut value = flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]);
    value["output"] = serde_json::json!({"kind": "agent-text"});
    let run = w.begin(value).await;
    w.exit(&run, "a", 1, ok(&"x".repeat(10_000))).await;
    assert_eq!(
        w.run(&run).await.state,
        helmsmith_protocol::flow_run::RunState::Done
    );
    let stored = w.store.stored_run(run.id).await.must().must();
    let output = stored.run.output_json.clone().must();
    let rows: usize = stored
        .steps
        .iter()
        .map(|r| {
            [
                &r.input_text,
                &r.output_text,
                &r.output_json,
                &r.error_message,
                &r.note,
            ]
            .iter()
            .map(|t| t.as_ref().map_or(0, String::len))
            .sum::<usize>()
                + r.needs_you.as_ref().map_or(0, |n| n.message.len())
        })
        .sum();
    let again = w.restart();
    assert_eq!(
        again.runs.rebuilt_bytes(run.id).await.must(),
        stored.state_json.len() + rows + output.len()
    );
}
