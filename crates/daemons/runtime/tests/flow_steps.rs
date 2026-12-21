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

use chrono::TimeDelta;
use flow_runs::*;
use flow_steps::StepWorld;
use flows_support::Must;
use helmsmith_contracts::agent::HarnessEvent;
use helmsmith_flows_service::engine::{StepEvent, StepExit};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_kernel::clock::WallClock;
use helmsmith_protocol::agent::Effort;
use helmsmith_protocol::agent::{AgentState, Role};
use helmsmith_protocol::flow_run::{FlowRun, RunState, StepState};
use helmsmith_protocol::flow_run::{NeedsYouItem, NeedsYouReason};
use helmsmith_protocol::intent::{AgentDefaults, IntentState};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::messages::MessageRows;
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

/// The step intent `id` once it is resolved, within 10 s.
async fn until_resolved(
    s: &StepWorld,
    id: helmsmith_protocol::ids::IntentId,
) -> helmsmith_protocol::intent::Intent {
    tokio::time::timeout(WITHIN, async {
        loop {
            let read = s.fx.intents.get(id).await.must();
            if read.state == IntentState::Resolved {
                return read;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the step intent was not resolved within 10 s"))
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
    // Withdrawn, never started; then resolved with its stopped run.
    let left = until_resolved(&s, step).await;
    assert_eq!(left.agent_id, None);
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

// ---- a step's end

/// `t → a → b`.
fn a_then_b() -> Value {
    flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    )
}

#[tokio::test]
async fn a_turn_that_ends_with_a_needs_you_line_waits_on_the_person() {
    let s = StepWorld::with_steps().await;
    s.turn("Half done.\n\nNEEDS YOU: Red or blue?");
    let run = s.start_flow(a_then_b()).await;
    let waiting = s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    assert_eq!(
        waiting.needs_you,
        [NeedsYouItem {
            step: "a".into(),
            reason: NeedsYouReason::Agent,
            message: "Red or blue?".into()
        }]
    );
    assert_eq!(waiting.steps[2].state, StepState::Waiting);
    s.turn("Blue it is. Done.");
    s.say_in_chat(&run, "a", "Blue.").await; // the person's own message
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        after.steps[1].output_preview.as_deref(),
        Some("Blue it is. Done.")
    );
    assert_eq!(after.steps[1].attempt, 1);
    assert_eq!(s.requests(2).await.len(), 2);
}

#[tokio::test]
async fn a_turn_without_the_line_ends_the_step_with_its_last_reply() {
    let s = StepWorld::with_steps().await;
    s.fx.harness.push_turn(vec![
        HarnessEvent::ToolUse {
            name: "Read".into(),
            summary: "a.txt".into(),
        },
        HarnessEvent::AssistantText {
            text: "Made it.".into(),
        },
        HarnessEvent::TurnCompleted {
            session_id: "s".into(),
            is_error: false,
            result_text: None,
        },
    ]);
    s.turn_pending(); // b's turn
    let run = s.start_flow(a_then_b()).await;
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (
            after.steps[1].state,
            after.steps[1].output_preview.as_deref()
        ),
        (StepState::Done, Some("Made it."))
    );
    let b = s.requests(2).await[1].prompt.clone();
    assert_eq!(b, "Your part: Builder.\n\nMade it.");
}

#[tokio::test]
async fn a_dead_turn_ends_the_step_agent_stopped() {
    let s = StepWorld::with_steps().await;
    s.turn_fails("the program broke");
    let run = s.start_flow(a_then_b()).await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (
            failed.steps[1].error_name.as_deref(),
            failed.steps[1].error_message.as_deref()
        ),
        (
            Some("AgentStopped"),
            Some("a's agent stopped before its part was done.")
        )
    );
    assert_eq!(s.requests(1).await.len(), 1);
}

#[tokio::test]
async fn a_closed_step_agent_ends_the_step_agent_stopped() {
    let s = StepWorld::with_steps().await;
    s.turn("Half.\nNEEDS YOU: Which?");
    let run = s.start_flow(a_then_b()).await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    s.fx.agents.close_agent(agent).await.must();
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        failed.steps[1].error_message.as_deref(),
        Some("a's agent was closed before its part was done.")
    );
}

