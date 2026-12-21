mod common;

use chrono::TimeDelta;
use common::*;
use helmsmith_flows_service::engine::{StartReason, StepEvent};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_protocol::flow_run::{NeedsYouReason, RunState, StepState};
use serde_json::{json, Value};

#[tokio::test]
async fn an_error_is_tried_again_after_its_backoff() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(
                    agent("a"),
                    json!({"retry": {"maxAttempts": 3, "backoff": {"kind": "exponential", "baseMs": 1000}}}),
                ),
            ],
            vec![seq("t", "a")],
        ))
        .await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    assert_eq!(
        states(&w.run(&run).await)[1],
        ("a".into(), StepState::Waiting, 2)
    );
    assert_eq!(w.runs.next_wake(), Some(t("2026-12-29T10:00:01Z")));
    w.clock.advance(TimeDelta::milliseconds(999));
    w.runs.fire_due().await;
    assert_eq!(w.runner.started().len(), 1);
    w.clock.advance(TimeDelta::milliseconds(1));
    w.runs.fire_due().await;
    let second = &w.runner.started()[1];
    assert_eq!(
        (
            second.1,
            matches!(&second.3, StartReason::Retry { after } if after == "Flaky")
        ),
        (2, true)
    );
    w.exit(&run, "a", 2, err("Flaky")).await;
    assert_eq!(w.runs.next_wake(), Some(t("2026-12-29T10:00:03Z"))); // 2,000 ms: base × 2
}

#[tokio::test]
async fn an_exit_after_the_time_limit_is_dropped() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 60000})),
                agent("b"),
            ],
            vec![seq("t", "a"), error_edge("a", "b", &["Timeout"])],
        ))
        .await;
    // The agent's own turn begins: its time limit is armed.
    w.turn_began(&run, "a", 1).await;
    w.clock.advance(TimeDelta::seconds(60));
    w.runs.fire_due().await;
    let after = w.run(&run).await;
    assert_eq!(w.runner.stopped(), [("a".to_owned(), 1)]);
    assert_eq!(after.steps[1].error_name.as_deref(), Some("Timeout"));
    assert_eq!(
        after.steps[1].error_message.as_deref(),
        Some("a ran past its time limit of 60000 ms.")
    );
    assert_eq!(states(&after)[2], ("b".into(), StepState::Running, 1));
    assert!(w.store.owed_stops().await.must().is_empty());
    let before = w.store.stored_run(run.id).await.must().must();
    w.exit(&run, "a", 1, ok("late")).await;
    assert_eq!(
        w.store.stored_run(run.id).await.must().must().steps,
        before.steps
    );
}

#[tokio::test]
async fn a_time_limit_the_store_could_not_apply_is_kept_for_later() {
    let w = RunWorld::new().await;
    let _run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 60000})),
            ],
            vec![seq("t", "a")],
        ))
        .await;
    // The agent's own turn begins: its time limit is armed.
    w.turn_began(&_run, "a", 1).await;
    w.clock.advance(TimeDelta::seconds(60));
    // No run row can be written while the trigger stands.
    sqlx::query(
        "CREATE TRIGGER held BEFORE UPDATE ON flow_runs \
         BEGIN SELECT RAISE(ABORT, 'held'); END",
    )
    .execute(w.store.writer())
    .await
    .must();
    w.runs.fire_due().await;
    assert!(w.runner.stopped().is_empty());
    // Kept, and looked at again a minute on, not at once.
    assert_eq!(
        w.runs.next_wake(),
        Some(t("2026-12-29T10:01:00Z") + TimeDelta::seconds(60))
    );
    sqlx::query("DROP TRIGGER held")
        .execute(w.store.writer())
        .await
        .must();
    w.runs.fire_due().await;
    assert!(w.runner.stopped().is_empty());
    w.clock.advance(TimeDelta::seconds(60));
    w.runs.fire_due().await;
    assert_eq!(w.runner.stopped(), [("a".to_owned(), 1)]);
}

