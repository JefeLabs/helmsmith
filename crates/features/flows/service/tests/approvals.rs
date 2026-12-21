//! Approvals: a step's success waits on the person's decision, with a
//! deadline; approve goes on (an agent step's work merged then), reject and
//! the deadline merge nothing and send the step's reject exit.

mod common;

use chrono::TimeDelta;
use common::*;
use helmsmith_flow_spec::check::check_flow;
use helmsmith_flows_service::engine::{AttemptStatus, StartReason, StepAction, StepEvent};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_flows_service::runs::FlowRunError;
use helmsmith_protocol::flow_run::{
    FlowRun, NeedsYouReason, RunState, StepDecision, StepDecisionRequest, StepState,
};
use serde_json::{json, Value};

/// `step` with the `approval` tag: `slaMs` and, when any, its guidance's
/// fields (`(name, required)`).
fn approved(step: Value, sla_ms: f64, fields: &[(&str, bool)]) -> Value {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(name, required)| json!({"name": name, "type": "string", "required": required}))
        .collect();
    with(
        step,
        "tags",
        json!({"approval": {"assigneeRole": "tech-lead", "slaMs": sla_ms,
            "concurrency": "pessimistic", "steeringInputs": {"fields": fields}}}),
    )
}

fn day(step: Value) -> Value {
    approved(step, 86_400_000.0, &[("notes", false)])
}

fn merges(w: &RunWorld) -> usize {
    w.runner
        .acted()
        .iter()
        .filter(|a| a.2 == StepAction::MergeWork)
        .count()
}

#[tokio::test]
async fn an_approved_step_s_output_and_guidance_go_on() {
    let w = RunWorld::new().await;
    let a = day(agent("a"));
    w.runner.hold_merges();
    let run = w
        .begin(flow(
            vec![trigger("t"), a, agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    let waiting = w.run(&run).await;
    assert_eq!(waiting.needs_you[0].message, "Approve a of demo");
    assert_eq!(waiting.needs_you[0].reason, NeedsYouReason::Approval);
    let approval = waiting.steps[1].approval.clone().must();
    assert_eq!(
        (
            approval.role.as_str(),
            approval.fields.clone(),
            approval.deadline,
            approval.since
        ),
        (
            "tech-lead",
            vec!["notes".to_owned()],
            Some(t("2026-12-30T10:00:00Z")),
            t("2026-12-29T10:00:00Z")
        )
    );
    assert!(w.runner.started().iter().all(|s| s.0 != "b"));
    assert!(
        w.runner.acted().is_empty(),
        "nothing is merged before the decision"
    );
    w.runs
        .decide(
            run.id,
            "a",
            decision(StepDecision::Approve, &[("notes", "keep the API stable")]),
        )
        .await
        .must();
    assert_eq!(
        w.runner.acted(),
        [("a".to_owned(), 1, StepAction::MergeWork)]
    );
    let owed = w.run(&run).await.steps[1].clone();
    assert_eq!(
        (owed.state, owed.output_preview.as_deref(), owed.approval),
        (StepState::Running, Some("made"), None)
    );
    assert!(
        w.runner.started().iter().all(|s| s.0 != "b"),
        "b waits for the merge"
    );
    w.report(&run, "a", 1, StepEvent::Release).await;
    let b = w.runner.started().into_iter().find(|s| s.0 == "b").must();
    assert_eq!(b.2, "made");
    assert_eq!(
        w.state(&run).await["steering"],
        json!(["notes: keep the API stable"])
    );
}

#[tokio::test]
async fn a_rejected_step_is_sent_back_with_the_guidance_as_its_reason() {
    for (guidance, reason, steering) in [
        (
            vec![("notes", "too large")],
            "notes: too large",
            json!("notes: too large"),
        ),
        (vec![], "The person turned this down.", Value::Null),
    ] {
        let w = RunWorld::new().await;
        let run = w
            .begin(flow(
                vec![trigger("t"), day(agent("a")), agent("fix")],
                vec![seq("t", "a"), reject("a", "fix", Some(2), None)],
            ))
            .await;
        w.exit(&run, "a", 1, ok("made")).await;
        w.runs
            .decide(run.id, "a", decision(StepDecision::Reject, &guidance))
            .await
            .must();
        let fix = w.runner.started().into_iter().find(|s| s.0 == "fix").must();
        let StartReason::SentBack { payload } = fix.3 else {
            panic!("not sent back")
        };
        assert_eq!((payload.reason.as_str(), payload.attempt), (reason, 1.0));
        assert_eq!(
            w.state(&run).await["rejectionPayload"]["steering"],
            steering
        );
        assert_eq!(merges(&w), 0);
    }
}

#[tokio::test]
async fn a_reject_without_a_reject_edge_falls_through_as_any_reject_does() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), day(agent("a")), agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    w.runs
        .decide(run.id, "a", decision(StepDecision::Reject, &[]))
        .await
        .must();
    let state = w.state(&run).await;
    assert_eq!(state["attempts"]["a"], json!(1));
    assert_eq!(
        state["rejectionPayload"]["reason"],
        json!("The person turned this down.")
    );
    assert_eq!(state["lastExit"]["kind"], json!("reject"));
    assert_eq!(
        w.runner
            .started()
            .iter()
            .map(|s| s.0.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    let read = w.run(&run).await;
    assert_eq!(
        (read.steps[1].state, read.steps[1].output_preview.as_deref()),
        (StepState::Done, Some("The person turned this down."))
    );
    assert_eq!(merges(&w), 0);
}

#[tokio::test]
async fn the_deadline_rejects_with_its_sentence() {
    for (sla, hours) in [(86_400_000.0, "24"), (5_400_000.0, "1.5"), (1.0, "0.01")] {
        let w = RunWorld::new().await;
        let run = w
            .begin(flow(
                vec![trigger("t"), approved(agent("a"), sla, &[]), agent("fix")],
                vec![seq("t", "a"), reject("a", "fix", Some(2), None)],
            ))
            .await;
        w.exit(&run, "a", 1, ok("made")).await;
        w.clock.advance(TimeDelta::milliseconds(sla as i64 - 1));
        w.runs.fire_due().await;
        assert_eq!(w.run(&run).await.steps[1].state, StepState::NeedsYou);
        w.clock.advance(TimeDelta::milliseconds(1));
        w.runs.fire_due().await;
        assert_eq!(
            w.state(&run).await["rejectionPayload"]["reason"],
            json!(format!("No one decided within {hours} hours."))
        );
        assert!(w.runner.started().iter().any(|s| s.0 == "fix"));
        assert_eq!(merges(&w), 0);
    }
}

#[tokio::test]
async fn a_deadline_that_passed_while_down_rejects_at_recovery() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                approved(agent("a"), 3_600_000.0, &[]),
                agent("b"),
            ],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    w.clock.advance(TimeDelta::hours(2));
    let again = w.restart();
    again.runs.recover().await.must();
    let state = again.state(&run).await;
    assert_eq!(
        state["rejectionPayload"]["reason"],
        json!("No one decided within 1 hours.")
    );
    assert_eq!(state["lastExit"]["kind"], json!("reject"));
    let read = again.run(&run).await;
    assert_ne!(read.state, RunState::NeedsYou);
    assert!(read.needs_you.is_empty());
    assert!(
        again
            .runner
            .calls()
            .iter()
            .all(|c| !c.starts_with("status a") && !c.starts_with("act a")),
        "{:?}",
        again.runner.calls()
    );
}

#[tokio::test]
async fn the_approval_item_shows_the_held_output() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), day(agent("a"))],
            vec![seq("t", "a")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    let read = w.run(&run).await;
    assert_eq!(read.steps[1].output_preview.as_deref(), Some("made"));
    assert_eq!(read.state, RunState::NeedsYou);
}

