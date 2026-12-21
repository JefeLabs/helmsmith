//! A flow's agent steps run by the daemon's step runner: each a step intent whose agent
//! is told its part, sent through the queue, its model chosen from the step, and refused
//! before its turn when the run cannot merge its work. Over the daemon's services and the
//! fake harness; git runs only in the test's own repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flow_steps.rs"]
mod flow_steps;
#[path = "common/flows.rs"]
mod flows_support;

use std::time::Duration;

use flow_runs::*;
use flow_steps::StepWorld;
use flows_support::Must;
use helmsmith_flows_service::engine::{StepEvent, StepExit};
use helmsmith_protocol::agent::Effort;
use helmsmith_protocol::flow_run::{FlowRun, RunState, StepState};
use helmsmith_protocol::intent::{AgentDefaults, IntentState};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use serde_json::{json, Value};

use common::scratch_git;

/// Ten seconds: the bound of every wait on something already due.
const WITHIN: Duration = Duration::from_secs(10);

/// An agent step `id` of Claude Code as a Builder, its agent's own members `more` added.
fn agent_with(id: &str, more: Value) -> Value {
    let mut step = agent(id);
    if let (Some(def), Some(more)) = (
        step["config"]["agent"].as_object_mut(),
        more.as_object().cloned(),
    ) {
        def.extend(more);
    }
    step
}

/// The queue limit 1, and another agent's turn held open on it.
async fn one_slot_taken(s: &StepWorld) -> helmsmith_protocol::ids::AgentId {
    s.fx.intents
        .set_agent_defaults(AgentDefaults {
            queue_limit: Some(1),
            ..AgentDefaults::default()
        })
        .await
        .must();
    s.turn_pending();
    let other = s.fx.agents.create_agent(s.web.id).await.must();
    s.fx.agents.send_message(other.id, "go".into()).await.must();
    s.fx.first_request().await;
    other.id
}

