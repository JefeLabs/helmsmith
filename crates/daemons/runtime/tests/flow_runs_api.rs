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
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn step_actions_refuse_with_their_sentences() {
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
    // A press goes as the run's state column says: refused while it is live.
    let press = |app: axum::Router| async move {
        let path = format!("/v1/flow-runs/{id}/pull-request");
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"repository": "shop-web"})),
        )
        .await
    };
    assert_eq!(press(app.clone()).await.1["error"], json!("wrong_state"));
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
    // Stopped, it goes on to the delivery, which this world has not got.
    assert_eq!(
        press(app.clone()).await.1["error"],
        json!("flows_unavailable")
    );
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

/// `shop-web`'s `origin`: a github.com address that the repository's own
/// `url.<bare>.insteadOf` sends to a bare repository in the test's folder.
const WEB_URL: &str = "https://github.com/shop-test-invalid/shop-web.git";

/// A run on `shop-web` with the fake `gh`, `shop-web`'s `main` pushed to
/// its `origin`.
struct PrRun {
    s: StartWorld,
    app: axum::Router,
    fake: common::feedback::FakeCommands,
    dir: tempfile::TempDir,
    bare: std::path::PathBuf,
    intent: helmsmith_protocol::ids::IntentId,
    id: FlowRunId,
    branch: String,
}

impl PrRun {
    async fn new() -> PrRun {
        PrRun::with(|_| {}).await
    }

    /// [`Self::new`], with `prepare` run in `shop-web` once its `main` is on
    /// `origin` and before the run starts.
    async fn with(prepare: impl FnOnce(&std::path::Path)) -> PrRun {
        isolate_git_config();
        daemon_git();
        let dir = tempfile::tempdir().must();
        let fake = common::feedback::FakeCommands::new(&dir.path().join("fakes"), true, false);
        let s = StartWorld::with_gh(fake.finder()).await;
        let bare = dir.path().join("origin.git");
        let at = bare.to_str().must();
        scratch_git(dir.path(), &["init", "-q", "--bare", "-b", "main", at]);
        scratch_git(&s.web.path, &["remote", "add", "origin", WEB_URL]);
        let instead = format!("url.{at}.insteadOf");
        scratch_git(&s.web.path, &["config", &instead, WEB_URL]);
        scratch_git(&s.web.path, &["push", "-q", "origin", "main"]);
        scratch_git(&s.web.path, &["fetch", "-q", "origin"]);
        prepare(&s.web.path);
        let app = app_with_runs(&s).await;
        let run = started(
            &s,
            &app,
            flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
        )
        .await;
        let id = id_of(&run);
        let intent = s.runs.get(id, false).await.must().intent_id;
        let branch = run["copies"][0]["branch"].as_str().must().to_owned();
        PrRun {
            s,
            app,
            fake,
            dir,
            bare,
            intent,
            id,
            branch,
        }
    }

