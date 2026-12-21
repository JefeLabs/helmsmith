//! Approvals over the daemon: the decision over HTTP, and an agent step's
//! work merged into the run's branch only once it is approved; a reject, or
//! the deadline, leaves every repository as it was. Over the daemon's
//! services, the fake harness and the test's own scratch repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flow_steps.rs"]
mod flow_steps;
#[path = "common/flows.rs"]
mod flows_support;

use std::time::Duration;

use axum::http::Method;
use chrono::TimeDelta;
use flow_runs::*;
use flow_steps::StepWorld;
use flows_support::{call, Must};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_protocol::flow_run::{
    FlowRun, MergeHow, NeedsYouReason, RunState, StepDecision, StepDecisionRequest, StepState,
};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use serde_json::{json, Value};

use common::scratch_git;

const BOTH: [&str; 2] = ["shop-web", "shop-api"];
const MERGE_A: &str = "flow demo: merge step a";

/// `step` with an approval of a day, asking for `notes`.
fn approved(step: Value) -> Value {
    with(
        step,
        "tags",
        json!({"approval": {"assigneeRole": "tech-lead", "slaMs": 86_400_000,
            "concurrency": "pessimistic",
            "steeringInputs": {"fields": [{"name": "notes", "type": "string"}]}}}),
    )
}