#[tokio::test]
async fn the_fixed_backoff_waits_its_ms_and_a_zero_wait_starts_at_once() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(
                    agent("a"),
                    json!({"retry": {"maxAttempts": 2, "backoff": {"kind": "fixed", "ms": 500}}}),
                ),
                with_policy(agent("b"), json!({"retry": {"maxAttempts": 2}})),
            ],
            vec![seq("t", "a"), seq("t", "b")],
        ))
        .await;
    w.exit(&run, "b", 1, err("Flaky")).await;
    // No backoff: the second try starts at once.
    let started: Vec<(String, u32)> = w.runner.started().into_iter().map(|s| (s.0, s.1)).collect();
    assert_eq!(started, [("a".into(), 1), ("b".into(), 1), ("b".into(), 2)]);
    w.exit(&run, "a", 1, err("Flaky")).await;
    assert_eq!(w.runs.next_wake(), Some(t("2026-12-29T10:00:00.500Z")));
    w.clock.advance(TimeDelta::milliseconds(500));
    w.runs.fire_due().await;
    assert_eq!(
        w.runner.started().last().map(|s| (s.0.clone(), s.1)),
        Some(("a".into(), 2))
    );
}

#[tokio::test]
async fn a_retry_gets_the_same_input() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(
                    agent("a"),
                    json!({"retry": {"maxAttempts": 2, "backoff": {"kind": "fixed", "ms": 1000}}}),
                ),
                agent("b"),
                transform("x", lit(json!("later"))),
            ],
            vec![seq("t", "a"), seq("t", "b"), seq("b", "x")],
        ))
        .await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    w.exit(&run, "b", 1, ok("from b")).await;
    assert_eq!(w.run(&run).await.nodes.must()["x"], json!("later"));
    w.clock.advance(TimeDelta::seconds(1));
    w.runs.fire_due().await;
    let second = w
        .runner
        .started()
        .into_iter()
        .find(|s| s.0 == "a" && s.1 == 2)
        .must();
    assert_eq!(second.2, "Do the thing.");
    let row = w
        .store
        .stored_run(run.id)
        .await
        .must()
        .must()
        .steps
        .into_iter()
        .find(|r| r.step_id == "a" && r.attempt == 2)
        .must();
    assert_eq!(row.input_text.as_deref(), Some("Do the thing."));
}

#[tokio::test]
async fn a_retry_budget_is_per_arrival() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(
                    agent("a"),
                    json!({"retry": {"maxAttempts": 2, "backoff": {"kind": "exponential", "baseMs": 1000}}}),
                ),
                gate("g", &[(lit(json!(false)), "no")]),
            ],
            vec![seq("t", "a"), seq("a", "g"), reject("g", "a", Some(5), None)],
        ))
        .await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    w.clock.advance(TimeDelta::seconds(1));
    w.runs.fire_due().await;
    w.exit(&run, "a", 2, ok("made")).await;
    // Sent back: attempt 3, a new count.
    let third = w.runner.started()[2].clone();
    assert_eq!(third.1, 3);
    assert!(matches!(third.3, StartReason::SentBack { .. }));
    w.exit(&run, "a", 3, err("Flaky")).await;
    // The first try's wait again: 1,000 ms.
    assert_eq!(w.runs.next_wake(), Some(t("2026-12-29T10:00:02Z")));
    w.clock.advance(TimeDelta::seconds(1));
    w.runs.fire_due().await;
    let fourth = w.runner.started()[3].clone();
    assert_eq!(fourth.1, 4);
    assert!(matches!(fourth.3, StartReason::Retry { .. }));
    w.exit(&run, "a", 4, err("Flaky")).await;
    let after = w.run(&run).await;
    assert_eq!(w.runner.started().len(), 4);
    assert_eq!(
        (after.state, after.failure.as_deref()),
        (
            RunState::Failed,
            Some("a ended with Flaky, and the flow has no path for it.")
        )
    );
}