#[tokio::test]
async fn a_person_s_answer_in_the_chat_is_judged_as_the_next_end() {
    let s = StepWorld::with_steps().await;
    s.turn("Half done.\n\nNEEDS YOU: Red or blue?");
    let run = s.start_flow(a_then_b()).await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    // The person's answer is judged by the same rule: another question waits.
    s.turn("Blue, then.\nNEEDS YOU: Light or dark blue?");
    s.say_in_chat(&run, "a", "Blue.").await;
    let again = s
        .until_run(&run, |r| {
            r.needs_you
                .first()
                .is_some_and(|n| n.message == "Light or dark blue?")
        })
        .await;
    assert_eq!(again.steps[1].state, StepState::NeedsYou);
    s.turn("Dark blue. Done.");
    s.say_in_chat(&run, "a", "Dark.").await;
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        after.steps[1].output_preview.as_deref(),
        Some("Dark blue. Done.")
    );
}

#[tokio::test]
async fn step_done_while_the_turn_runs_is_refused() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    s.agent_of(&run, "a").await;
    match s.runs.step_done(run.id, "a").await {
        Err(e) => assert_eq!(
            (e.code(), e.to_string()),
            (
                "action_refused",
                "a's agent is still working. Wait for its turn to end, or run the step again."
                    .to_owned()
            )
        ),
        Ok(_) => panic!("Step done was not refused while the turn runs"),
    }
    s.turn_now("Nearly.\nNEEDS YOU: Ship it?").await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    s.until_idle(s.agent_of(&run, "a").await).await;
    s.turn_pending(); // b's turn
    s.runs.step_done(run.id, "a").await.must();
    let done = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        done.steps[1].output_preview.as_deref(),
        Some("Nearly.\nNEEDS YOU: Ship it?")
    );
}

#[tokio::test]
async fn a_long_reply_is_kept_to_its_cap_with_the_marker() {
    let s = StepWorld::with_steps().await;
    s.turn(&"é".repeat(256_001));
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let row = stored.steps.iter().find(|r| r.step_id == "a").must();
    assert_eq!(
        row.output_text.as_deref(),
        Some(format!("{}…[truncated 1 chars]", "é".repeat(256_000)).as_str())
    );
}

#[tokio::test]
async fn a_json_reply_over_1_mb_is_output_too_large() {
    let s = StepWorld::with_steps().await;
    let reply = format!("\"{}\"", "x".repeat(1_048_575));
    assert_eq!(reply.len(), 1_048_577);
    s.turn(&reply);
    let a = with(agent("a"), "output", json!({"kind": "json"}));
    let run = s
        .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (
            failed.steps[1].error_name.as_deref(),
            failed.steps[1].error_message.as_deref()
        ),
        (
            Some("OutputTooLarge"),
            Some("a's output is 1048577 bytes; a JSON output may be at most 1 MB.")
        )
    );
}

#[tokio::test]
async fn a_json_step_whose_reply_is_not_json_is_an_output_parse_error() {
    let s = StepWorld::with_steps().await;
    s.turn("Here it is: {ok: true}");
    let a = with(agent("a"), "output", json!({"kind": "json"}));
    let run = s
        .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        failed.steps[1].error_name.as_deref(),
        Some("OutputParseError")
    );
}

#[tokio::test]
async fn a_reply_holding_a_secret_is_masked_in_the_output_and_its_preview() {
    let s = StepWorld::with_steps_and_secret("SHOP_TOKEN", "planted-secret-value-0001").await;
    s.turn("Made it with planted-secret-value-0001.");
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let done = s.until_run(&run, |r| r.state == RunState::Done).await;
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let row = stored.steps.iter().find(|r| r.step_id == "a").must();
    let agent = row.agent_id.must();
    let replies: Vec<String> =
        s.fx.store
            .list_messages(agent, 0, 100)
            .await
            .must()
            .into_iter()
            .map(|m| m.text)
            .collect();
    let output = row.output_text.clone().must();
    let preview = done.steps[1].output_preview.clone().must();
    for text in replies.iter().chain([&output, &preview]) {
        assert!(
            !text.contains("planted-secret-value-0001"),
            "a secret is kept"
        );
    }
    assert!(
        output.starts_with("Made it with "),
        "the output is not the reply"
    );
}