/// Ends the other agent's held turn and runs a pass of the queue.
async fn slot_freed(s: &StepWorld, other: helmsmith_protocol::ids::AgentId) {
    s.turn_now("Done elsewhere.").await;
    tokio::time::timeout(WITHIN, async {
        while s.fx.agents.turn_in_flight(other) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the other turn did not end within 10 s"));
    s.scheduler().run_pass().await;
}

/// Reports that `step`'s attempt 1 succeeded with `text`, as a test does for a step it
/// holds.
async fn report_done(s: &StepWorld, run: &FlowRun, step: &str, text: &str) {
    let exit = StepEvent::Exited(StepExit::Success {
        output: text.to_owned(),
    });
    tokio::time::timeout(WITHIN, s.runs.exits().report(run.id, step, 1, exit))
        .await
        .unwrap_or_else(|_| panic!("the report did not return within 10 s"))
        .must();
}

#[tokio::test]
async fn an_agent_step_starts_a_step_intent_whose_agent_is_told_its_part() {
    let s = StepWorld::with_steps().await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.turn_pending(); // the agent's turn waits
    let run = s.runs.start(intent, s.request("demo")).await.must();
    let step = s.wait_step_intent(intent, "a").await;
    let made = s.fx.intents.get(step).await.must();
    assert_eq!(
        (
            made.state,
            made.flow_step_origin().map(|o| o.node_id.as_str())
        ),
        (IntentState::Sent, Some("a"))
    );
    let request = s.fx.first_request().await;
    assert!(
        request
            .prompt
            .starts_with("Your part: Builder.\n\n# Show applicants' hometowns"),
        "{}",
        request.prompt
    );
    let append = request.system_prompt_append.as_deref().must();
    assert!(append.contains(
        "You are one of several agents working on parts of the intent \"Show applicants' hometowns\", in the flow demo."
    ));
    assert!(append.contains("Run git inside a repository's folder. You are one of several"));
    let after = s.until_run(&run, |r| r.steps[1].agent_id.is_some()).await;
    let row = after.steps[1].clone();
    assert_eq!((row.intent_id, row.agent_id), (Some(step), made.agent_id));
    assert_eq!(row.state, StepState::Running);
    assert_eq!(s.fx.harness.requests().len(), 1);
}

#[tokio::test]
async fn a_step_the_queue_holds_waits_running_with_its_intent_queued() {
    let s = StepWorld::with_steps().await;
    let other = one_slot_taken(&s).await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let step = s.wait_step_intent(run.intent_id, "a").await;
    let waiting = s.until_run(&run, |r| r.steps[1].intent_id.is_some()).await;
    assert_eq!(waiting.steps[1].state, StepState::Running);
    assert_eq!(
        s.fx.intents.get(step).await.must().state,
        IntentState::Queued
    );
    assert_eq!(s.fx.harness.requests().len(), 1, "only the other turn ran");
    slot_freed(&s, other).await;
    let started = s.fx.intents.get(step).await.must();
    assert_eq!(started.state, IntentState::Sent);
    s.until_run(&run, |r| r.steps[1].agent_id == started.agent_id)
        .await;
    assert_eq!(s.requests(2).await.len(), 2);
}

#[tokio::test]
async fn a_model_from_accepts_is_the_first_the_program_offers() {
    let s = StepWorld::with_steps().await;
    s.offers(&["claude-sonnet-4-6"]);
    s.turn_pending();
    let a = agent_with(
        "a",
        json!({"accepts": ["openai:gpt-x", "anthropic:claude-sonnet-4-6"]}),
    );
    s.start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    assert_eq!(
        s.fx.first_request().await.model.as_deref(),
        Some("claude-sonnet-4-6")
    );
    // A binding of another program's provider only: refused before any turn.
    let s = StepWorld::with_steps().await;
    s.offers(&["claude-sonnet-4-6"]);
    let a = agent_with("a", json!({"accepts": ["google:gemini-x"]}));
    let run = s
        .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (
            failed.steps[1].state,
            failed.steps[1].error_name.as_deref(),
            failed.steps[1].error_message.as_deref()
        ),
        (
            StepState::Failed,
            Some("StartRefused"),
            Some("a accepts no model Claude Code offers here.")
        )
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn config_model_and_effort_override_accepts() {
    let s = StepWorld::with_steps().await;
    s.offers(&["claude-sonnet-4-6", "claude-opus-4-6"]);
    s.turn_pending();
    let a = agent_with(
        "a",
        json!({"accepts": ["anthropic:claude-sonnet-4-6"],
            "config": {"model": "claude-opus-4-6", "effort": "high"}}),
    );
    let run = s
        .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    let first = s.fx.first_request().await;
    assert_eq!(
        (first.model.as_deref(), first.effort),
        (Some("claude-opus-4-6"), Some(Effort::High))
    );
    let row = s.until_run(&run, |r| r.steps[1].agent_id.is_some()).await;
    let agent =
        s.fx.store
            .get_agent(row.steps[1].agent_id.must())
            .await
            .must()
            .must();
    assert_eq!(agent.model.as_deref(), Some("claude-opus-4-6"));
}

#[tokio::test]
async fn a_brief_for_a_step_that_moved_on_is_withdrawn() {
    let s = StepWorld::with_steps().await;
    let other = one_slot_taken(&s).await;
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let step = s.wait_step_intent(run.intent_id, "a").await;
    s.runs.stop(run.id).await.must();
    slot_freed(&s, other).await;
    let left = s.fx.intents.get(step).await.must();
    assert_eq!((left.state, left.agent_id), (IntentState::Complete, None));
    assert_eq!(s.fx.harness.requests().len(), 1, "only the other turn ran");
}

#[tokio::test]
async fn a_queued_step_whose_start_fails_routes_its_error_edge_and_the_queue_goes_on() {
    tokio::time::timeout(WITHIN, async {
        let s = StepWorld::with_steps().await;
        s.offers(&["claude-sonnet-4-6"]);
        let other = one_slot_taken(&s).await;
        // `a` fails at its start, once the queue starts it: no model it accepts.
        let a = agent_with("a", json!({"accepts": ["google:gemini-x"]}));
        let run = s
            .start_flow(flow(
                vec![trigger("t"), a, agent("fix")],
                vec![seq("t", "a"), error_edge("a", "fix", &["StartRefused"])],
            ))
            .await;
        let step = s.wait_step_intent(run.intent_id, "a").await;
        assert_eq!(
            s.fx.intents.get(step).await.must().state,
            IntentState::Queued
        );
        s.turn_pending(); // fix's turn
        slot_freed(&s, other).await;
        let routed = s.until_run(&run, |r| r.steps[2].agent_id.is_some()).await;
        assert_eq!(
            (
                routed.steps[1].state,
                routed.steps[1].error_name.as_deref(),
                routed.steps[1].error_message.as_deref()
            ),
            (
                StepState::Failed,
                Some("StartRefused"),
                Some("a accepts no model Claude Code offers here.")
            )
        );
        assert_eq!(routed.steps[2].state, StepState::Running);
        let fix = s.requests(2).await[1].clone();
        assert!(
            fix.prompt.starts_with("Your part: Builder."),
            "{}",
            fix.prompt
        );
        // The queue goes on: an unrelated intent sent now starts.
        s.turn_now("Fixed.").await;
        let fix_agent = routed.steps[2].agent_id.must();
        while s.fx.agents.turn_in_flight(fix_agent) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let unrelated = s.complete_intent_as(&[], "unrelated-work").await;
        s.turn("Done.");
        let sent = s.fx.intents.send(unrelated).await.must();
        assert_eq!(sent.state, IntentState::Sent);
        assert_eq!(s.requests(3).await.len(), 3);
    })
    .await
    .unwrap_or_else(|_| panic!("the queue and the run did not go on within 10 s"));
}

/// The repository's `HEAD` commit, committed again as a gitlink at `nested` in `copy`.
fn commit_gitlink(copy: &std::path::Path) {
    let head = scratch_git(copy, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{},nested", head.trim());
    scratch_git(copy, &["update-index", "--add", "--cacheinfo", &entry]);
    scratch_git(copy, &["commit", "-q", "-m", "a nested repository"]);
}

#[tokio::test]
async fn a_step_in_a_repository_with_a_nested_repository_is_refused_before_its_turn() {
    let s = StepWorld::with_steps().await;
    s.turn_pending(); // b's turn, held
    let run = s
        .start_flow(flow(
            vec![trigger("t"), agent("b"), agent("a")],
            vec![seq("t", "b"), seq("b", "a")],
        ))
        .await;
    s.wait_step_intent(run.intent_id, "b").await;
    commit_gitlink(&s.copy(run.intent_id, "shop-web"));
    report_done(&s, &run, "b", "Done.").await;
    let failed = s
        .until_run(&run, |r| r.steps[2].state == StepState::Failed)
        .await;
    assert_eq!(
        (
            failed.steps[2].error_name.as_deref(),
            failed.steps[2].error_message.as_deref()
        ),
        (
            Some("StartRefused"),
            Some("a cannot run here: shop-web holds a nested repository, so its work could not be merged.")
        )
    );
    let run_id = s.run_of(run.intent_id).await;
    assert!(s
        .fx
        .intents
        .step_intent(run.intent_id, run_id, "a")
        .await
        .must()
        .is_none());
    assert_eq!(s.fx.harness.requests().len(), 1, "b's turn only");
}

#[tokio::test]
async fn a_run_whose_copies_are_unreadable_refuses_its_step() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(
            vec![trigger("t"), agent("b"), agent("a")],
            vec![seq("t", "b"), seq("b", "a")],
        ))
        .await;
    s.wait_step_intent(run.intent_id, "b").await;
    sqlx::query("DELETE FROM working_copies WHERE intent_id = ?")
        .bind(run.intent_id.to_string())
        .execute(s.fx.store.writer())
        .await
        .must();
    report_done(&s, &run, "b", "Done.").await;
    let failed = s
        .until_run(&run, |r| r.steps[2].state == StepState::Failed)
        .await;
    assert_eq!(
        (
            failed.steps[2].error_name.as_deref(),
            failed.steps[2].error_message.as_deref()
        ),
        (
            Some("StartRefused"),
            Some("a found no working copy of this run to start from.")
        )
    );
    assert_eq!(s.fx.harness.requests().len(), 1, "b's turn only");
}
