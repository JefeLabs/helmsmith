//! The flow runs' routes over the daemon's router: a run started, read,
//! stopped and tried again, the step actions, and every refusal's body.
//! The runs run over the fake step runner; git runs only in the test's own
//! repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flows.rs"]
mod flows_support;

use std::sync::Arc;

use axum::http::Method;
use flow_runs::*;
use flows_support::{call, isolate_git_config, Must};
use helmsmith_flows_service::engine::{NotBuiltYet, StartReason, StepEvent};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::daemon::ErrorBody;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::flow_run::NeedsYouReason;
use helmsmith_protocol::ids::FlowRunId;
use serde_json::{json, Value};

use common::sets::daemon_git;

async fn world() -> StartWorld {
    isolate_git_config();
    daemon_git();
    StartWorld::new().await
}

/// A run of `flow` started over HTTP on a complete intent: its JSON.
async fn started(s: &StartWorld, app: &axum::Router, flow_value: Value) -> Value {
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(flow_value).await;
    let (status, run) = call(
        app,
        Method::POST,
        &format!("/v1/intents/{intent}/flow-run"),
        Some(json!({"flow_id": "demo", "revision": null, "goal_id": null})),
    )
    .await;
    assert_eq!(status, 201, "{run}");
    run
}

fn id_of(run: &Value) -> FlowRunId {
    run["id"].as_str().must().parse().must()
}

async fn report(s: &StartWorld, run: FlowRunId, step: &str, attempt: u32, event: StepEvent) {
    s.runs
        .exits()
        .report(run, step, attempt, event)
        .await
        .must();
}

fn flow_run_updates(s: &StartWorld) -> usize {
    s.fx.bus
        .subscribe(Some(0))
        .must()
        .backlog
        .iter()
        .filter(|e| matches!(e.kind, EventKind::FlowRunUpdated { .. }))
        .count()
}

#[tokio::test]
async fn a_run_is_started_read_and_stopped_over_http() {
    let s = world().await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    ))
    .await;
    let app = app_with_runs(&s).await;
    let (status, run) = call(
        &app,
        Method::POST,
        &format!("/v1/intents/{intent}/flow-run"),
        Some(json!({"flow_id": "demo", "revision": null, "goal_id": null})),
    )
    .await;
    assert_eq!(
        (
            status,
            run["state"].as_str(),
            run["steps"][1]["state"].as_str()
        ),
        (201, Some("running"), Some("running"))
    );
    let id = run["id"].as_str().must();
    let (status, list) = call(
        &app,
        Method::GET,
        &format!("/v1/flow-runs?intent={intent}"),
        None,
    )
    .await;
    assert_eq!((status, list["runs"][0]["id"].as_str()), (200, Some(id)));
    let (status, stopped) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/stop"),
        None,
    )
    .await;
    assert_eq!((status, stopped["state"].as_str()), (200, Some("stopped")));
    assert_eq!(stopped["steps"][1]["note"], json!("Stopped with the run."));
    assert_eq!(stopped["steps"][2]["state"], json!("not_reached"));
    assert_eq!(s.runner.stopped(), [("a".to_owned(), 1)]);
    assert!(s.fx.store.owed_stops().await.must().is_empty());
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/stop"),
        None,
    )
    .await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "wrong_state", "message": "This run has ended, so there is nothing to stop."})
        )
    );
    let (status, _) = call(&app, Method::GET, "/v1/flow-runs", None).await;
    assert_eq!(status, 400);
    let (status, with_nodes) = call(
        &app,
        Method::GET,
        &format!("/v1/flow-runs/{id}?nodes=1"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(with_nodes["nodes"]["t"].is_string(), "{with_nodes}");
    assert!(stopped.get("nodes").is_none());
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_refusal_carries_its_not_run_lines() {
    isolate_git_config();
    daemon_git();
    let s = StartWorld::with_runner(Arc::new(NotBuiltYet)).await;
    let app = app_with_runs(&s).await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/intents/{intent}/flow-run"),
        Some(json!({"flow_id": "demo", "revision": null, "goal_id": null})),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(
        body,
        json!({
            "error": "flow_not_runnable",
            "message": "This flow cannot run here: Agent steps are not run by this Helmsmith yet.",
            "not_run": [{"id": "not-built-yet", "step": "a", "message": "Agent steps are not run by this Helmsmith yet."}]
        })
    );
    let older: ErrorBody = serde_json::from_value(body).must();
    assert_eq!(older.error, "flow_not_runnable");
    s.write_runtime_flow("bad", "{\"id\": \"bad\", \"nodes\": []}");
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/intents/{intent}/flow-run"),
        Some(json!({"flow_id": "bad", "revision": null, "goal_id": null})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("invalid_flow"))
    );
    assert!(body["problem"]["message"].is_string(), "{body}");
    let older: ErrorBody = serde_json::from_value(body).must();
    assert_eq!(older.error, "invalid_flow");
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn an_exit_after_stop_is_dropped() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
    )
    .await;
    let id = id_of(&run);
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/stop"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let before = s.fx.store.stored_run(id).await.must().must();
    let published = flow_run_updates(&s);
    report(&s, id, "a", 1, StepEvent::Exited(ok("late"))).await;
    assert_eq!(s.fx.store.stored_run(id).await.must().must(), before);
    assert_eq!(flow_run_updates(&s), published);
    assert!(s.fx.harness.requests().is_empty());
}