    /// A commit of `name` on the run's branch, in its copy: its id.
    fn commit(&self, name: &str) -> String {
        let copy = self.s.copy(self.intent, "shop-web");
        common::sets::write_file(&copy.join(name), b"the run's work\n");
        scratch_git(&copy, &["add", "-A"]);
        scratch_git(&copy, &["commit", "-q", "-m", "The run's work"]);
        scratch_git(&copy, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    async fn stop(&self) {
        let path = format!("/v1/flow-runs/{}/stop", self.id);
        let (status, body) = call(&self.app, Method::POST, &path, None).await;
        assert_eq!(status, 200, "{body}");
    }

    async fn press(&self, body: Value) -> (u16, Value) {
        let path = format!("/v1/flow-runs/{}/pull-request", self.id);
        call(&self.app, Method::POST, &path, Some(body)).await
    }

    /// The bare repository's `branch`, or `None`.
    fn origin_tip(&self, branch: &str) -> Option<String> {
        let full = format!("refs/heads/{branch}");
        (flows_support::scratch_git_exit(&self.bare, &["rev-parse", "--verify", "--quiet", &full])
            == 0)
            .then(|| {
                scratch_git(&self.bare, &["rev-parse", &full])
                    .trim()
                    .to_owned()
            })
    }

    fn creates(&self) -> Vec<String> {
        self.fake
            .calls()
            .into_iter()
            .filter(|l| l.starts_with("pr create"))
            .collect()
    }
}

use common::scratch_git;

#[tokio::test]
async fn the_run_s_pull_request_pushes_its_branch_and_opens_a_draft() {
    let pr = PrRun::new().await;
    let tip = pr.commit("hometowns.txt");
    pr.stop().await;
    let (log, _capturing) = Log::capture();
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"url": "https://github.com/smithagents-test-invalid/widgets/pull/8"})
    );
    assert_eq!(pr.origin_tip(&pr.branch), Some(tip.clone()));
    let creates = pr.creates();
    assert_eq!(creates.len(), 1);
    let head = format!(
        "pr create --draft --base=main --head={} --title=Show applicants' hometowns",
        pr.branch
    );
    assert!(creates[0].starts_with(&head), "{}", creates[0]);
    assert!(
        creates[0].ends_with("--repo=github.com/shop-test-invalid/shop-web"),
        "{}",
        creates[0]
    );
    assert_eq!(
        pr.fake.read("pr-body.md").unwrap_or_default(),
        format!(
            "The work of the intent \"Show applicants' hometowns\", made by the flow demo in Helmsmith on {}.",
            pr.branch
        )
    );
    let lines = flows_support::floored(log.lines(""));
    let home = std::env::var("HOME").must();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("a run's branch was pushed")),
        "{lines:?}"
    );
    let copy = pr.s.copy(pr.intent, "shop-web");
    let kept_out = [
        flows_support::TOKEN,
        pr.dir.path().to_str().must(),
        pr.s.web.path.to_str().must(),
        pr.s.fx.paths.home.to_str().must(),
        copy.to_str().must(),
        home.as_str(),
    ];
    assert!(
        lines
            .iter()
            .all(|l| kept_out.iter().all(|s| !l.contains(s))),
        "{lines:?}"
    );
    // A second press answers the pull request already open for that commit.
    let url = "https://github.com/shop-test-invalid/shop-web/pull/7";
    pr.fake.set(
        "pr-list",
        &json!([{"url": url, "headRefOid": tip, "state": "OPEN"}]).to_string(),
    );
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!((status, body), (200, json!({ "url": url })));
    assert_eq!(pr.creates().len(), 1);
    assert!(pr.s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn the_run_s_pull_request_refuses_what_it_should() {
    let pr = PrRun::new().await;
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "wrong_state", "message": "This run is still going, so its work cannot be delivered yet."})
        )
    );
    pr.stop().await;
    let (status, body) = pr.press(json!({"repository": "shop-docs"})).await;
    assert_eq!(
        (status, body),
        (
            400,
            json!({"error": "invalid_repository", "message": "No working copy shop-docs is in this run."})
        )
    );
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "nothing_to_deliver", "message": format!("shop-web's branch {} has no commits to deliver.", pr.branch)})
        )
    );
    pr.commit("hometowns.txt");
    pr.fake.set("visibility", "PUBLIC");
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "public_not_acknowledged", "message": "This repository is public. The run's work will be visible to anyone. Confirm that before opening the pull request."})
        )
    );
    pr.fake.set("visibility", "PRIVATE");
    // `main` gains a commit `origin` has not got, and the run's branch takes it.
    common::sets::write_file(&pr.s.web.path.join("local.txt"), b"not pushed\n");
    scratch_git(&pr.s.web.path, &["add", "local.txt"]);
    scratch_git(&pr.s.web.path, &["commit", "-q", "-m", "Not pushed"]);
    let copy = pr.s.copy(pr.intent, "shop-web");
    scratch_git(&copy, &["merge", "-q", "--no-edit", "main"]);
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "unpushed_commits", "message": format!("shop-web's branch {} holds commits that are not on origin and are not this run's own (on another branch, a tag, the stash or a reflog). Publish them first, so they are not published with the run's work.", pr.branch)})
        )
    );
    assert_eq!(pr.origin_tip(&pr.branch), None);
    assert!(pr.creates().is_empty());
    assert!(pr.s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_repository_git_cannot_read_names_the_repository() {
    let pr = PrRun::new().await;
    pr.commit("hometowns.txt");
    pr.stop().await;
    std::fs::remove_file(pr.s.web.path.join(".git").join("HEAD")).must();
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (500, Some("git_failed")),
        "{body}"
    );
    let message = body["message"].as_str().must();
    assert!(message.contains("read the repository"), "{message}");
    assert!(!message.contains("META"), "{message}");
    assert_eq!(pr.origin_tip(&pr.branch), None);
    assert!(pr.creates().is_empty());
}