#[tokio::test]
async fn a_short_chat_turn_s_end_is_never_applied_before_its_start() {
    let s = StepWorld::with_steps().await;
    s.turn("Half.\nNEEDS YOU: Which?");
    let run = s.start_flow(a_then_b()).await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let runner = s.steps.clone().must();
    let held = runner.hold_turn_ends(run.id).await;
    s.turn("Done.");
    s.turn_pending(); // b's turn
    s.say_in_chat(&run, "a", "This one.").await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    assert_eq!(
        s.run(&run).await.steps[1].state,
        StepState::NeedsYou,
        "nothing applied while the worker is held"
    );
    drop(held);
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (
            after.steps[1].state,
            after.steps[1].output_preview.as_deref()
        ),
        (StepState::Done, Some("Done."))
    );
}

#[tokio::test]
async fn stop_takes_a_queued_step_intent_out_of_the_queue() {
    let s = StepWorld::with_steps().await;
    let other = one_slot_taken(&s).await;
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let step = s.wait_step_intent(run.intent_id, "a").await;
    assert_eq!(
        s.fx.intents.get(step).await.must().state,
        IntentState::Queued
    );
    let stopped = s.runs.stop(run.id).await.must();
    assert_eq!(stopped.state, RunState::Stopped);
    // Out of the queue at once; then resolved with its stopped run.
    assert_ne!(
        s.fx.intents.get(step).await.must().state,
        IntentState::Queued
    );
    assert_eq!(until_resolved(&s, step).await.agent_id, None);
    slot_freed(&s, other).await;
    assert_eq!(
        s.fx.intents.get(step).await.must().state,
        IntentState::Resolved,
        "a freed slot never starts it"
    );
    assert_eq!(s.fx.harness.requests().len(), 1, "only the other turn ran");
}

#[tokio::test]
async fn stop_stops_a_running_turn_once() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    let stopped = s.runs.stop(run.id).await.must();
    assert_eq!(stopped.state, RunState::Stopped);
    let read = s.run(&run).await;
    assert_eq!(
        (
            read.steps[1].note.as_deref(),
            read.steps[1].error_name.as_deref()
        ),
        (Some("Stopped with the run."), None)
    );
    let stored = s.fx.store.get_agent(agent).await.must().must();
    assert_eq!(stored.state, AgentState::Done);
    let last = s.fx.store.list_messages(agent, 0, 100).await.must();
    assert!(last
        .last()
        .is_some_and(|m| m.text.ends_with("The flow stopped this step.")));
    // The person can still write to it.
    s.turn("Still here.");
    s.fx.agents.send_message(agent, "hello".into()).await.must();
    assert_eq!(s.requests(2).await.len(), 2);
}

#[tokio::test]
async fn a_turn_of_an_earlier_attempt_is_never_applied_to_the_next() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    // Attempt 2 committed by the test while attempt 1's turn still runs.
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let mut second = stored
        .steps
        .iter()
        .find(|r| r.step_id == "a")
        .cloned()
        .must();
    second.attempt = 2;
    second.agent_id = None;
    let mut first = stored
        .steps
        .iter()
        .find(|r| r.step_id == "a")
        .cloned()
        .must();
    first.state = StepState::Failed;
    let mut row = stored.run.clone();
    row.version += 1;
    first.version = row.version;
    second.version = row.version;
    s.fx.store
        .save_run(helmsmith_flows_service::rows::runs::RunWrite {
            run: &row,
            steps: &[first, second],
            state_json: &stored.state_json,
        })
        .await
        .must();
    s.turn_now("Done.").await;
    s.until_idle(agent).await;
    s.queues_drained().await;
    let read = s.run(&run).await;
    assert_eq!(
        (read.steps[1].state, read.steps[1].attempt),
        (StepState::Running, 2)
    );
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    assert!(stored
        .steps
        .iter()
        .filter(|r| r.step_id == "a")
        .all(|r| r.output_text.is_none() && r.output_json.is_none()));
}

// ---- the time limit, counted while the agent's turn runs

/// `t → a`, `a` with a time limit of 60 s.
fn timed() -> Value {
    flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"timeout": 60000})),
        ],
        vec![seq("t", "a")],
    )
}