/// `retry` of `step` on the run: its status and body.
async fn retry(app: &axum::Router, id: FlowRunId, step: &str) -> (u16, Value) {
    call(
        app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/retry"),
        Some(json!({"step": step})),
    )
    .await
}

#[tokio::test]
async fn retry_from_the_failed_step_goes_on() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(
            vec![trigger("t"), agent("a"), agent("b"), agent("c")],
            vec![seq("t", "a"), seq("t", "b"), seq("b", "c")],
        ),
    )
    .await;
    let id = id_of(&run);
    report(&s, id, "a", 1, StepEvent::Exited(err("Boom"))).await;
    report(&s, id, "b", 1, StepEvent::Exited(ok("from b"))).await;
    assert_eq!(
        s.runs.get(id, false).await.must().failure.as_deref(),
        Some("a ended with Boom, and the flow has no path for it.")
    );
    assert_eq!(
        retry(&app, id, "b").await,
        (
            409,
            json!({"error": "wrong_state", "message": "b did not fail, so the run cannot be tried again from it."})
        )
    );
    let (status, again) = retry(&app, id, "a").await;
    assert_eq!((status, again["state"].as_str()), (200, Some("running")));
    let started = s.runner.started();
    let a2 = started.iter().find(|x| x.0 == "a" && x.1 == 2).must();
    assert_eq!(
        (a2.2.as_str(), &a2.3),
        (started[0].2.as_str(), &StartReason::Again)
    );
    assert!(started.iter().any(|x| x.0 == "c" && x.2 == "from b"));
    assert_eq!(
        retry(&app, id, "a").await,
        (
            409,
            json!({"error": "wrong_state", "message": "Only a failed run can be tried again from a step."})
        )
    );
    report(&s, id, "a", 2, StepEvent::Exited(err("Boom"))).await;
    report(&s, id, "c", 1, StepEvent::Exited(ok("from c"))).await;
    assert_eq!(
        s.runs.get(id, false).await.must().state,
        helmsmith_protocol::flow_run::RunState::Failed
    );
    sqlx::query("UPDATE flow_runs SET executions = 200 WHERE id = ?")
        .bind(id.to_string())
        .execute(s.fx.store.writer())
        .await
        .must();
    assert_eq!(
        retry(&app, id, "a").await,
        (
            409,
            json!({"error": "wrong_state", "message": "This run has used its 200 steps, so it cannot be tried again."})
        )
    );
    let intent = s.runs.get(id, false).await.must().intent_id;
    s.fx.intents.resolve(intent).await.must();
    let before = s.fx.store.stored_run(id).await.must().must();
    assert_eq!(
        retry(&app, id, "a").await,
        (
            409,
            json!({"error": "wrong_state", "message": "This run's intent is resolved, so the run cannot be tried again."})
        )
    );
    assert_eq!(s.fx.store.stored_run(id).await.must().must(), before);
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn retry_from_a_gate_past_its_limit_is_refused_with_its_sentence() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(
            vec![
                trigger("t"),
                agent("a"),
                gate("g", &[(lit(json!(false)), "no")]),
            ],
            vec![
                seq("t", "a"),
                seq("a", "g"),
                reject("g", "a", Some(2), None),
            ],
        ),
    )
    .await;
    let id = id_of(&run);
    report(&s, id, "a", 1, StepEvent::Exited(ok("one"))).await;
    report(&s, id, "a", 2, StepEvent::Exited(ok("two"))).await;
    let before = s.fx.store.stored_run(id).await.must().must();
    assert_eq!(
        before.run.state,
        helmsmith_protocol::flow_run::RunState::Failed
    );
    assert_eq!(
        retry(&app, id, "g").await,
        (
            409,
            json!({"error": "wrong_state", "message": "g turned the work down 2 times, the most the flow allows, so the run cannot be tried again from it."})
        )
    );
    assert_eq!(s.fx.store.stored_run(id).await.must().must(), before);
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn again_resets_the_retry_budget() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}})),
            ],
            vec![seq("t", "a")],
        ),
    )
    .await;
    let id = id_of(&run);
    report(&s, id, "a", 1, StepEvent::Exited(err("Flaky"))).await;
    assert_eq!(s.runner.started().len(), 2);
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/steps/a/again"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let third = s.runner.started()[2].clone();
    assert_eq!((third.1, &third.3), (3, &StartReason::Again));
    report(&s, id, "a", 3, StepEvent::Exited(err("Flaky"))).await;
    let fourth = s.runner.started()[3].clone();
    assert_eq!(fourth.1, 4);
    assert!(matches!(fourth.3, StartReason::Retry { .. }));
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn step_actions_go_to_the_runner_and_answer_their_states() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
    )
    .await;
    let id = id_of(&run);
    let step = |action: &str| format!("/v1/flow-runs/{id}/steps/a/{action}");
    let (status, _) = call(&app, Method::POST, &step("done"), None).await;
    assert_eq!(status, 200);
    assert_eq!(s.runner.acted().len(), 1);
    assert_eq!(
        s.runner.calls().last().map(String::as_str),
        Some("act a 1 done")
    );
    let (status, _) = call(&app, Method::POST, &step("again"), None).await;
    assert_eq!(status, 200);
    assert_eq!(s.runner.stopped(), [("a".to_owned(), 1)]);
    let second = s.runner.started()[1].clone();
    assert_eq!(
        (second.1, second.2.as_str(), &second.3),
        (2, s.runner.started()[0].2.as_str(), &StartReason::Again)
    );
    let before = s.fx.store.stored_run(id).await.must().must();
    report(&s, id, "a", 1, StepEvent::Exited(ok("late"))).await;
    assert_eq!(s.fx.store.stored_run(id).await.must().must(), before);
    let (status, body) = call(
        &app,
        Method::POST,
        &step("merge"),
        Some(json!({"how": "ask_agent"})),
    )
    .await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "wrong_state", "message": "a is not waiting on a merge."})
        )
    );
    report(
        &s,
        id,
        "a",
        2,
        StepEvent::NeedsYou {
            reason: NeedsYouReason::MergeConflict,
            message: "shop-web has a conflict.".into(),
        },
    )
    .await;
    let (status, _) = call(
        &app,
        Method::POST,
        &step("merge"),
        Some(json!({"how": "ask_agent"})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        s.runner.calls().last().map(String::as_str),
        Some("act a 2 merge")
    );
    let (status, body) = call(
        &app,
        Method::POST,
        &step("decision"),
        Some(json!({"decision": "approve"})),
    )
    .await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "no_decision_pending", "message": "No decision is waiting on a."})
        )
    );
    let long = "x".repeat(4_001);
    let (status, body) = call(
        &app,
        Method::POST,
        &step("decision"),
        Some(json!({"decision": "approve", "steering": {"notes": long}})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("steering_too_long"))
    );
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/steps/zz/done"),
        None,
    )
    .await;
    assert_eq!(
        (status, body),
        (
            404,
            json!({"error": "step_not_found", "message": "This run's flow has no step zz."})
        )
    );
    let other = FlowRunId::new();
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{other}/stop"),
        None,
    )
    .await;
    assert_eq!(
        (status, body),
        (
            404,
            json!({"error": "flow_run_not_found", "message": format!("No flow run {other} is kept here.")})
        )
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_needs_you_shows_on_the_run_and_ends_with_resumed() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
    )
    .await;
    let id = id_of(&run);
    report(
        &s,
        id,
        "a",
        1,
        StepEvent::NeedsYou {
            reason: NeedsYouReason::Agent,
            message: "Which colour?".into(),
        },
    )
    .await;
    let (_, read) = call(&app, Method::GET, &format!("/v1/flow-runs/{id}"), None).await;
    assert_eq!(
        (read["state"].as_str(), read["steps"][1]["state"].as_str()),
        (Some("needs_you"), Some("needs_you"))
    );
    assert_eq!(
        read["needs_you"],
        json!([{"step": "a", "reason": "agent", "message": "Which colour?"}])
    );
    report(&s, id, "a", 1, StepEvent::Resumed).await;
    let (_, read) = call(&app, Method::GET, &format!("/v1/flow-runs/{id}"), None).await;
    assert_eq!(
        (read["state"].as_str(), read["steps"][1]["state"].as_str()),
        (Some("running"), Some("running"))
    );
    assert!(s.fx.harness.requests().is_empty());
}