#[tokio::test]
async fn the_run_s_push_runs_no_hook_and_no_filter() {
    let pr = PrRun::new().await;
    let copy = pr.s.copy(pr.intent, "shop-web");
    let marks = pr.dir.path().join("marks");
    std::fs::create_dir_all(&marks).must();
    let hooks = pr.s.web.path.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks).must();
    for hook in ["pre-push", "reference-transaction"] {
        helmsmith_test_support::shell_script(
            &hooks.join(hook),
            &format!(
                "echo ran > '{}'; cat > /dev/null; exit 0",
                marks.join(hook).display()
            ),
        );
    }
    let configured = helmsmith_test_support::shell_script(
        &pr.dir.path().join("configured-hook"),
        &format!(
            "echo ran > '{}'; cat > /dev/null; exit 0",
            marks.join("configured").display()
        ),
    );
    let web = &pr.s.web.path;
    scratch_git(
        web,
        &["config", "hook.mark.command", configured.to_str().must()],
    );
    scratch_git(web, &["config", "hook.mark.event", "reference-transaction"]);
    let clean = format!("echo ran > '{}'; cat", marks.join("clean").display());
    scratch_git(web, &["config", "filter.canary.clean", &clean]);
    common::sets::write_file(&copy.join(".gitattributes"), b"* filter=canary\n");
    let tip = pr.commit("hometowns.txt");
    pr.stop().await;
    // The positive control: the test's own git runs each of them.
    let control = pr.dir.path().join("control.git");
    let at = control.to_str().must();
    scratch_git(pr.dir.path(), &["init", "-q", "--bare", at]);
    scratch_git(&copy, &["push", "-q", at, "HEAD:refs/heads/control"]);
    common::sets::write_file(&copy.join("more.txt"), b"more\n");
    scratch_git(&copy, &["add", "more.txt"]);
    scratch_git(&copy, &["reset", "-q", "more.txt"]);
    std::fs::remove_file(copy.join("more.txt")).must();
    for mark in ["pre-push", "reference-transaction", "clean"] {
        assert!(
            marks.join(mark).exists(),
            "{mark} did not run for the test's own git"
        );
        std::fs::remove_file(marks.join(mark)).must();
    }
    // Only a git that runs hooks from its configuration runs this one.
    let configured_fired = marks.join("configured").exists();
    if configured_fired {
        std::fs::remove_file(marks.join("configured")).must();
    }
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(pr.origin_tip(&pr.branch), Some(tip));
    for mark in ["pre-push", "reference-transaction", "configured", "clean"] {
        assert!(
            !marks.join(mark).exists(),
            "{mark} ran for the run's push (the configured hook ran for the test's own git: {configured_fired})"
        );
    }
}