/// `a`'s attempt row as stored.
async fn row_a(s: &StepWorld, run: &FlowRun) -> helmsmith_flows_service::rows::runs::StepRow {
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    stored
        .steps
        .into_iter()
        .filter(|r| r.step_id == "a")
        .max_by_key(|r| r.attempt)
        .must()
}

#[tokio::test]
async fn the_time_limit_stops_the_turn() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(timed()).await;
    let agent = s.agent_of(&run, "a").await;
    tokio::time::timeout(WITHIN, async {
        while row_a(&s, &run).await.deadline_at.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the limit was not armed within 10 s"));
    s.clock.advance(TimeDelta::seconds(60));
    s.runs.fire_due().await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(failed.steps[1].error_name.as_deref(), Some("Timeout"));
    let stored = s.fx.store.get_agent(agent).await.must().must();
    assert_eq!(stored.state, AgentState::Done);
    let messages = s.fx.store.list_messages(agent, 0, 100).await.must();
    assert!(messages
        .last()
        .is_some_and(|m| m.text.ends_with("The flow stopped this step.")));
}

#[tokio::test]
async fn a_step_held_in_the_queue_past_its_time_limit_still_runs() {
    let s = StepWorld::with_steps().await;
    let other = one_slot_taken(&s).await;
    let run = s.start_flow(timed()).await;
    s.wait_step_intent(run.intent_id, "a").await;
    s.clock.advance(TimeDelta::hours(2));
    s.runs.fire_due().await;
    let waiting = s.run(&run).await;
    assert_eq!(waiting.steps[1].state, StepState::Running);
    assert_eq!(row_a(&s, &run).await.deadline_at, None);
    s.turn_pending(); // a's turn
    slot_freed(&s, other).await;
    let begun = s.clock.now();
    tokio::time::timeout(WITHIN, async {
        while row_a(&s, &run).await.deadline_at.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the limit was not armed within 10 s"));
    assert_eq!(
        row_a(&s, &run).await.deadline_at,
        Some(begun + TimeDelta::seconds(60))
    );
    s.clock.advance(TimeDelta::seconds(30));
    s.turn_now("Done.").await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
}

#[tokio::test]
async fn the_time_limit_pauses_while_the_step_waits_on_the_person() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(timed()).await;
    let agent = s.agent_of(&run, "a").await;
    tokio::time::timeout(WITHIN, async {
        while row_a(&s, &run).await.deadline_at.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the limit was not armed within 10 s"));
    s.clock.advance(TimeDelta::seconds(20));
    s.turn_now("Half.\nNEEDS YOU: Which?").await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    assert_eq!(row_a(&s, &run).await.deadline_at, None);
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let state: Value = serde_json::from_str(&stored.state_json).must();
    assert_eq!(state["book"]["time_left"]["a"], json!(40000));
    s.clock.advance(TimeDelta::hours(1));
    s.until_idle(agent).await;
    s.turn_pending(); // the person's turn
    s.fx.agents
        .send_message(agent, "This one.".into())
        .await
        .must();
    let resumed = s.clock.now();
    tokio::time::timeout(WITHIN, async {
        while row_a(&s, &run).await.deadline_at.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the limit was not armed again within 10 s"));
    assert_eq!(
        row_a(&s, &run).await.deadline_at,
        Some(resumed + TimeDelta::seconds(40))
    );
    s.clock.advance(TimeDelta::seconds(40));
    s.runs.fire_due().await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(failed.steps[1].error_name.as_deref(), Some("Timeout"));
}

// ---- restarts

#[tokio::test]
async fn a_restart_keeps_a_question_waiting() {
    let s = StepWorld::with_steps().await;
    s.turn("Half.\nNEEDS YOU: Which?");
    let run = s.start_flow(a_then_b()).await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    s.queues_drained().await;
    let before = row_a(&s, &run).await;
    s.stop_daemon();
    let again = s.restart(false).await;
    again.queues_drained().await;
    let read = again.run(&run).await;
    assert_eq!(read.needs_you.len(), 1);
    assert_eq!(read.needs_you[0].message, "Which?");
    let after = row_a(&s, &run).await;
    assert_eq!(
        (after.state, after.needs_you),
        (before.state, before.needs_you)
    );
    assert_eq!(s.fx.harness.requests().len(), 1, "no turn was sent");
    // A reply the person sent while the daemon was down is judged once.
    let s = StepWorld::with_steps().await;
    s.turn("Half.\nNEEDS YOU: Which?");
    let run = s.start_flow(a_then_b()).await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    s.queues_drained().await;
    s.stop_daemon();
    s.turn("Blue. Done.");
    s.fx.agents.send_message(agent, "Blue.".into()).await.must();
    s.until_idle(agent).await;
    s.turn_pending(); // b's turn
    let again = s.restart(false).await;
    let after = again
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        after.steps[1].output_preview.as_deref(),
        Some("Blue. Done.")
    );
    assert_eq!(s.requests(3).await.len(), 3);
}

#[tokio::test]
async fn a_turn_that_ended_while_the_daemon_was_down_is_judged_once() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.queues_drained().await;
    s.stop_daemon();
    s.turn_now("Made it.").await;
    s.until_idle(agent).await;
    s.turn_pending(); // b's turn
    let again = s.restart(false).await;
    let after = again
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(after.steps[1].output_preview.as_deref(), Some("Made it."));
    assert_eq!(s.requests(2).await.len(), 2, "b started once");
    again.queues_drained().await;
    assert_eq!(s.fx.harness.requests().len(), 2);
}

#[tokio::test]
async fn a_turn_killed_by_a_restart_ends_the_step_agent_stopped() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.queues_drained().await;
    s.stop_daemon();
    let again = s.restart(true).await;
    let failed = again.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (
            failed.steps[1].error_name.as_deref(),
            failed.steps[1].error_message.as_deref()
        ),
        (
            Some("AgentStopped"),
            Some("a's agent stopped before its part was done.")
        )
    );
    // With a retry, attempt 2's turn goes to the same agent.
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let retried = flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}})),
        ],
        vec![seq("t", "a")],
    );
    let run = s.start_flow(retried).await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.queues_drained().await;
    s.stop_daemon();
    s.turn("Done again.");
    let again = s.restart(true).await;
    let done = again.until_run(&run, |r| r.state == RunState::Done).await;
    assert_eq!(done.steps[1].attempt, 2);
    let second = s.requests(2).await[1].clone();
    assert_eq!(
        second.prompt,
        "Your last attempt at this step ended with AgentStopped. Try again."
    );
    assert_eq!(done.steps[1].agent_id, Some(agent));
}