#[tokio::test]
async fn a_reject_is_never_tried_again() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                with_policy(
                    gate("g", &[(lit(json!(false)), "no")]),
                    json!({"retry": {"maxAttempts": 5}}),
                ),
            ],
            vec![seq("t", "a"), seq("a", "g")],
        ))
        .await;
    w.exit(&run, "a", 1, ok("made")).await;
    let after = w.run(&run).await;
    assert_eq!(after.steps[2].attempts.len(), 1);
    assert_eq!(after.state, RunState::Done);
}

#[tokio::test]
async fn on_error_continue_turns_the_last_error_into_an_empty_success() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(
                    agent("a"),
                    json!({"retry": {"maxAttempts": 2}, "onError": "continue"}),
                ),
                agent("b"),
                with(agent("j"), "joinStrategy", json!("all")),
            ],
            vec![seq("t", "a"), seq("t", "b"), seq("a", "j"), seq("b", "j")],
        ))
        .await;
    w.exit(&run, "b", 1, ok("from b")).await;
    w.exit(&run, "a", 1, err("Flaky")).await;
    w.exit(&run, "a", 2, err("Flaky")).await;
    let after = w.run(&run).await;
    let j = w.runner.started().into_iter().find(|s| s.0 == "j").must();
    assert_eq!(j.2, "");
    assert!(!after.nodes.must().contains_key("a"));
    assert_eq!(after.steps[1].state, StepState::Failed);
}

#[tokio::test]
async fn on_error_fallback_takes_the_fallback_edge() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"onError": "fallback"})),
                agent("b"),
                agent("c"),
            ],
            vec![seq("t", "a"), seq("a", "b"), fallback("a", "c")],
        ))
        .await;
    w.exit(&run, "a", 1, err("Boom")).await;
    let started: Vec<String> = w.runner.started().into_iter().map(|s| s.0).collect();
    assert_eq!(started, ["a", "c"]);
    assert_eq!(w.run(&run).await.failure, None);
}

/// A reject cycle from `g` back to `p`, a side-effecting step, then on to
/// `a`.
fn side_effect_cycle() -> Value {
    flow(
        vec![
            trigger("t"),
            with(agent("p"), "effect", json!("side-effecting")),
            agent("a"),
            gate("g", &[(lit(json!(false)), "no")]),
        ],
        vec![
            seq("t", "p"),
            seq("p", "a"),
            seq("a", "g"),
            reject("g", "p", Some(2), None),
        ],
    )
}

#[tokio::test]
async fn a_side_effecting_step_with_evidence_is_not_run_again() {
    let w = RunWorld::new().await;
    let run = w.begin(side_effect_cycle()).await;
    w.exit(&run, "p", 1, ok("pushed")).await;
    w.exit(&run, "a", 1, ok("made")).await;
    let started: Vec<(String, u32, String)> = w
        .runner
        .started()
        .into_iter()
        .map(|s| (s.0, s.1, s.2))
        .collect();
    assert_eq!(
        started,
        [
            ("p".into(), 1, "Do the thing.".into()),
            ("a".into(), 1, "pushed".into()),
            ("a".into(), 2, "pushed".into())
        ]
    );
    // t, p, a, g, then a again: p's reuse is no execution.
    assert_eq!(w.run(&run).await.executions, 5);
}

#[tokio::test]
async fn a_side_effecting_step_without_evidence_runs_again() {
    let w = RunWorld::new().await;
    let mut value = side_effect_cycle();
    value["edges"]
        .as_array_mut()
        .must()
        .push(error_edge("p", "a", &[]));
    let run = w.begin(value).await;
    w.exit(&run, "p", 1, err("Boom")).await;
    w.exit(&run, "a", 1, ok("made")).await;
    let started: Vec<(String, u32)> = w.runner.started().into_iter().map(|s| (s.0, s.1)).collect();
    assert_eq!(started, [("p".into(), 1), ("a".into(), 1), ("p".into(), 2)]);
}

