//! A run's end: a done run closes the step agents whose work is merged, with
//! a line in their chats, removes their clean copies and resolves its step
//! intents; a stopped run resolves them and keeps every agent; a failed one
//! keeps everything until its intent is resolved. Over the daemon's services,
//! the fake harness and the test's own scratch repositories.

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
use helmsmith_protocol::flow_run::{FlowRun, RunState, StepState};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::messages::MessageRows;
use serde_json::json;

use common::scratch_git;

const CLOSED_LINE: &str = "Closed when the flow ended: its work is on intent/show-hometowns.";

async fn world() -> StepWorld {
    let s = StepWorld::with_steps().await;
    s.identity("shop-web");
    s.origin("shop-web");
    s
}

/// `t → a → b`.
fn a_then_b() -> serde_json::Value {
    flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    )
}

/// Each of `steps` commits `<step>.txt` in its copy, then ends `Done.`.
async fn both_merged(s: &StepWorld, run: &FlowRun, steps: &[&str]) {
    for step in steps {
        s.agent_of(run, step).await;
        s.commit_in_step(run, step, "shop-web", &format!("{step}.txt"), "made\n")
            .await;
        s.turn_now("Done.").await;
    }
}

/// The step intent of `run`'s `step`, once it is `state`, within 10 s.
async fn until_intent(s: &StepWorld, run: &FlowRun, step: &str, state: IntentState) -> IntentId {
    let id = s.step_of(run, step).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while s.fx.intents.get(id).await.must().state != state {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{step}'s step intent did not become {state:?} within 10 s"));
    id
}

async fn is_open(s: &StepWorld, agent: AgentId) -> bool {
    s.fx.store
        .list_agents(false)
        .await
        .must()
        .iter()
        .any(|a| a.id == agent)
}

async fn last_line(s: &StepWorld, agent: AgentId) -> String {
    s.fx.store
        .list_messages(agent, 0, 1000)
        .await
        .must()
        .last()
        .map(|m| m.text.clone())
        .unwrap_or_default()
}

async fn has_line(s: &StepWorld, agent: AgentId, line: &str) -> bool {
    s.fx.store
        .list_messages(agent, 0, 1000)
        .await
        .must()
        .iter()
        .any(|m| m.text == line)
}

#[tokio::test]
async fn a_done_run_closes_merged_agents_and_resolves_its_step_intents() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    both_merged(&s, &run, &["a", "b"]).await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    for step in ["a", "b"] {
        let intent = until_intent(&s, &run, step, IntentState::Resolved).await;
        let agent = s.agent_of(&run, step).await;
        assert!(!is_open(&s, agent).await, "{step}'s agent is closed");
        assert_eq!(last_line(&s, agent).await, CLOSED_LINE);
        let copies = s.fx.intents.unit_copies(intent).await.must();
        assert!(
            !copies.is_empty() && copies.iter().all(|c| c.removed),
            "{step}"
        );
        let branch = format!("refs/heads/intent/show-hometowns--{step}");
        assert_eq!(
            flows_support::scratch_git_exit(
                &s.web.path,
                &["rev-parse", "--verify", "--quiet", &branch]
            ),
            0,
            "{step}'s branch is kept"
        );
    }
    assert_eq!(
        s.fx.intents.get(run.intent_id).await.must().state,
        IntentState::Sent
    );
    // The runner keeps nothing of the ended run's attempts.
    assert_eq!(s.steps.clone().must().kept_of(run.id), (0, 0));
}

#[tokio::test]
async fn an_agent_with_work_not_merged_stays_open() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    s.agent_of(&run, "a").await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "made\n")
        .await;
    let a_step = s.step_of(&run, "a").await;
    std::fs::write(s.copy(a_step, "shop-web").join("left.txt"), "left\n").must();
    s.turn_now("Done.").await;
    both_merged(&s, &run, &["b"]).await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    until_intent(&s, &run, "a", IntentState::Resolved).await;
    until_intent(&s, &run, "b", IntentState::Resolved).await;
    let a = s.agent_of(&run, "a").await;
    let b = s.agent_of(&run, "b").await;
    assert!(is_open(&s, a).await, "a's agent has work not merged");
    assert!(!has_line(&s, a, CLOSED_LINE).await);
    assert!(!is_open(&s, b).await);
    assert!(s.copy(a_step, "shop-web").join("left.txt").exists());
}