#[tokio::test]
async fn a_message_whose_turn_never_ran_is_never_a_success() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    // The first turn ends, then the attempt is made attempt 2 by the test, whose turn
    // message is stored with no turn run.
    s.queues_drained().await;
    s.stop_daemon();
    s.turn_now("An earlier answer.").await;
    s.until_idle(agent).await;
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let mut first = stored
        .steps
        .iter()
        .find(|r| r.step_id == "a")
        .cloned()
        .must();
    let mut second = first.clone();
    first.state = StepState::Failed;
    first.error_name = Some("Flaky".into());
    second.attempt = 2;
    let mut row = stored.run.clone();
    row.version += 1;
    first.version = row.version;
    second.version = row.version;
    s.fx.store
        .save_run(helmsmith_flows_service::rows::runs::RunWrite {
            run: &row,
            steps: &[first, second],
            state_json: &stored.state_json,
        })
        .await
        .must();
    let message = helmsmith_flows_service::steps::turn_message_id(run.id, "a", 2);
    s.fx.store
        .append_message_with_id(agent, message, Role::User, "Try again.", None)
        .await
        .must();
    let again = s.restart(false).await;
    let failed = again.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (
            failed.steps[1].attempt,
            failed.steps[1].error_name.as_deref()
        ),
        (2, Some("AgentStopped"))
    );
    assert_eq!(failed.steps[2].state, StepState::NotReached);
    assert_eq!(s.fx.harness.requests().len(), 1, "no turn was sent");
}