#[tokio::test]
async fn a_step_that_needs_you_has_no_deadline_until_it_runs_again() {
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
    let deadline = |w: &RunWorld| {
        let store = w.store.clone();
        let id = run.id;
        async move {
            store
                .stored_run(id)
                .await
                .must()
                .must()
                .steps
                .into_iter()
                .find(|r| r.step_id == "a")
                .must()
                .deadline_at
        }
    };
    assert_eq!(deadline(&w).await, Some(t("2026-12-29T10:01:00Z")));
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
    assert_eq!(deadline(&w).await, None);
    w.clock.advance(TimeDelta::hours(2));
    w.runs.fire_due().await;
    assert!(w.runner.stopped().is_empty());
    assert_eq!(w.run(&run).await.state, RunState::NeedsYou);
    w.runs
        .exits()
        .report(run.id, "a", 1, StepEvent::Resumed)
        .await
        .must();
    assert_eq!(deadline(&w).await, Some(t("2026-12-29T12:01:00Z")));
}

#[tokio::test]
async fn the_two_hundred_and_first_execution_fails_the_run() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                transform("x", lit(json!("again"))),
                gate("g", &[(lit(json!(false)), "no")]),
            ],
            vec![
                seq("t", "x"),
                seq("x", "g"),
                reject("g", "x", Some(150), None),
            ],
        ))
        .await;
    let after = w.run(&run).await;
    assert_eq!(
        (after.state, after.failure.as_deref(), after.executions),
        (
            RunState::Failed,
            Some("This run stopped after 200 steps."),
            200
        )
    );

    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                gate("g", &[(lit(json!(false)), "no")]),
            ],
            vec![
                seq("t", "a"),
                seq("a", "g"),
                reject("g", "a", Some(150), None),
            ],
        ))
        .await;
    for attempt in 1..=100 {
        if w.run(&run).await.state != RunState::Running {
            break;
        }
        w.exit(&run, "a", attempt, ok("made")).await;
    }
    let after = w.run(&run).await;
    assert_eq!(
        (after.state, after.failure.as_deref(), after.executions),
        (
            RunState::Failed,
            Some("This run stopped after 200 steps."),
            200
        )
    );
    // a's 100th start was the 200th execution; the gate after it would have
    // been the 201st.
    assert_eq!(w.runner.started().len(), 100);
}

/// Everything stored for a run: its state's JSON and its rows' texts.
async fn stored_total(w: &RunWorld, run: helmsmith_protocol::ids::FlowRunId) -> usize {
    let stored = w.store.stored_run(run).await.must().must();
    stored.state_json.len()
        + stored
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
            .sum::<usize>()
}

const MIB: usize = 1024 * 1024;

#[tokio::test]
async fn a_run_whose_data_grows_past_8_mb_stops() {
    let w = RunWorld::new().await;
    let grow = json!({"kind": "object", "fields": {"a": path("$.nodes"), "b": path("$.nodes")}});
    // Begun without the world's 10-second limit: the engine's own steps
    // grow the run to 8 MB inside the begin, which takes seconds under
    // load, and no runner call is made that could hang on the lock.
    let new = w.new_run(flow(
        vec![
            trigger("t"),
            with_output(transform("x", grow), json!({"kind": "json"})),
            gate("g", &[(lit(json!(false)), "no")]),
        ],
        vec![
            seq("t", "x"),
            seq("x", "g"),
            reject("g", "x", Some(150), None),
        ],
    ));
    let run = w.runs.begin_unchecked(new).await.must();
    let after = w.run(&run).await;
    assert_eq!(
        (after.state, after.failure.as_deref()),
        (
            RunState::Failed,
            Some("The run's data grew past 8 MB, so the run stopped.")
        )
    );
    assert!(after.executions < 200, "{}", after.executions);
    let total = stored_total(&w, run.id).await;
    assert!(total > 4 * MIB && total <= 8 * MIB, "{total}");
    let stored = w.store.stored_run(run.id).await.must().must();
    let state: Value = serde_json::from_str(&stored.state_json).must();
    // Each `x` is `{a, b}` over the nodes, so its depth is its round.
    let depth = |mut v: &Value| {
        let mut n = 0;
        while let Some(next) = v.get("a").and_then(|nodes| nodes.get("x")) {
            v = next;
            n += 1;
        }
        n
    };
    let rounds = after
        .steps
        .iter()
        .find(|s| s.id == "x")
        .must()
        .attempts
        .iter()
        .filter(|a| a.state == StepState::Done)
        .count();
    assert_eq!(depth(&state["flow"]["nodes"]["x"]) + 1, rounds);
}