#[tokio::test]
async fn a_restart_keeps_an_approval_waiting() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), day(agent("a")), agent("b")],
            vec![seq("t", "a"), seq("a", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    let before = w.run(&run).await;
    let again = w.restart();
    again.runs.recover().await.must();
    let after = again.run(&run).await;
    assert_eq!(after.state, RunState::NeedsYou);
    assert_eq!(after.needs_you, before.needs_you);
    assert_eq!(after.steps[1].approval, before.steps[1].approval);
    let row = again
        .store
        .stored_run(run.id)
        .await
        .must()
        .must()
        .steps
        .into_iter()
        .find(|r| r.step_id == "a")
        .must();
    assert_eq!(row.output_text.as_deref(), Some("made"));
    assert!(
        again.runner.calls().is_empty(),
        "{:?}",
        again.runner.calls()
    );
    assert!(again.runner.started().is_empty());
}

#[tokio::test]
async fn a_gate_held_on_an_approval_is_readable_after_a_restart() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                day(gate("g", &[(lit(json!(true)), "fine")])),
                agent("b"),
            ],
            vec![seq("t", "a"), seq("a", "g"), seq("g", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    w.report(&run, "a", 1, StepEvent::Release).await;
    assert_eq!(w.run(&run).await.steps[2].state, StepState::NeedsYou);
    let again = w.restart();
    again.runs.recover().await.must();
    let read = again.runs.get(run.id, false).await.must();
    assert_eq!(read.steps[2].state, StepState::NeedsYou);
    assert!(
        again.runner.calls().iter().all(|c| !c.contains(" g ")),
        "{:?}",
        again.runner.calls()
    );
}

#[tokio::test]
async fn an_approval_on_a_gate_waits_after_the_gate_passes() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                day(gate("g", &[(lit(json!(true)), "fine")])),
                agent("b"),
            ],
            vec![seq("t", "a"), seq("a", "g"), seq("g", "b")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    w.report(&run, "a", 1, StepEvent::Release).await;
    let waiting = w.run(&run).await;
    assert_eq!(waiting.needs_you[0].message, "Approve g of demo");
    assert!(w.runner.started().iter().all(|s| s.0 != "b"));
    w.runs
        .decide(run.id, "g", decision(StepDecision::Approve, &[]))
        .await
        .must();
    assert!(w.runner.started().iter().any(|s| s.0 == "b"));
    assert_eq!(w.run(&run).await.steps[2].state, StepState::Done);

    // A failing gate rejects without waiting.
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                day(gate("g", &[(lit(json!(false)), "no")])),
            ],
            vec![
                seq("t", "a"),
                seq("a", "g"),
                reject("g", "a", Some(2), None),
            ],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    w.report(&run, "a", 1, StepEvent::Release).await;
    let read = w.run(&run).await;
    assert!(read.needs_you.is_empty());
    assert_eq!(read.steps[1].attempt, 2);
}