#[tokio::test]
async fn an_attempt_whose_turn_never_went_out_starts_once() {
    // Attempt 2 committed running by the test, as a retry whose turn never went out.
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.queues_drained().await;
    s.stop_daemon();
    s.turn_now("An earlier answer.").await;
    s.until_idle(agent).await;
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let mut first = stored
        .steps
        .iter()
        .find(|r| r.step_id == "a")
        .cloned()
        .must();
    let mut second = first.clone();
    first.state = StepState::Failed;
    first.error_name = Some("Flaky".into());
    second.attempt = 2;
    let mut row = stored.run.clone();
    row.version += 1;
    first.version = row.version;
    second.version = row.version;
    s.fx.store
        .save_run(helmsmith_flows_service::rows::runs::RunWrite {
            run: &row,
            steps: &[first, second],
            state_json: &stored.state_json,
        })
        .await
        .must();
    s.turn("Second.");
    s.turn_pending(); // b's turn
    let again = s.restart(false).await;
    let after = again
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (
            after.steps[1].attempt,
            after.steps[1].output_preview.as_deref()
        ),
        (2, Some("Second."))
    );
    let requests = s.requests(3).await;
    assert_eq!(
        requests[1].prompt,
        "Your last attempt at this step ended with Flaky. Try again."
    );
    assert_eq!(requests.len(), 3);
}

#[tokio::test]
async fn a_start_sent_again_sends_no_second_turn() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    s.agent_of(&run, "a").await;
    s.requests(1).await;
    let runner = s.steps.clone().must();
    let start = runner.last_start(run.id, "a", 1).must();
    use helmsmith_flows_service::engine::StepRunner;
    assert!(
        runner.start(start).await.is_ok(),
        "the start sent again was refused"
    );
    s.queues_drained().await;
    assert_eq!(s.fx.harness.requests().len(), 1);
}

// ---- retries, send-backs and runs again, as new turns

#[tokio::test]
async fn a_dead_turn_retried_at_once_starts_its_next_attempt() {
    tokio::time::timeout(WITHIN, async {
        let s = StepWorld::with_steps().await;
        s.turn_fails("broke");
        s.turn("Done.");
        let retried = flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}})),
            ],
            vec![seq("t", "a")],
        );
        let run = s.start_flow(retried).await;
        let done = s.until_run(&run, |r| r.state == RunState::Done).await;
        assert_eq!(done.steps[1].attempt, 2);
        let requests = s.requests(2).await;
        assert_eq!(
            requests[1].prompt,
            "Your last attempt at this step ended with AgentStopped. Try again."
        );
        // A later action of the run still answers.
        assert!(s.runs.stop(run.id).await.is_err(), "the run has ended");
    })
    .await
    .unwrap_or_else(|_| panic!("the retry did not finish within 10 s"));
}

#[tokio::test]
async fn a_send_back_into_the_same_step_finishes() {
    tokio::time::timeout(WITHIN, async {
        let s = StepWorld::with_steps().await;
        s.turn("{\"ok\": false}");
        s.turn("{\"ok\": true}");
        let a = with_output(agent("a"), json!({"kind": "json"}));
        let run = s
            .start_flow(flow(
                vec![
                    trigger("t"),
                    a,
                    gate("g", &[(path("$.nodes.a.ok"), "review not ok")]),
                ],
                vec![
                    seq("t", "a"),
                    seq("a", "g"),
                    reject("g", "a", Some(2), None),
                ],
            ))
            .await;
        let done = s.until_run(&run, |r| r.state == RunState::Done).await;
        assert_eq!(done.steps[1].attempt, 2);
        let second = s.requests(2).await[1].prompt.clone();
        assert!(
            second.starts_with("Your work on this step was sent back. review not ok\n"),
            "{second}"
        );
    })
    .await
    .unwrap_or_else(|_| panic!("the send-back did not finish within 10 s"));
}

#[tokio::test]
async fn a_retry_s_time_limit_starts_at_its_turn() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let a = with_policy(
        agent("a"),
        json!({"timeout": 60000, "retry": {"maxAttempts": 2,
            "backoff": {"kind": "fixed", "ms": 600000}}}),
    );
    let run = s
        .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.clock.advance(TimeDelta::seconds(50));
    assert!(s.fx.harness.end_pending_turn(vec![HarnessEvent::Failed {
        message: "broke".into(),
    }]));
    let waiting = s.until_run(&run, |r| r.steps[1].attempt == 2).await;
    assert_eq!(waiting.steps[1].state, StepState::Waiting);
    assert_eq!(row_a(&s, &run).await.deadline_at, None);
    s.turn_pending();
    s.clock.advance(TimeDelta::minutes(10));
    s.runs.fire_due().await;
    let begun = s.clock.now();
    tokio::time::timeout(WITHIN, async {
        while row_a(&s, &run).await.deadline_at.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("attempt 2's limit was not armed within 10 s"));
    assert_eq!(
        row_a(&s, &run).await.deadline_at,
        Some(begun + TimeDelta::seconds(60))
    );
}