#[tokio::test]
async fn large_outputs_of_the_engine_s_own_steps_keep_only_their_preview() {
    let w = RunWorld::new().await;
    let run = large_outputs_run(&w).await;
    let after = w.run(&run).await;
    assert_eq!(
        (after.state, after.failure.as_deref()),
        (
            RunState::Failed,
            Some("g turned the work down 50 times, the most the flow allows.")
        )
    );
    let stored = w.store.stored_run(run.id).await.must().must();
    for row in stored.steps.iter().filter(|r| r.step_id == "x") {
        assert!(
            row.output_text.as_deref().must().chars().count() <= 2_000,
            "{}",
            row.attempt
        );
    }
    assert!(stored_total(&w, run.id).await <= 8 * MIB);
}

async fn large_outputs_run(w: &RunWorld) -> helmsmith_protocol::flow_run::FlowRun {
    let mut new = w.new_run(flow(
        vec![
            trigger("t"),
            transform("x", path("$.input.intent.big")),
            gate("g", &[(lit(json!(false)), "no")]),
        ],
        vec![
            seq("t", "x"),
            seq("x", "g"),
            reject("g", "x", Some(50), None),
        ],
    ));
    new.input = json!({"intent": {"title": "Show applicants' hometowns", "big": "b".repeat(MIB)}});
    w.runs.begin_unchecked(new).await.must()
}

#[tokio::test]
async fn a_large_output_fanned_out_stops_at_8_mb() {
    let w = RunWorld::new().await;
    let agents = ["a1", "a2", "a3", "a4", "a5"];
    let mut nodes = vec![trigger("t"), transform("x", path("$.input.intent.big"))];
    let mut edges = vec![seq("t", "x")];
    for a in agents {
        nodes.push(agent(a));
        edges.push(seq("x", a));
    }
    let mut new = w.new_run(flow(nodes, edges));
    new.input =
        json!({"intent": {"title": "Show applicants' hometowns", "big": "b".repeat(2 * MIB)}});
    let run = w.runs.begin_unchecked(new).await.must();
    let after = w.run(&run).await;
    assert_eq!(
        (after.state, after.failure.as_deref()),
        (
            RunState::Failed,
            Some("The run's data grew past 8 MB, so the run stopped.")
        )
    );
    assert!(w.runner.started().len() < 3);
    assert!(stored_total(&w, run.id).await <= 8 * MIB);
}

#[tokio::test]
async fn the_running_size_matches_what_is_stored() {
    let w = RunWorld::new().await;
    let run = large_outputs_run(&w).await;
    let kept = w.runs.stored_bytes(run.id).await.must();
    let total = stored_total(&w, run.id).await;
    assert!(kept >= total, "{kept} < {total}");
    assert!(
        kept - total <= total / 100,
        "{kept} is more than 1% above {total}"
    );
}

/// Fails unless the run's running size is what is stored, at most 1% over.
async fn size_matches(w: &RunWorld, run: helmsmith_protocol::ids::FlowRunId) {
    let kept = w.runs.stored_bytes(run).await.must();
    let total = stored_total(w, run).await;
    assert!(kept >= total, "{kept} < {total}");
    assert!(
        kept - total <= total / 100,
        "{kept} is more than 1% above {total}"
    );
}

#[tokio::test]
async fn the_running_size_counts_the_runner_s_rows_across_events() {
    let w = RunWorld::new().await;
    let run = w
        .begin(flow(
            vec![trigger("t"), agent("a"), agent("b"), agent("c")],
            vec![seq("t", "a"), seq("a", "b"), seq("b", "c")],
        ))
        .await;
    // An agent's row keeps its whole output, so the rows' part of the size
    // must be read back from the store at the next event.
    w.exit(&run, "a", 1, ok(&"a".repeat(MIB))).await;
    size_matches(&w, run.id).await;
    w.exit(&run, "b", 1, ok(&"b".repeat(MIB / 2))).await;
    size_matches(&w, run.id).await;
    assert!(stored_total(&w, run.id).await > MIB + MIB / 2);
}