/// Every column of the run's rows but those `stop` writes, as text.
async fn untouched(s: &StartWorld, id: FlowRunId) -> Vec<String> {
    use sqlx::Row;
    let mut seen = Vec::new();
    for query in [
        "SELECT id, intent_id, goal_id, flow_id, revision, flow_json, executions, started_at, output_json, failure FROM flow_runs WHERE id = ?",
        "SELECT run_id, step_id, attempt, state, input_text, version, ended_at FROM flow_steps WHERE run_id = ? ORDER BY step_id, attempt",
        "SELECT state_json FROM flow_run_state WHERE run_id = ?",
    ] {
        for row in sqlx::query(query)
            .bind(id.to_string())
            .fetch_all(s.fx.store.reader())
            .await
            .must()
        {
            for i in 0..row.len() {
                let text = row
                    .try_get::<Option<String>, _>(i)
                    .ok()
                    .flatten()
                    .or_else(|| row.try_get::<Option<i64>, _>(i).ok().flatten().map(|n| n.to_string()));
                seen.push(text.unwrap_or_default());
            }
        }
    }
    seen
}

#[tokio::test]
async fn stop_ends_a_run_whose_row_cannot_be_read() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
    )
    .await;
    let id = id_of(&run);
    let intent = s.runs.get(id, false).await.must().intent_id;
    sqlx::query("UPDATE flow_runs SET started_at = 'not a time' WHERE id = ?")
        .bind(id.to_string())
        .execute(s.fx.store.writer())
        .await
        .must();
    let unreadable = "This Helmsmith cannot read this run (it may be from a newer one).";
    let (status, read) = call(&app, Method::GET, &format!("/v1/flow-runs/{id}"), None).await;
    assert_eq!(
        (status, read["failure"].as_str(), &read["steps"]),
        (200, Some(unreadable), &json!([]))
    );
    let (_, list) = call(
        &app,
        Method::GET,
        &format!("/v1/flow-runs?intent={intent}"),
        None,
    )
    .await;
    assert_eq!(list["runs"][0]["failure"].as_str(), Some(unreadable));
    assert_eq!(
        retry(&app, id, "a").await.1["error"],
        json!("run_unreadable")
    );
    let before = untouched(&s, id).await;
    let (status, stopped) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/stop"),
        None,
    )
    .await;
    assert_eq!((status, stopped["state"].as_str()), (200, Some("stopped")));
    assert_eq!(s.runner.stopped(), [("a".to_owned(), 1)]);
    assert_eq!(untouched(&s, id).await, before);
    assert!(s.fx.store.owed_stops().await.must().is_empty());
    assert_eq!(
        s.fx.intents.resolve(intent).await.must().state,
        helmsmith_protocol::intent::IntentState::Resolved
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_route_failure_is_logged_once_at_error_without_its_content() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = started(
        &s,
        &app,
        flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
    )
    .await;
    let id = id_of(&run);
    sqlx::query("DROP TABLE flow_run_state")
        .execute(s.fx.store.writer())
        .await
        .must();
    let (log, _capturing) = Log::capture();
    let (status, body) = call(&app, Method::GET, &format!("/v1/flow-runs/{id}"), None).await;
    assert_eq!(
        (status, body),
        (
            500,
            json!({"error": "internal", "message": "internal error"})
        )
    );
    let lines = log.lines("request failed: ");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("ERROR") && lines[0].contains("internal"),
        "{lines:?}"
    );
    assert!(
        !lines[0].contains(&id.to_string()) && !lines[0].contains("demo"),
        "{lines:?}"
    );
    assert!(s.fx.harness.requests().is_empty());
}