#[tokio::test]
async fn a_retry_is_a_new_turn_on_the_same_agent() {
    let s = StepWorld::with_steps().await;
    s.turn_fails("broke");
    s.turn("Done.");
    let retried = flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}})),
        ],
        vec![seq("t", "a")],
    );
    let run = s.start_flow(retried).await;
    let done = s.until_run(&run, |r| r.state == RunState::Done).await;
    let requests = s.requests(2).await;
    assert_eq!(
        requests[1].prompt,
        "Your last attempt at this step ended with AgentStopped. Try again."
    );
    assert_eq!(
        requests[1].resume_session_id.as_deref(),
        Some("step-session"),
        "the session resumes"
    );
    assert_eq!(
        (done.steps[1].state, done.steps[1].attempt),
        (StepState::Done, 2)
    );
    let intents = s.fx.intents.step_intents(run.intent_id).await.must();
    assert_eq!(intents.len(), 1);
    let agents = s.fx.store.list_agents(true).await.must();
    assert_eq!(
        agents
            .iter()
            .filter(|a| a.intent_id == Some(intents[0].id))
            .count(),
        1
    );
}

#[tokio::test]
async fn a_send_back_tells_the_agent_why() {
    let s = StepWorld::with_steps().await;
    s.identity("shop-web");
    s.turn_pending();
    let a = with_output(agent("a"), json!({"kind": "json"}));
    let run = s
        .start_flow(flow(
            vec![
                trigger("t"),
                a,
                gate("g", &[(path("$.nodes.a.ok"), "review not ok")]),
            ],
            vec![
                seq("t", "a"),
                seq("a", "g"),
                reject("g", "a", Some(2), None),
            ],
        ))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "one.txt", "one")
        .await;
    s.turn_pending();
    s.turn_now("{\"ok\": false}").await;
    let second = s.requests(2).await[1].prompt.clone();
    assert_eq!(
        second,
        "Your work on this step was sent back. review not ok\nreview not ok"
    );
    s.commit_in_step(&run, "a", "shop-web", "two.txt", "two")
        .await;
    s.turn_now("{\"ok\": true}").await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    let merges = s
        .git_in_run_copy(&run, "shop-web", &["log", "--format=%s"])
        .lines()
        .filter(|l| *l == "flow demo: merge step a")
        .count();
    assert_eq!(merges, 2, "its new commits are merged again");
}

#[tokio::test]
async fn run_step_again_stops_the_turn_and_sends_the_next() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let agent = s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.turn_pending();
    s.runs.step_again(run.id, "a").await.must();
    let second = s.requests(2).await[1].clone();
    assert_eq!(
        second.prompt,
        "The person asked for this step to be run again."
    );
    let read = s.until_run(&run, |r| r.steps[1].attempt == 2).await;
    assert_eq!(read.steps[1].state, StepState::Running);
    let first = read.steps[1].attempts[0].clone();
    assert_eq!(first.state, StepState::Failed);
    assert_ne!(first.error_name.as_deref(), Some("AgentStopped"));
    let messages = s.fx.store.list_messages(agent, 0, 100).await.must();
    assert!(messages
        .iter()
        .any(|m| m.text.ends_with("The flow stopped this step.")));
    s.queues_drained().await;
    assert_eq!(s.run(&run).await.steps[1].state, StepState::Running);
}

#[tokio::test]
async fn a_first_turn_sent_back_into_a_step_that_never_ran_says_why() {
    let s = StepWorld::with_steps().await;
    s.turn("{\"ok\": false}");
    s.turn_pending(); // fix's
    let a = with_output(agent("a"), json!({"kind": "json"}));
    let run = s
        .start_flow(flow(
            vec![
                trigger("t"),
                a,
                gate("g", &[(path("$.nodes.a.ok"), "review not ok")]),
                agent("fix"),
            ],
            vec![
                seq("t", "a"),
                seq("a", "g"),
                reject("g", "fix", Some(2), None),
            ],
        ))
        .await;
    s.agent_of(&run, "fix").await;
    let first = s.requests(2).await[1].prompt.clone();
    assert!(first.starts_with("Your part: Builder.\n\n"), "{first}");
    assert!(
        first.ends_with("\n\nYour work on this step was sent back. review not ok\nreview not ok"),
        "{first}"
    );
}