/// `t → a → b`, `a` approved.
fn a_then_b() -> Value {
    flow(
        vec![trigger("t"), approved(agent("a")), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    )
}

fn decision(decision: StepDecision, steering: &[(&str, &str)]) -> StepDecisionRequest {
    StepDecisionRequest {
        decision,
        steering: steering
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

/// A world of `shop-web` and `shop-api`, each with an identity and an `origin`.
async fn world() -> StepWorld {
    let s = StepWorld::with_steps().await;
    for name in BOTH {
        s.identity(name);
        s.origin(name);
    }
    s
}

/// `flow` started over both repositories; `a`'s turn commits `a.txt` in each,
/// then ends `Done.`; the run once `a` waits on its approval.
async fn waiting(s: &StepWorld, flow: Value) -> FlowRun {
    waiting_since(s, flow).await.0
}

/// [`waiting`], and the run's tips in both repositories as they were before `a`'s turn
/// ended: anything merged from then on moves them.
async fn waiting_since(s: &StepWorld, flow: Value) -> (FlowRun, Vec<(String, String, String)>) {
    s.turn_pending();
    let run = s.start_flow_in(flow, &["shop-api"]).await;
    for name in BOTH {
        s.commit_in_step(&run, "a", name, "a.txt", "from a\n").await;
    }
    let before = s.run_tips(&run, &BOTH);
    s.turn_now("Done.").await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    (run, before)
}

/// How many merge commits of `a` the run's branch of `name` has.
fn merges_of_a(s: &StepWorld, run: &FlowRun, name: &str) -> usize {
    s.git_in_run_copy(run, name, &["log", "--format=%s"])
        .lines()
        .filter(|l| *l == MERGE_A)
        .count()
}

/// Nothing of `a` reached the run's branch, and `a`'s own branch keeps its
/// commit, in both repositories.
fn nothing_merged(s: &StepWorld, run: &FlowRun, before: &[(String, String, String)]) {
    assert_eq!(s.run_tips(run, &BOTH), before);
    for name in BOTH {
        assert_eq!(merges_of_a(s, run, name), 0, "{name}");
        assert!(!s.merging_in_run_copy(run, name), "{name}");
        let kept = s.git_in_run_copy(
            run,
            name,
            &["log", "--format=%s", "intent/show-hometowns--a"],
        );
        assert!(kept.lines().any(|l| l == "a.txt"), "{name}");
    }
}

#[tokio::test]
async fn an_approval_is_decided_over_http() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let b = with_policy(agent("b"), json!({"retry": {"maxAttempts": 2}}));
    let run = waiting(
        &s,
        flow(
            vec![trigger("t"), approved(agent("a")), b],
            vec![seq("t", "a"), seq("a", "b")],
        ),
    )
    .await;
    let id = run.id;
    let (status, body) = call(&app, Method::GET, &format!("/v1/flow-runs/{id}"), None).await;
    assert_eq!(status, 200);
    let approval = &body["steps"][1]["approval"];
    assert_eq!(approval["role"], json!("tech-lead"));
    assert_eq!(approval["fields"], json!(["notes"]));
    assert!(
        approval["since"].is_string() && approval["deadline"].is_string(),
        "{approval}"
    );
    s.turn_fails("broke");
    s.turn("Done.");
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/flow-runs/{id}/steps/a/decision"),
        Some(json!({"decision": "approve", "steering": {"notes": "keep the API stable"}})),
    )
    .await;
    assert_eq!((status, &body["state"]), (200, &json!("running")), "{body}");
    s.until_run(&run, |r| r.state == RunState::Done).await;
    let requests = s.requests(3).await;
    for prompt in [&requests[1].prompt, &requests[2].prompt] {
        assert!(
            prompt.ends_with("\n\nGuidance from the person: notes: keep the API stable"),
            "{prompt}"
        );
    }
    assert!(requests[2]
        .prompt
        .starts_with("Your last attempt at this step"));
}

#[tokio::test]
async fn a_decision_s_refusals_over_http() {
    let s = world().await;
    let app = app_with_runs(&s).await;
    let run = waiting(&s, a_then_b()).await;
    let path = format!("/v1/flow-runs/{}/steps/a/decision", run.id);
    let long = "x".repeat(4001);
    for (body, want_status, want) in [
        (
            json!({"decision": "approve", "steering": {"size": "small"}}),
            400,
            json!({"error": "invalid_steering", "message": "a asks for no size."}),
        ),
        (
            json!({"decision": "approve", "steering": {"notes": long}}),
            400,
            json!({"error": "steering_too_long",
                "message": "The guidance is at most 4,000 characters in all."}),
        ),
    ] {
        let (status, got) = call(&app, Method::POST, &path, Some(body)).await;
        assert_eq!((status, got), (want_status, want));
    }
    let other = format!("/v1/flow-runs/{}/steps/b/decision", run.id);
    let (status, got) = call(
        &app,
        Method::POST,
        &other,
        Some(json!({"decision": "approve"})),
    )
    .await;
    assert_eq!(
        (status, got),
        (
            409,
            json!({"error": "no_decision_pending", "message": "No decision is waiting on b."})
        )
    );
}

#[tokio::test]
async fn a_rejected_step_s_work_is_not_in_the_run_s_branch() {
    let s = world().await;
    let (run, before) = waiting_since(&s, a_then_b()).await;
    s.turn_pending(); // b's
    s.runs
        .decide(run.id, "a", decision(StepDecision::Reject, &[]))
        .await
        .must();
    s.until_run(&run, |r| r.steps[1].state == StepState::Done)
        .await;
    s.queues_drained().await;
    nothing_merged(&s, &run, &before);
    let agent = s.agent_of(&run, "a").await;
    let agents = s.fx.store.list_agents(false).await.must();
    assert!(agents.iter().any(|a| a.id == agent), "a's agent is open");
}

#[tokio::test]
async fn a_reject_at_the_deadline_merges_nothing() {
    let s = world().await;
    let (run, before) = waiting_since(&s, a_then_b()).await;
    s.turn_pending(); // b's
    s.clock.advance(TimeDelta::hours(24));
    s.runs.fire_due().await;
    let read = s
        .until_run(&run, |r| r.steps[1].state == StepState::Done)
        .await;
    assert_eq!(
        read.steps[1].output_preview.as_deref(),
        Some("No one decided within 24 hours.")
    );
    s.queues_drained().await;
    nothing_merged(&s, &run, &before);
}

#[tokio::test]
async fn an_approved_step_is_merged_after_the_decision() {
    let s = world().await;
    s.turn_pending();
    let run = s.start_flow_in(a_then_b(), &["shop-api"]).await;
    s.agent_of(&run, "a").await;
    let before = s.run_tips(&run, &BOTH);
    for name in BOTH {
        s.commit_in_step(&run, "a", name, "a.txt", "from a\n").await;
    }
    s.turn_now("Done.").await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    s.queues_drained().await;
    assert_eq!(s.run_tips(&run, &BOTH), before);
    s.turn_pending(); // b's
    s.runs
        .decide(run.id, "a", decision(StepDecision::Approve, &[]))
        .await
        .must();
    let read = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(read.steps[1].state, StepState::Done);
    for name in BOTH {
        assert_eq!(merges_of_a(&s, &run, name), 1, "{name}");
        assert!(s.exists_in_run_copy(&run, name, "a.txt"), "{name}");
    }
}

#[tokio::test]
async fn a_conflict_after_an_approval_waits_on_the_person() {
    let s = world().await;
    let run = waiting(&s, a_then_b()).await;
    let copy = s.copy(run.intent_id, "shop-web");
    std::fs::write(copy.join("a.txt"), "from the run\n").must();
    scratch_git(&copy, &["add", "a.txt"]);
    scratch_git(&copy, &["commit", "-q", "-m", "another step's"]);
    s.runs
        .decide(run.id, "a", decision(StepDecision::Approve, &[]))
        .await
        .must();
    let held = s
        .until_run(&run, |r| {
            r.needs_you
                .first()
                .is_some_and(|n| n.reason == NeedsYouReason::MergeConflict)
        })
        .await;
    assert_eq!(
        held.needs_you[0].message,
        "a could not be merged into intent/show-hometowns in shop-web: the same lines changed in another step."
    );
    assert_eq!(held.steps[1].state, StepState::NeedsYou);
    let row =
        s.fx.store
            .stored_run(run.id)
            .await
            .must()
            .must()
            .steps
            .into_iter()
            .find(|r| r.step_id == "a")
            .must();
    assert_eq!(row.output_text.as_deref(), Some("Done."));
    scratch_git(
        &copy,
        &[
            "merge",
            "-q",
            "-X",
            "theirs",
            "--no-edit",
            "intent/show-hometowns--a",
        ],
    );
    // The merge stopped at shop-web's conflict: shop-api's is the person's too.
    let api = s.copy(run.intent_id, "shop-api");
    scratch_git(
        &api,
        &["merge", "-q", "--no-edit", "intent/show-hometowns--a"],
    );
    s.turn_pending(); // b's
    s.runs
        .step_merge(run.id, "a", MergeHow::MergedByMe)
        .await
        .must();
    let done = s
        .until_run(&run, |r| r.steps[1].state == StepState::Done)
        .await;
    assert_eq!(done.steps[1].output_preview.as_deref(), Some("Done."));
}

#[tokio::test]
async fn a_restart_between_approve_and_merge_merges_once() {
    let s = world().await;
    let run = waiting(&s, a_then_b()).await;
    let held = s.fx.agents.hold_git_lock(&s.web).await;
    s.runs
        .decide(run.id, "a", decision(StepDecision::Approve, &[]))
        .await
        .must();
    tokio::time::timeout(Duration::from_secs(10), async {
        while s.fx.agents.git_lock_waits() < 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the merge did not wait on the repository's lock"));
    s.stop_daemon();
    s.turn_pending(); // b's
    let again = s.restart(false).await;
    let done = again
        .until_run(&run, |r| r.steps[1].state == StepState::Done)
        .await;
    assert_eq!(done.steps[1].output_preview.as_deref(), Some("Done."));
    drop(held);
    s.queues_drained().await;
    again.queues_drained().await;
    for name in BOTH {
        assert_eq!(merges_of_a(&s, &run, name), 1, "{name}");
    }
    again.runs.recover().await.must();
    again.queues_drained().await;
    for name in BOTH {
        assert_eq!(merges_of_a(&s, &run, name), 1, "{name}");
    }
}

#[tokio::test]
async fn a_send_back_after_a_reject_builds_on_the_rejected_commits() {
    let s = world().await;
    let a = approved(agent("a"));
    let run = waiting(
        &s,
        flow(
            vec![trigger("t"), a, agent("b")],
            vec![
                seq("t", "a"),
                seq("a", "b"),
                reject("a", "a", Some(2), None),
            ],
        ),
    )
    .await;
    s.turn_pending(); // a's attempt 2
    s.runs
        .decide(
            run.id,
            "a",
            decision(StepDecision::Reject, &[("notes", "add b")]),
        )
        .await
        .must();
    s.until_run(&run, |r| r.steps[1].attempt == 2).await;
    s.requests(2).await;
    let step = s.step_of(&run, "a").await;
    for name in BOTH {
        assert!(s.copy(step, name).join("a.txt").exists(), "{name}");
        s.commit_in_step(&run, "a", name, "b.txt", "from a again\n")
            .await;
    }
    s.turn_now("Done again.").await;
    s.until_run(&run, |r| {
        r.state == RunState::NeedsYou && r.steps[1].attempt == 2
    })
    .await;
    s.turn_pending(); // b's
    s.runs
        .decide(run.id, "a", decision(StepDecision::Approve, &[]))
        .await
        .must();
    s.until_run(&run, |r| r.steps[1].state == StepState::Done)
        .await;
    for name in BOTH {
        assert_eq!(merges_of_a(&s, &run, name), 1, "{name}");
        assert!(s.exists_in_run_copy(&run, name, "a.txt"), "{name}");
        assert!(s.exists_in_run_copy(&run, name, "b.txt"), "{name}");
    }
}

#[tokio::test]
async fn a_chat_turn_while_an_approval_waits_changes_nothing() {
    let s = world().await;
    let run = waiting(&s, a_then_b()).await;
    let before = s.run(&run).await;
    let tips = s.run_tips(&run, &BOTH);
    let agent = s.agent_of(&run, "a").await;
    s.turn("More.");
    s.say_in_chat(&run, "a", "One more thing.").await;
    assert_eq!(s.requests(2).await.len(), 2, "the chat's turn ran");
    s.until_idle(agent).await;
    s.queues_drained().await;
    let after = s.run(&run).await;
    assert_eq!(after.state, RunState::NeedsYou);
    assert_eq!(after.needs_you, before.needs_you);
    assert_eq!(after.steps[1].approval, before.steps[1].approval);
    let row =
        s.fx.store
            .stored_run(run.id)
            .await
            .must()
            .must()
            .steps
            .into_iter()
            .find(|r| r.step_id == "a")
            .must();
    assert_eq!(row.output_text.as_deref(), Some("Done."));
    assert_eq!(s.run_tips(&run, &BOTH), tips);
    assert!(after.steps[2].attempts.is_empty(), "b never started");
}

/// Approves `a` of `run`, which waits on its approval, then waits for the run to fail:
/// `a`'s error, the run read then.
async fn approved_then_refused(s: &StepWorld, run: &FlowRun) -> FlowRun {
    s.runs
        .decide(run.id, "a", decision(StepDecision::Approve, &[]))
        .await
        .must();
    let failed = s.until_run(run, |r| r.state == RunState::Failed).await;
    assert_eq!(failed.steps[1].state, StepState::Failed);
    assert_eq!(failed.steps[1].error_name.as_deref(), Some("MergeRefused"));
    failed
}

/// Writes `at` as the time every copy of the step intent `step` was made: a time that
/// is not one makes its copies unreadable.
async fn set_created(s: &StepWorld, step: helmsmith_protocol::ids::IntentId, at: &str) {
    sqlx::query("UPDATE working_copies SET created_at = ? WHERE intent_id = ?")
        .bind(at)
        .bind(step.to_string())
        .execute(s.fx.store.writer())
        .await
        .must();
}

/// After a refused merge put right, Retry merges `a` into both repositories with
/// no new turn.
async fn retried_merges(s: &StepWorld, run: &FlowRun) {
    s.turn_pending(); // b's
    s.runs.retry(run.id, "a").await.must();
    let after = s
        .until_run(run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (after.steps[1].attempt, after.steps[1].state),
        (2, StepState::Done)
    );
    for name in BOTH {
        assert_eq!(merges_of_a(s, run, name), 1, "{name}");
    }
    s.requests(2).await;
    assert_eq!(s.fx.harness.requests().len(), 2, "a's turn and b's only");
}

#[tokio::test]
async fn a_merge_that_cannot_read_the_store_is_refused_and_retried() {
    let s = world().await;
    let (run, before) = waiting_since(&s, a_then_b()).await;
    let step = s.step_of(&run, "a").await;
    let kept: String =
        sqlx::query_scalar("SELECT created_at FROM working_copies WHERE intent_id = ? LIMIT 1")
            .bind(step.to_string())
            .fetch_one(s.fx.store.writer())
            .await
            .must();
    set_created(&s, step, "not a time").await;
    let failed = approved_then_refused(&s, &run).await;
    assert_eq!(
        failed.steps[1].error_message.as_deref(),
        Some("a's working copies could not be read, so it was not merged.")
    );
    s.queues_drained().await;
    nothing_merged(&s, &run, &before);
    set_created(&s, step, &kept).await;
    retried_merges(&s, &run).await;
}

#[tokio::test]
async fn a_merge_that_cannot_read_git_is_refused_and_retried() {
    let s = world().await;
    let (run, before) = waiting_since(&s, a_then_b()).await;
    let git = s.web.path.join(".git");
    let away = s.web.path.join(".git-away");
    std::fs::rename(&git, &away).must();
    let failed = approved_then_refused(&s, &run).await;
    assert_eq!(
        failed.steps[1].error_message.as_deref(),
        Some("shop-web could not be read, so a was not merged.")
    );
    s.queues_drained().await;
    std::fs::rename(&away, &git).must();
    nothing_merged(&s, &run, &before);
    retried_merges(&s, &run).await;
}

#[tokio::test]
async fn a_step_branch_that_is_gone_is_not_merged() {
    let s = world().await;
    let (run, before) = waiting_since(&s, a_then_b()).await;
    let branch = "refs/heads/intent/show-hometowns--a";
    let tip = scratch_git(&s.web.path, &["rev-parse", branch])
        .trim()
        .to_owned();
    scratch_git(&s.web.path, &["update-ref", "-d", branch]);
    let failed = approved_then_refused(&s, &run).await;
    assert_eq!(
        failed.steps[1].error_message.as_deref(),
        Some("a's branch in shop-web is gone, so it was not merged.")
    );
    s.queues_drained().await;
    assert_eq!(s.run_tips(&run, &BOTH), before);
    scratch_git(&s.web.path, &["update-ref", branch, &tip]);
    retried_merges(&s, &run).await;
}

#[tokio::test]
async fn a_merge_asked_while_an_approval_waits_merges_nothing() {
    use helmsmith_flows_service::engine::{StepAction, StepRunner};
    let s = world().await;
    let (run, before) = waiting_since(&s, a_then_b()).await;
    let runner = s.steps.clone().must();
    runner
        .act(run.id, "a", 1, StepAction::MergeWork)
        .await
        .unwrap_or_else(|e| panic!("refused: {}", e.message));
    s.queues_drained().await;
    nothing_merged(&s, &run, &before);
    let after = s.run(&run).await;
    assert_eq!(
        (after.steps[1].state, after.needs_you[0].reason),
        (StepState::NeedsYou, NeedsYouReason::Approval)
    );
}
