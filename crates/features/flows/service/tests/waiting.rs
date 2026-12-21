//! A run's agents at once: a ready agent step past the limit waits, keeps
//! its place and the input of its arrival, and starts when one ends.

mod common;

use chrono::TimeDelta;
use common::*;
use helmsmith_flows_service::engine::StepEvent;
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_protocol::flow_run::{FlowRun, FlowRunSettings, NeedsYouReason, StepState};
use serde_json::{json, Value};

/// `t` fanned out to an agent step of each id.
fn fan_out(ids: &[&str]) -> Value {
    let mut nodes = vec![trigger("t")];
    nodes.extend(ids.iter().map(|id| agent(id)));
    flow(nodes, ids.iter().map(|id| seq("t", id)).collect())
}

fn started_steps(w: &RunWorld) -> Vec<(String, u32)> {
    w.runner.started().into_iter().map(|s| (s.0, s.1)).collect()
}

fn step<'a>(run: &'a FlowRun, id: &str) -> &'a helmsmith_protocol::flow_run::FlowRunStep {
    run.steps.iter().find(|s| s.id == id).must()
}

const FOUR_WORKING: &str = "Waiting: this run already has 4 agents working.";

#[tokio::test]
async fn a_fifth_agent_waits_with_its_note() {
    let w = RunWorld::new().await;
    let run = w.begin(fan_out(&["a", "b", "c", "d", "e"])).await;
    assert_eq!(
        started_steps(&w),
        [
            ("a".to_owned(), 1),
            ("b".to_owned(), 1),
            ("c".to_owned(), 1),
            ("d".to_owned(), 1)
        ]
    );
    let read = w.run(&run).await;
    assert_eq!(step(&read, "e").state, StepState::Waiting);
    assert_eq!(step(&read, "e").note.as_deref(), Some(FOUR_WORKING));
    assert_eq!(read.executions, 5);
    w.exit(&run, "b", 1, ok("from the second")).await;
    assert_eq!(started_steps(&w).last(), Some(&("e".to_owned(), 1)));
    let read = w.run(&run).await;
    assert_eq!(step(&read, "e").state, StepState::Running);
    assert_eq!(step(&read, "e").note, None);
    assert_eq!(read.executions, 6);
}

#[tokio::test]
async fn a_waiting_agent_gets_the_input_of_its_arrival() {
    let w = RunWorld::new().await;
    let run = w.begin(fan_out(&["a", "b", "c", "d", "e"])).await;
    w.exit(&run, "b", 1, ok("from the second")).await;
    let started = w.runner.started();
    let e = started.iter().find(|s| s.0 == "e").must();
    assert_eq!(e.2, "Do the thing.");
    let stored = w.store.stored_run(run.id).await.must().must();
    let row = stored.steps.iter().find(|r| r.step_id == "e").must();
    assert_eq!(row.input_text.as_deref(), Some("Do the thing."));
}

#[tokio::test]
async fn a_step_that_needs_you_still_counts() {
    let w = RunWorld::new().await;
    let run = w.begin(fan_out(&["a", "b", "c", "d", "e"])).await;
    w.runs
        .exits()
        .report(
            run.id,
            "a",
            1,
            StepEvent::NeedsYou {
                reason: NeedsYouReason::Agent,
                message: "Which colour?".into(),
            },
        )
        .await
        .must();
    assert_eq!(started_steps(&w).len(), 4);
    let read = w.run(&run).await;
    assert_eq!(step(&read, "e").note.as_deref(), Some(FOUR_WORKING));
    w.exit(&run, "c", 1, ok("made")).await;
    assert_eq!(started_steps(&w).last(), Some(&("e".to_owned(), 1)));
}

#[tokio::test]
async fn a_lower_setting_applies_at_the_next_event() {
    let w = RunWorld::new().await;
    let run = w.begin(fan_out(&["a", "b", "c", "d", "e", "f"])).await;
    assert_eq!(started_steps(&w).len(), 4);
    w.runs
        .set_settings(FlowRunSettings { agents_at_once: 1 })
        .await
        .must();
    for id in ["a", "b", "c"] {
        w.exit(&run, id, 1, ok("made")).await;
        assert_eq!(started_steps(&w).len(), 4, "after {id}");
    }
    let read = w.run(&run).await;
    assert_eq!(
        step(&read, "e").note.as_deref(),
        Some("Waiting: this run already has 1 agent working.")
    );
    w.exit(&run, "d", 1, ok("made")).await;
    assert_eq!(started_steps(&w).last(), Some(&("e".to_owned(), 1)));
    assert_eq!(started_steps(&w).len(), 5);
    w.exit(&run, "e", 1, ok("made")).await;
    assert_eq!(started_steps(&w).last(), Some(&("f".to_owned(), 1)));
}

#[tokio::test]
async fn a_retry_due_waits_like_a_first_attempt() {
    let w = RunWorld::new().await;
    let mut flow_value = fan_out(&["a", "b", "c", "d", "e"]);
    flow_value["nodes"][1] = with_policy(
        agent("a"),
        json!({"retry": {"maxAttempts": 2, "backoff": {"kind": "fixed", "ms": 1000}}}),
    );
    let run = w.begin(flow_value).await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    // `a`'s place went to `e`; its retry waits for its backoff.
    assert_eq!(started_steps(&w).last(), Some(&("e".to_owned(), 1)));
    w.clock.advance(TimeDelta::seconds(1));
    w.runs.fire_due().await;
    assert_eq!(started_steps(&w).len(), 5);
    let read = w.run(&run).await;
    assert_eq!(
        (step(&read, "a").state, step(&read, "a").attempt),
        (StepState::Waiting, 2)
    );
    assert_eq!(step(&read, "a").note.as_deref(), Some(FOUR_WORKING));
    w.exit(&run, "b", 1, ok("made")).await;
    let started = w.runner.started();
    let last = started.last().must();
    assert_eq!((last.0.as_str(), last.1), ("a", 2));
    assert_eq!(last.2, started[0].2);
}