#[tokio::test]
async fn an_error_of_the_work_routes_by_the_step_s_error_edges() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), day(agent("a")), agent("fix")],
            vec![seq("t", "a"), error_edge("a", "fix", &["Flaky"])],
        ))
        .await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    let read = w.run(&run).await;
    assert!(read.needs_you.is_empty());
    assert!(w.runner.started().iter().any(|s| s.0 == "fix"));
    assert_eq!(
        (read.steps[1].state, read.steps[1].error_name.as_deref()),
        (StepState::Failed, Some("Flaky"))
    );
}

#[tokio::test]
async fn a_gate_with_an_approval_shares_one_reject_counter() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_output(agent("a"), json!({"kind": "json"})),
                day(gate("g", &[(path("$.nodes.a.ok"), "not ok")])),
            ],
            vec![
                seq("t", "a"),
                seq("a", "g"),
                reject("g", "a", Some(3), None),
            ],
        ))
        .await;
    w.exit(&run, "a", 1, ok("{\"ok\": false}")).await;
    w.report(&run, "a", 1, StepEvent::Release).await;
    w.exit(&run, "a", 2, ok("{\"ok\": true}")).await;
    w.report(&run, "a", 2, StepEvent::Release).await;
    w.runs
        .decide(run.id, "g", decision(StepDecision::Reject, &[]))
        .await
        .must();
    assert_eq!(w.state(&run).await["attempts"]["g"], json!(2));
    assert_eq!(w.run(&run).await.steps[1].attempt, 3);
}

#[tokio::test]
async fn stop_withdraws_a_waiting_approval() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), day(agent("a"))],
            vec![seq("t", "a")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    w.runs.stop(run.id).await.must();
    let read = w.run(&run).await;
    assert!(read.needs_you.is_empty());
    assert_eq!(read.steps[1].approval, None);
    let refused = w
        .runs
        .decide(run.id, "a", decision(StepDecision::Approve, &[]))
        .await;
    assert!(
        matches!(refused, Err(FlowRunError::NoDecisionPending(ref s)) if s == "a"),
        "{refused:?}"
    );
    assert_eq!(merges(&w), 0);
}