#[tokio::test]
async fn after_a_failure_every_agent_stays_open_and_retry_still_works() {
    let s = world().await;
    s.turn_fails("broke");
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.until_run(&run, |r| r.state == RunState::Failed).await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    s.queues_drained().await;
    let step = s.step_of(&run, "a").await;
    assert!(is_open(&s, agent).await);
    assert_ne!(
        s.fx.intents.get(step).await.must().state,
        IntentState::Resolved
    );
    assert_eq!(s.steps.clone().must().kept_of(run.id), (0, 0));
    s.turn_fails("broke again");
    s.runs.retry(run.id, "a").await.must();
    assert_eq!(
        s.requests(2).await.len(),
        2,
        "the retry sent its agent a turn"
    );
    s.until_run(&run, |r| {
        r.state == RunState::Failed && r.steps[1].attempt == 2
    })
    .await;
    s.until_idle(agent).await;
    s.queues_drained().await;
    assert_ne!(
        s.fx.intents.get(step).await.must().state,
        IntentState::Resolved
    );
    s.fx.intents.resolve(run.intent_id).await.must();
    until_intent(&s, &run, "a", IntentState::Resolved).await;
    assert!(is_open(&s, agent).await);
    assert!(!has_line(&s, agent, CLOSED_LINE).await);
}

#[tokio::test]
async fn after_a_stop_the_step_intents_are_resolved_and_the_agents_stay_open() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    both_merged(&s, &run, &["a"]).await;
    s.until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    let b = s.agent_of(&run, "b").await;
    s.requests(2).await;
    s.runs.stop(run.id).await.must();
    s.until_run(&run, |r| r.state == RunState::Stopped).await;
    s.until_idle(b).await;
    assert!(has_line(&s, b, "The flow stopped this step.").await);
    for step in ["a", "b"] {
        let intent = until_intent(&s, &run, step, IntentState::Resolved).await;
        let agent = s.agent_of(&run, step).await;
        assert!(is_open(&s, agent).await, "{step}'s agent stays open");
        assert!(!has_line(&s, agent, CLOSED_LINE).await);
        let copies = s.fx.intents.unit_copies(intent).await.must();
        assert!(copies.iter().all(|c| !c.removed), "{step}'s copies stay");
    }
}

#[tokio::test]
async fn a_step_continued_past_its_error_keeps_its_agent_and_work() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending();
    let b = with_policy(agent("b"), json!({"onError": "continue"}));
    let run = s
        .start_flow(flow(
            vec![trigger("t"), agent("a"), b],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    both_merged(&s, &run, &["a"]).await;
    s.agent_of(&run, "b").await;
    s.commit_in_step(&run, "b", "shop-web", "same.txt", "from b\n")
        .await;
    let copy = s.copy(run.intent_id, "shop-web");
    std::fs::write(copy.join("same.txt"), "from the run\n").must();
    scratch_git(&copy, &["add", "same.txt"]);
    scratch_git(&copy, &["commit", "-q", "-m", "another step's"]);
    s.turn_now("Done.").await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    until_intent(&s, &run, "a", IntentState::Resolved).await;
    let b_step = until_intent(&s, &run, "b", IntentState::Resolved).await;
    let a = s.agent_of(&run, "a").await;
    let b = s.agent_of(&run, "b").await;
    assert_eq!(last_line(&s, a).await, CLOSED_LINE);
    assert!(!is_open(&s, a).await);
    assert!(is_open(&s, b).await);
    let copies = s.fx.intents.unit_copies(b_step).await.must();
    assert!(copies.iter().all(|c| !c.removed));
    assert!(s
        .git_in_run_copy(
            &run,
            "shop-web",
            &["log", "--format=%s", "intent/show-hometowns--b"]
        )
        .lines()
        .any(|l| l == "same.txt"));
}