#[tokio::test]
async fn the_setting_reads_its_default_and_refuses_outside_its_range() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let path = "/v1/settings/flow-runs";
    assert_eq!(
        call(&app, Method::GET, path, None).await,
        (200, json!({"agents_at_once": 4}))
    );
    for wrong in [0, 17] {
        assert_eq!(
            call(
                &app,
                Method::PUT,
                path,
                Some(json!({"agents_at_once": wrong}))
            )
            .await,
            (
                400,
                json!({"error": "invalid_flow_run_settings", "message": "A flow run's agents at once is 1 to 16."})
            ),
            "{wrong}"
        );
    }
    let (status, body) = call(&app, Method::PUT, path, Some(json!({"agents": 2}))).await;
    assert_eq!((status, body["error"].as_str()), (400, Some("bad_request")));
    assert_eq!(
        call(&app, Method::PUT, path, Some(json!({"agents_at_once": 16}))).await,
        (200, json!({"agents_at_once": 16}))
    );
    assert_eq!(
        call(&app, Method::GET, path, None).await,
        (200, json!({"agents_at_once": 16}))
    );
    s.fx.store
        .set_setting("flow_run_settings", &json!({"agents_at_once": 99}))
        .await
        .must();
    assert_eq!(
        call(&app, Method::GET, path, None).await,
        (200, json!({"agents_at_once": 4}))
    );
    assert!(s.fx.harness.requests().is_empty());
}

/// A commit of `name` in the folder `at`, on what it has checked out.
fn commit_in(at: &std::path::Path, name: &str) {
    common::sets::write_file(&at.join(name), b"not for the run\n");
    scratch_git(at, &["add", name]);
    scratch_git(at, &["commit", "-q", "-m", name]);
}

#[tokio::test]
async fn a_copy_cut_from_an_unpushed_commit_is_never_pushed() {
    // `main` has a commit `origin` has not got when the run's copy is cut
    // from it; then `main` goes back to what `origin` has.
    let pr = PrRun::with(|web| commit_in(web, "local.txt")).await;
    pr.commit("hometowns.txt");
    pr.stop().await;
    scratch_git(&pr.s.web.path, &["reset", "-q", "--hard", "origin/main"]);
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "unpushed_commits", "message": "shop-web's copy was cut from commits that are not on origin. Push main first, so they are not published with the run's work."})
        )
    );
    assert_eq!(pr.origin_tip(&pr.branch), None);
    assert!(pr.creates().is_empty());
}

/// The press refused as holding another local branch's unpushed commits,
/// with nothing pushed.
async fn refused_as_another_branch_s(pr: &PrRun) {
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "unpushed_commits", "message": format!("shop-web's branch {} holds commits that are not on origin and are not this run's own (on another branch, a tag, the stash or a reflog). Publish them first, so they are not published with the run's work.", pr.branch)})
        )
    );
    assert_eq!(pr.origin_tip(&pr.branch), None);
    assert!(pr.creates().is_empty());
}

#[tokio::test]
async fn a_commit_of_another_local_branch_merged_into_the_copy_is_never_pushed() {
    let pr = PrRun::new().await;
    let web = pr.s.web.path.clone();
    scratch_git(&web, &["switch", "-q", "-c", "side"]);
    commit_in(&web, "side.txt");
    scratch_git(&web, &["switch", "-q", "main"]);
    pr.commit("hometowns.txt");
    let copy = pr.s.copy(pr.intent, "shop-web");
    scratch_git(&copy, &["merge", "-q", "--no-edit", "side"]);
    pr.stop().await;
    refused_as_another_branch_s(&pr).await;
}

#[tokio::test]
async fn a_base_commit_made_after_the_cut_is_never_pushed_once_the_base_moves() {
    let pr = PrRun::new().await;
    let web = pr.s.web.path.clone();
    commit_in(&web, "local.txt");
    let copy = pr.s.copy(pr.intent, "shop-web");
    pr.commit("hometowns.txt");
    scratch_git(&copy, &["merge", "-q", "--no-edit", "main"]);
    // The commit stays on a branch of its own; `main` goes back to `origin`'s.
    scratch_git(&web, &["branch", "keep"]);
    scratch_git(&web, &["reset", "-q", "--hard", "origin/main"]);
    pr.stop().await;
    refused_as_another_branch_s(&pr).await;
}