#[tokio::test]
async fn the_timer_fires_what_is_due_without_a_sleep_in_the_test() {
    let w = RunWorld::new().await;
    let _run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 90000})),
            ],
            vec![seq("t", "a")],
        ))
        .await;
    // The agent's own turn begins: its time limit is armed.
    w.turn_began(&_run, "a", 1).await;
    // Time is paused once the store's connection is open and the run
    // written: the store's pool waits for a connection under a time limit,
    // which paused time would end at once.
    tokio::time::pause();
    w.runs.spawn_timer();
    // The store answers from its own thread, so a yield gives it time to,
    // rather than the clock: the bound is in yields, never in time.
    let settle = || async {
        for _ in 0..10_000 {
            tokio::task::yield_now().await;
        }
    };
    settle().await;
    w.clock.advance(TimeDelta::seconds(60));
    tokio::time::advance(std::time::Duration::from_secs(60)).await;
    settle().await;
    assert!(w.runner.stopped().is_empty());
    w.clock.advance(TimeDelta::seconds(30));
    tokio::time::advance(std::time::Duration::from_secs(30)).await;
    for _ in 0..100_000 {
        if !w.runner.stopped().is_empty() {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(w.runner.stopped(), [("a".to_owned(), 1)]);
}

#[tokio::test]
async fn a_waiting_timer_keeps_no_task_of_the_scope_busy() {
    let w = RunWorld::new().await;
    let _run = w
        .begin(flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 90000})),
            ],
            vec![seq("t", "a")],
        ))
        .await;
    w.runs.spawn_timer();
    for _ in 0..1_000 {
        tokio::task::yield_now().await;
    }
    // The daemon's idle exit counts the scope's tasks: a run that waits
    // must not keep it up.
    assert_eq!(w.tasks.active_count(), 0);
    w.tasks.cancel();
}

#[tokio::test]
async fn an_agent_step_s_time_limit_waits_for_its_turn() {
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
    let row = |w: &RunWorld| {
        let store = w.store.clone();
        let id = run.id;
        async move {
            store
                .stored_run(id)
                .await
                .must()
                .must()
                .steps
                .into_iter()
                .find(|r| r.step_id == "a")
                .must()
        }
    };
    let time_left = |w: &RunWorld| {
        let store = w.store.clone();
        let id = run.id;
        async move {
            let stored = store.stored_run(id).await.must().must();
            let state: Value = serde_json::from_str(&stored.state_json).must();
            state["book"]["time_left"]["a"].clone()
        }
    };
    assert_eq!(
        row(&w).await.deadline_at,
        None,
        "no limit while it waits for its turn"
    );
    w.clock.advance(TimeDelta::seconds(5));
    w.turn_began(&run, "a", 1).await;
    assert_eq!(row(&w).await.deadline_at, Some(t("2026-12-29T10:01:05Z")));
    w.clock.advance(TimeDelta::seconds(10));
    w.report(
        &run,
        "a",
        1,
        StepEvent::NeedsYou {
            reason: NeedsYouReason::Agent,
            message: "Red or blue?".into(),
        },
    )
    .await;
    assert_eq!(row(&w).await.deadline_at, None);
    assert_eq!(time_left(&w).await, json!(50000));
    w.clock.advance(TimeDelta::hours(1));
    w.report(&run, "a", 1, StepEvent::Resumed).await;
    assert_eq!(
        row(&w).await.deadline_at,
        Some(t("2026-12-29T11:00:15Z") + TimeDelta::seconds(50))
    );
    assert_eq!(time_left(&w).await, Value::Null, "taken back once armed");
    // A state stored without `time_left` reads.
    let stored = w.store.stored_run(run.id).await.must().must();
    assert!(!stored.state_json.contains("time_left"));
    assert!(w.runs.get(run.id, false).await.is_ok());
}