#[tokio::test]
async fn retry_from_a_failed_step_starts_its_agent_again() {
    let s = StepWorld::with_steps().await;
    s.turn_fails("broke");
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.until_run(&run, |r| r.state == RunState::Failed).await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    s.turn("Done.");
    s.runs.retry(run.id, "a").await.must();
    let done = s.until_run(&run, |r| r.state == RunState::Done).await;
    assert_eq!(done.steps[1].agent_id, Some(agent));
    assert_eq!(
        s.requests(2).await[1].prompt,
        "The person asked for this step to be run again."
    );
}

#[tokio::test]
async fn a_closed_agent_s_step_gets_a_new_agent_with_its_part_and_its_line() {
    let s = StepWorld::with_steps().await;
    s.turn_pending();
    let retried = flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}})),
        ],
        vec![seq("t", "a")],
    );
    let run = s.start_flow(retried).await;
    let first = s.agent_of(&run, "a").await;
    s.requests(1).await;
    s.fx.agents.stop_turn(first).await.must();
    s.turn("Done.");
    s.fx.agents.close_agent(first).await.must();
    let done = s.until_run(&run, |r| r.state == RunState::Done).await;
    let second = done.steps[1].agent_id.must();
    assert_ne!(second, first);
    let prompt = s.requests(2).await[1].prompt.clone();
    assert!(
        prompt.starts_with("Your part: Builder.\n\n# Show applicants' hometowns"),
        "{prompt}"
    );
    assert!(
        prompt.ends_with("\n\nYour last attempt at this step ended with AgentStopped. Try again."),
        "{prompt}"
    );
    let intents = s.fx.intents.step_intents(run.intent_id).await.must();
    assert_eq!(intents.len(), 1);
}

#[tokio::test]
async fn a_side_effecting_agent_step_is_not_run_again_in_a_cycle() {
    let s = StepWorld::with_steps().await;
    s.turn("Made.");
    s.turn("{\"ok\": false}");
    s.turn("{\"ok\": true}");
    let effect = with(agent("a"), "effect", json!("side-effecting"));
    let b = with_output(agent("b"), json!({"kind": "json"}));
    let run = s
        .start_flow(flow(
            vec![
                trigger("t"),
                effect,
                b,
                gate("g", &[(path("$.nodes.b.ok"), "not ok")]),
            ],
            vec![
                seq("t", "a"),
                seq("a", "b"),
                seq("b", "g"),
                reject("g", "a", Some(2), None),
            ],
        ))
        .await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    let requests = s.requests(3).await;
    assert_eq!(requests.len(), 3, "a ran once, b twice");
    assert_eq!(s.fx.harness.requests().len(), 3);
}

#[tokio::test]
async fn a_flow_output_past_8_mb_fails_the_run() {
    const MIB: usize = 1024 * 1024;
    let s = StepWorld::with_steps().await;
    // `a`'s JSON (under the 1 MB a JSON output may be), then `x` six times
    // over: what is stored stays under 8 MB until the flow's output is added.
    let blob = "a".repeat(MIB / 2 + MIB / 20);
    s.turn(&json!({ "blob": blob }).to_string());
    let a = with_output(agent("a"), json!({"kind": "json"}));
    let fields: serde_json::Map<String, Value> = (1..=6)
        .map(|n| (format!("k{n}"), path("$.nodes.a")))
        .collect();
    let x = transform("x", json!({"kind": "object", "fields": fields}));
    let mut value = flow(vec![trigger("t"), a, x], vec![seq("t", "a"), seq("a", "x")]);
    value["output"] = json!({"kind": "structured", "schema": {"type": "object"}});
    let run = s.start_flow(value).await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        failed.failure.as_deref(),
        Some("The run's data grew past 8 MB, so the run stopped.")
    );
    assert_eq!(failed.steps[2].state, StepState::Done, "x itself fit");
    assert_eq!(failed.output, None);
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    assert_eq!(stored.run.output_json, None);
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
        })
        .sum();
    assert!(stored.state_json.len() + rows <= 8 * MIB);
}