#[tokio::test]
async fn a_copy_remade_from_an_unpushed_commit_is_never_pushed() {
    let pr = PrRun::new().await;
    pr.commit("hometowns.txt");
    pr.stop().await;
    // The copy's row is made again, cut from a commit `origin` has not got;
    // the first row, cut from a published one, is kept as removed.
    let web = pr.s.web.path.clone();
    commit_in(&web, "local.txt");
    let unpushed = scratch_git(&web, &["rev-parse", "HEAD"]).trim().to_owned();
    let store = pr.s.fx.store.writer();
    let first: String = sqlx::query_scalar(
        "SELECT id FROM working_copies WHERE intent_id = ? AND name = 'shop-web'",
    )
    .bind(pr.intent.to_string())
    .fetch_one(store)
    .await
    .must();
    sqlx::query("UPDATE working_copies SET removed_at = '2026-12-29T09:00:00Z' WHERE id = ?")
        .bind(&first)
        .execute(store)
        .await
        .must();
    sqlx::query(
        "INSERT INTO working_copies (id, intent_id, work_session_id, repo_id, name, path, \
         branch, base, ord, created_at, last_used_at, git_entry, from_sandbox, start_commit) \
         SELECT ?, intent_id, work_session_id, repo_id, name, path, branch, base, ord, \
         '2026-12-30T10:00:00Z', last_used_at, git_entry, from_sandbox, ? \
         FROM working_copies WHERE id = ?",
    )
    .bind(helmsmith_protocol::ids::WorkingCopyId::new().to_string())
    .bind(&unpushed)
    .bind(&first)
    .execute(store)
    .await
    .must();
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "unpushed_commits", "message": "shop-web's copy was cut from commits that are not on origin. Push main first, so they are not published with the run's work."})
        )
    );
    assert_eq!(pr.origin_tip(&pr.branch), None);
    assert!(pr.creates().is_empty());
}

#[tokio::test]
async fn a_newer_row_of_the_branch_with_no_start_commit_is_never_pushed() {
    let pr = PrRun::new().await;
    pr.commit("hometowns.txt");
    pr.stop().await;
    // A newer row of the same repository and branch, under another name,
    // records no commit it was cut from; the live copy's own is published.
    let store = pr.s.fx.store.writer();
    let first: String = sqlx::query_scalar(
        "SELECT id FROM working_copies WHERE intent_id = ? AND name = 'shop-web'",
    )
    .bind(pr.intent.to_string())
    .fetch_one(store)
    .await
    .must();
    sqlx::query(
        "INSERT INTO working_copies (id, intent_id, work_session_id, repo_id, name, path, \
         branch, base, ord, created_at, last_used_at, git_entry, from_sandbox, start_commit, \
         removed_at) \
         SELECT ?, intent_id, work_session_id, repo_id, 'shop-web-before', path, branch, base, \
         ord, '2026-12-30T10:00:00Z', last_used_at, git_entry, from_sandbox, NULL, \
         '2026-12-30T11:00:00Z' \
         FROM working_copies WHERE id = ?",
    )
    .bind(helmsmith_protocol::ids::WorkingCopyId::new().to_string())
    .bind(&first)
    .execute(store)
    .await
    .must();
    let (status, body) = pr.press(json!({"repository": "shop-web"})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "unpushed_commits", "message": "shop-web's copy has no record of the commit it was cut from, so its work is not delivered from here."})
        )
    );
    assert_eq!(pr.origin_tip(&pr.branch), None);
    assert!(pr.creates().is_empty());
}