#[tokio::test]
async fn guidance_is_checked_against_the_fields_asked() {
    let w = RunWorld::new().await;
    let a = approved(agent("a"), 86_400_000.0, &[("notes", true)]);
    let run = w
        .begin(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    let before = w.run(&run).await;
    for (steering, sentence) in [
        (
            vec![("notes", "ok"), ("size", "small")],
            "a asks for no size.",
        ),
        (vec![("notes", "  ")], "a needs notes."),
        (vec![], "a needs notes."),
    ] {
        let refused = w
            .runs
            .decide(run.id, "a", decision(StepDecision::Approve, &steering))
            .await;
        let Err(e @ FlowRunError::InvalidSteering(_)) = refused else {
            panic!("{refused:?}")
        };
        assert_eq!(
            (e.code(), e.to_string().as_str()),
            ("invalid_steering", sentence)
        );
        assert_eq!(e.status().as_u16(), 400);
    }
    assert_eq!(w.run(&run).await, before);
    assert_eq!(merges(&w), 0);
}

#[tokio::test]
async fn sla_ms_out_of_range_refuses_the_start() {
    // flow-spec itself refuses a number that is not positive.
    let zero = flow(
        vec![trigger("t"), approved(agent("a"), 0.0, &[])],
        vec![seq("t", "a")],
    );
    assert!(check_flow(&zero, "demo.flow.json").is_err());
    for value in ["2592000001", "1.5"] {
        let sla: f64 = value.parse().must();
        let checked = check_flow(
            &flow(
                vec![trigger("t"), approved(agent("a"), sla, &[])],
                vec![seq("t", "a")],
            ),
            "demo.flow.json",
        )
        .must();
        let lines = helmsmith_flows_service::engine::check_numbers(checked.flow());
        assert_eq!(
            lines.iter().map(|l| l.message.as_str()).collect::<Vec<_>>(),
            [format!(
                "a's approval.slaMs must be a whole number from 1 to 2,592,000,000, not {value}."
            )]
        );
    }
}

#[tokio::test]
async fn a_held_approval_is_never_started_again_at_recovery() {
    let w = RunWorld::new().await;
    w.runner.set_status("a", 1, AttemptStatus::NotStarted);
    let run = w
        .begin(flow(
            vec![trigger("t"), day(agent("a"))],
            vec![seq("t", "a")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    let again = w.restart();
    again.runner.set_status("a", 1, AttemptStatus::NotStarted);
    again.runs.recover().await.must();
    assert!(again.runner.started().is_empty());
    assert_eq!(again.run(&run).await.steps[1].state, StepState::NeedsYou);
}

#[tokio::test]
async fn an_approval_on_a_transform_or_a_publish_step_waits_then_goes_on() {
    for step in [
        transform("x", json!({"kind": "literal", "value": "made"})),
        publish("x"),
    ] {
        let w = RunWorld::new().await;
        let run = w
            .begin(flow(
                vec![trigger("t"), day(step), agent("b")],
                vec![seq("t", "x"), seq("x", "b")],
            ))
            .await;
        if w.runner.started().iter().any(|s| s.0 == "x") {
            w.exit(&run, "x", 1, ok("made")).await;
        }
        let waiting = w.run(&run).await;
        let kind = waiting.steps[1].kind.clone();
        assert_eq!(
            waiting.needs_you.first().map(|n| n.message.as_str()),
            Some("Approve x of demo"),
            "{kind}"
        );
        assert!(
            waiting.steps[1]
                .output_preview
                .as_deref()
                .is_some_and(|o| o.contains("made")),
            "{kind}"
        );
        assert!(w.runner.started().iter().all(|s| s.0 != "b"));
        w.runs
            .decide(run.id, "x", decision(StepDecision::Approve, &[]))
            .await
            .must();
        let b = w.runner.started().into_iter().find(|s| s.0 == "b").must();
        assert!(b.2.contains("made"), "{kind}: {}", b.2);
        assert_eq!(w.run(&run).await.steps[1].state, StepState::Done);
        assert_eq!(merges(&w), 0);
    }
}

/// A second decision on `a` of `run`, refused as no decision pending.
async fn refused_again(w: &RunWorld, run: &FlowRun, decision: StepDecisionRequest) {
    match w.runs.decide(run.id, "a", decision).await {
        Err(FlowRunError::NoDecisionPending(step)) => assert_eq!(step, "a"),
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn approving_twice_is_refused_while_the_merge_is_owed_and_after() {
    // `held`: the merge stays owed until the test answers it; `deferred`: the
    // runner answers it from another task, as the daemon's does.
    for deferred in [false, true] {
        let w = RunWorld::new().await;
        if deferred {
            w.runner.deferred();
        } else {
            w.runner.hold_merges();
        }
        let run = w
            .begin(flow(
                vec![trigger("t"), day(agent("a")), agent("b")],
                vec![seq("t", "a"), seq("a", "b")],
            ))
            .await;
        w.exit(&run, "a", 1, ok("made")).await;
        let approve = || decision(StepDecision::Approve, &[]);
        w.runs.decide(run.id, "a", approve()).await.must();
        // At once: the merge owed (or, deferred, perhaps made meanwhile).
        refused_again(&w, &run, approve()).await;
        refused_again(&w, &run, decision(StepDecision::Reject, &[])).await;
        assert_eq!(merges(&w), 1, "deferred {deferred}");
        if !deferred {
            w.report(&run, "a", 1, StepEvent::Release).await;
        }
        wait_until("b's start", || {
            w.runner.started().iter().any(|s| s.0 == "b")
        })
        .await;
        // Merged and gone on: refused too.
        assert_eq!(w.run(&run).await.steps[1].state, StepState::Done);
        refused_again(&w, &run, approve()).await;
        assert_eq!(merges(&w), 1, "deferred {deferred}");
        let b_starts = w.runner.started().iter().filter(|s| s.0 == "b").count();
        assert_eq!(b_starts, 1, "deferred {deferred}");
    }
}
