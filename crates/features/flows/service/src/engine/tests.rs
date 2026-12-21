//! The engine in memory: a [`Sim`] applies events to a run and keeps every
//! action asked for, with no store, no lock and no runner.

use chrono::{DateTime, Utc};
use helmsmith_flow_spec::check::check_flow;
use helmsmith_flow_spec::run::ExitKind;
use helmsmith_protocol::flow::FlowNotRun;
use helmsmith_protocol::flow_run::{RunState, StepState};
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId};
use serde_json::{json, Map, Value};

use super::run::step_states;
use super::testing::*;
use super::*;

struct Sim {
    run: Run,
    actions: Vec<Action>,
    now: DateTime<Utc>,
}

fn ctx(now: DateTime<Utc>) -> Ctx {
    Ctx {
        now,
        agents_at_once: 16,
    }
}

impl Sim {
    fn begin(flow: Value) -> Sim {
        Sim::begin_with(flow, |_| {})
    }

    fn begin_with(flow: Value, change: impl FnOnce(&mut NewRun)) -> Sim {
        let mut new = new_run(flow);
        change(&mut new);
        let now = t("2026-12-29T10:00:00Z");
        let mut run = first_run(FlowRunId::new(), &new, now);
        let actions = apply(&mut run, Event::Ready, &ctx(now));
        Sim { run, actions, now }
    }

    /// The runner reports the exit; a merge it is then asked for is made at
    /// once (`Release`), as a runner whose merges go through, unless `held`.
    fn exit(&mut self, step: &str, attempt: u32, exit: StepExit) -> Vec<Action> {
        let mut actions = apply(
            &mut self.run,
            Event::Exit {
                step: step.into(),
                attempt,
                event: StepEvent::Exited(exit),
            },
            &ctx(self.now),
        );
        let mut at = 0;
        while at < actions.len() {
            if let Action::Act {
                step,
                attempt,
                action: StepAction::MergeWork,
            } = actions[at].clone()
            {
                let more = apply(
                    &mut self.run,
                    Event::Exit {
                        step,
                        attempt,
                        event: StepEvent::Release,
                    },
                    &ctx(self.now),
                );
                actions.extend(more);
            }
            at += 1;
        }
        self.actions.extend(actions.iter().cloned());
        actions
    }

    /// Every start asked for: step, attempt, input and reason.
    fn started(&self) -> Vec<(String, u32, String, StartReason)> {
        self.actions
            .iter()
            .filter_map(|a| match a {
                Action::Start(s) => Some((
                    s.step.id.clone(),
                    s.attempt,
                    s.input.clone(),
                    s.reason.clone(),
                )),
                Action::Stop { .. } | Action::Act { .. } => None,
            })
            .collect()
    }

    fn started_steps(&self) -> Vec<String> {
        self.started().into_iter().map(|s| s.0).collect()
    }

    fn states(&self) -> Vec<(String, StepState, u32)> {
        step_states(&self.run)
    }

    fn nodes(&self) -> &Map<String, Value> {
        &self.run.state.nodes
    }

    fn row(&self, step: &str, attempt: u32) -> &crate::rows::runs::StepRow {
        self.run.row_of(step, attempt).unwrap()
    }
}

fn s(step: &str, state: StepState, attempt: u32) -> (String, StepState, u32) {
    (step.into(), state, attempt)
}

#[test]
fn the_trigger_is_done_at_the_start_and_its_output_reaches_the_first_step() {
    let sim = Sim::begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    assert_eq!(
        sim.states(),
        [s("t", StepState::Done, 1), s("a", StepState::Running, 1)]
    );
    assert_eq!(
        (sim.run.row.state, sim.run.row.executions),
        (RunState::Running, 2)
    );
    let started = sim.started();
    assert_eq!(
        (started[0].0.as_str(), started[0].1, started[0].2.as_str()),
        ("a", 1, "Do the thing.")
    );
    assert!(matches!(started[0].3, StartReason::First));
    assert_eq!(sim.nodes()["t"], json!("Do the thing."));
    assert_eq!(sim.row("a", 1).input_text.as_deref(), Some("Do the thing."));
}

#[test]
fn every_sequence_edge_fires_and_a_true_conditional_suppresses_them() {
    let fan = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("t", "b")],
    ));
    assert_eq!(fan.started_steps(), ["a", "b"]);
    let picked = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c")],
        vec![
            cond(
                "t",
                "a",
                cmp(
                    path("$.input.intent.title"),
                    "startsWith",
                    lit(json!("Show")),
                ),
            ),
            seq("t", "b"),
            seq("t", "c"),
        ],
    ));
    assert_eq!(picked.started_steps(), ["a"]);
    assert_eq!(
        picked.states()[2..],
        [s("b", StepState::Waiting, 0), s("c", StepState::Waiting, 0)]
    );
}

#[test]
fn a_gate_s_reject_goes_back_while_its_attempts_last_then_fails_the_run() {
    let a = with_output(agent("a"), json!({"kind": "json"}));
    let mut sim = Sim::begin(flow(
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
    ));
    for attempt in 1..=2 {
        sim.exit("a", attempt, ok("{\"ok\": false}"));
    }
    let started = sim.started();
    assert_eq!(started.len(), 2);
    let StartReason::SentBack { payload } = &started[1].3 else {
        panic!("not sent back")
    };
    assert_eq!(
        (payload.reason.as_str(), payload.attempt),
        ("review not ok", 1.0)
    );
    assert_eq!(sim.run.row.state, RunState::Failed);
    assert_eq!(
        sim.run.row.failure.as_deref(),
        Some("g turned the work down 2 times, the most the flow allows.")
    );
    // The routed reject's row is done with the reason; the last one failed.
    assert_eq!(
        (
            sim.row("g", 1).state,
            sim.row("g", 1).output_text.as_deref()
        ),
        (StepState::Done, Some("review not ok"))
    );
    let last = sim.row("g", 2);
    assert_eq!(
        (
            last.state,
            last.error_name.as_deref(),
            last.error_message.as_deref()
        ),
        (StepState::Failed, None, Some("review not ok"))
    );
}

#[test]
fn a_reject_escalates_when_the_flow_says_so() {
    let mut sim = Sim::begin(flow(
        vec![
            trigger("t"),
            agent("a"),
            gate("g", &[(lit(json!(false)), "no")]),
            agent("fix"),
        ],
        vec![
            seq("t", "a"),
            seq("a", "g"),
            reject(
                "g",
                "a",
                Some(2),
                Some(json!({"kind": "escalate", "to": "fix"})),
            ),
        ],
    ));
    sim.exit("a", 1, ok("one"));
    sim.exit("a", 2, ok("two"));
    assert_eq!(sim.started_steps(), ["a", "a", "fix"]);
    assert_eq!(
        (sim.run.row.state, sim.run.row.failure.as_deref()),
        (RunState::Running, None)
    );
}

#[test]
fn a_reject_exit_without_a_reject_edge_falls_through_as_flow_spec_routes_it() {
    let mut sim = Sim::begin(flow(
        vec![
            trigger("t"),
            agent("a"),
            gate("g", &[(lit(json!(false)), "not yet")]),
            agent("b"),
        ],
        vec![seq("t", "a"), seq("a", "g"), seq("g", "b")],
    ));
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.started_steps(), ["a", "b"]);
    let last = sim.run.state.last_exit.clone().unwrap();
    assert_eq!((last.node_id.as_str(), last.kind), ("g", ExitKind::Reject));
    assert_eq!(
        sim.run.state.rejection_payload.as_ref().unwrap().reason,
        "not yet"
    );
}

#[test]
fn a_last_gate_that_rejects_ends_its_branch() {
    let mut text_flow = flow(
        vec![
            trigger("t"),
            agent("a"),
            gate("g", &[(lit(json!(false)), "no")]),
        ],
        vec![seq("t", "a"), seq("a", "g")],
    );
    text_flow["output"] = json!({"kind": "agent-text"});
    let mut sim = Sim::begin(text_flow);
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.run.row.state, RunState::Done);
    assert_eq!(sim.run.row.output_json.as_deref(), Some("\"made\""));
    assert!(sim.run.steps.iter().all(|r| r.state != StepState::Failed));
}

#[test]
fn an_error_goes_to_the_edge_that_names_it_then_the_catch_all() {
    let edges = || {
        vec![
            seq("t", "a"),
            error_edge("a", "b", &["Timeout"]),
            error_edge("a", "c", &[]),
        ]
    };
    let nodes = || {
        vec![
            trigger("t"),
            with_output(agent("a"), json!({"kind": "json"})),
            agent("b"),
            agent("c"),
        ]
    };
    let mut named = Sim::begin(flow(nodes(), edges()));
    named.exit("a", 1, err("Timeout"));
    assert_eq!(named.started_steps(), ["a", "b"]);
    let mut caught = Sim::begin(flow(nodes(), edges()));
    caught.exit("a", 1, ok("not json"));
    assert_eq!(caught.started_steps(), ["a", "c"]);
    assert_eq!(
        caught.row("a", 1).error_name.as_deref(),
        Some("OutputParseError")
    );
}

#[test]
fn an_error_no_edge_takes_fails_the_run_and_holds_new_starts() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c"), agent("d")],
        vec![seq("t", "a"), seq("t", "b"), seq("b", "c"), seq("c", "d")],
    ));
    sim.exit("a", 1, err("Boom"));
    assert_eq!(sim.run.row.state, RunState::Running);
    let failure = "a ended with Boom, and the flow has no path for it.";
    assert_eq!(sim.run.row.failure.as_deref(), Some(failure));
    sim.exit("b", 1, ok("from b"));
    assert_eq!(sim.started_steps(), ["a", "b"]);
    assert_eq!(
        sim.run
            .book
            .held
            .iter()
            .map(|h| (h.step.as_str(), h.input.as_str()))
            .collect::<Vec<_>>(),
        [("c", "from b")]
    );
    assert_eq!(sim.run.row.state, RunState::Failed);
    assert_eq!(sim.run.row.failure.as_deref(), Some(failure));
    assert_eq!(
        sim.states()[3..],
        [
            s("c", StepState::Waiting, 0),
            s("d", StepState::NotReached, 0)
        ]
    );
}

#[test]
fn a_fallback_edge_fires_when_no_other_edge_does() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), fallback("a", "b")],
    ));
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.started_steps(), ["a", "b"]);
    assert_eq!(sim.started()[1].2, "made");
}

#[test]
fn joins_count_success_exits_of_their_forward_sources() {
    // After each source's exit (a, b, then c): whether `j` has started.
    let table = [
        (json!("all"), [false, false, true]),
        (json!("any"), [true, true, true]),
        (json!({"nOfM": 2}), [false, true, true]),
        (json!({"nOfM": 5}), [false, false, true]),
    ];
    for (join, want) in table {
        let mut sim = Sim::begin(flow(
            vec![
                trigger("t"),
                agent("a"),
                agent("b"),
                agent("c"),
                with(agent("j"), "joinStrategy", join.clone()),
            ],
            vec![
                seq("t", "a"),
                seq("t", "b"),
                seq("t", "c"),
                seq("a", "j"),
                seq("b", "j"),
                seq("c", "j"),
            ],
        ));
        let mut got = Vec::new();
        for source in ["a", "b", "c"] {
            sim.exit(source, 1, ok(source));
            got.push(sim.started_steps().contains(&"j".to_owned()));
        }
        assert_eq!(got, want, "{join}");
        let joins = sim.started_steps().iter().filter(|s| *s == "j").count();
        assert_eq!(joins, 1, "{join} starts once");
    }
}

#[test]
fn a_step_without_a_join_runs_once_per_arrival() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c")],
        vec![seq("t", "a"), seq("t", "b"), seq("a", "c"), seq("b", "c")],
    ));
    sim.exit("a", 1, ok("from a"));
    assert_eq!(sim.started_steps(), ["a", "b", "c"]);
    sim.exit("b", 1, ok("from b"));
    assert_eq!(sim.started_steps(), ["a", "b", "c"]);
    sim.exit("c", 1, ok("one"));
    let started = sim.started();
    assert_eq!((started[3].0.as_str(), started[3].1), ("c", 2));
    assert!(matches!(started[3].3, StartReason::First));
    assert_eq!(sim.run.row.executions, 5);
}

#[test]
fn a_waiting_arrival_keeps_the_input_of_its_arrival() {
    let mut sim = Sim::begin(flow(
        vec![
            trigger("t"),
            agent("a"),
            agent("b"),
            agent("c"),
            transform("x", lit(json!("later"))),
        ],
        vec![
            seq("t", "a"),
            seq("t", "b"),
            seq("a", "c"),
            seq("b", "c"),
            seq("b", "x"),
        ],
    ));
    sim.exit("a", 1, ok("from a"));
    assert_eq!(sim.started()[2].2, "from a");
    sim.exit("b", 1, ok("from b"));
    assert_eq!(sim.run.state.output, "later");
    sim.exit("c", 1, ok("c's own"));
    let second = &sim.started()[3];
    assert_eq!(
        (second.0.as_str(), second.1, second.2.as_str()),
        ("c", 2, "from b")
    );
    assert_eq!(sim.row("c", 2).input_text.as_deref(), Some("from b"));
}

#[test]
fn json_output_is_parsed_and_checked_against_its_schema() {
    let a = || {
        with_output(
            agent("a"),
            json!({"kind": "json", "schema": {"type": "object", "required": ["ok"]}}),
        )
    };
    let begin = || {
        Sim::begin(flow(
            vec![trigger("t"), a(), agent("b")],
            vec![seq("t", "a"), seq("a", "b"), error_edge("a", "b", &[])],
        ))
    };
    let mut not_json = begin();
    not_json.exit("a", 1, ok("not json"));
    let row = not_json.row("a", 1);
    assert_eq!(row.error_name.as_deref(), Some("OutputParseError"));
    assert!(
        row.error_message
            .as_deref()
            .unwrap()
            .starts_with("a's output is not JSON: "),
        "{row:?}"
    );
    assert!(!not_json.nodes().contains_key("a"));
    let mut breaks_schema = begin();
    breaks_schema.exit("a", 1, ok("{}"));
    let row = breaks_schema.row("a", 1);
    assert_eq!(row.error_name.as_deref(), Some("OutputSchemaViolation"));
    assert!(row
        .error_message
        .as_deref()
        .unwrap()
        .starts_with("a's output does not match its schema: "));
    assert!(!breaks_schema.nodes().contains_key("a"));
    let mut fits = begin();
    fits.exit("a", 1, ok("{\"ok\": true}"));
    assert_eq!(fits.nodes()["a"], json!({"ok": true}));
    assert_eq!(
        fits.row("a", 1).output_json.as_deref(),
        Some("{\"ok\": true}")
    );
}

#[test]
fn a_transform_writes_its_value_and_an_undefined_one_as_text() {
    let run = |expression: Value| {
        Sim::begin(flow(
            vec![trigger("t"), transform("x", expression), agent("a")],
            vec![seq("t", "x"), seq("x", "a")],
        ))
    };
    let object = run(path("$.input.intent"));
    assert_eq!(
        object.started()[0].2,
        "{\"title\":\"Show applicants' hometowns\"}"
    );
    let undefined = run(path("$.missing"));
    assert_eq!(undefined.started()[0].2, "undefined");
    assert_eq!(undefined.nodes()["x"], json!("undefined"));
}

#[test]
fn an_engine_step_s_row_keeps_its_preview_only() {
    let long = "é".repeat(2_001);
    let sim = Sim::begin(flow(
        vec![trigger("t"), transform("x", lit(json!(long))), agent("a")],
        vec![seq("t", "x"), seq("x", "a")],
    ));
    let row = sim.row("x", 1);
    let kept = row.output_text.as_deref().unwrap();
    assert_eq!((kept.chars().count(), kept.len()), (2_000, 4_000));
    assert!(kept.chars().all(|c| c == 'é'));
    assert_eq!(row.output_json, None);
    assert_eq!(sim.nodes()["x"], json!(long));
    let short = "b".repeat(1_999);
    assert_eq!(preview(&short), short);
}

#[test]
fn an_input_mapping_makes_the_step_s_input() {
    let sim = Sim::begin(flow(
        vec![
            trigger("t"),
            with(agent("a"), "input", path("$.input.intent.title")),
            with(
                agent("b"),
                "input",
                json!({"task": path("$.input.intent.title"), "review": path("$.nodes.t")}),
            ),
        ],
        vec![seq("t", "a"), seq("t", "b")],
    ));
    let inputs: Vec<String> = sim.started().into_iter().map(|s| s.2).collect();
    assert_eq!(
        inputs,
        [
            "Show applicants' hometowns",
            "{\"review\":\"Do the thing.\",\"task\":\"Show applicants' hometowns\"}"
        ]
    );
}

#[test]
fn the_last_exit_applied_sets_the_output() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("t", "b")],
    ));
    sim.exit("b", 1, ok("from b"));
    sim.exit("a", 1, ok("from a"));
    assert_eq!(sim.run.state.output, "from a");
    assert_eq!(sim.run.row.output_json.as_deref(), Some("\"from a\""));
}

#[test]
fn the_run_ends_done_with_its_output_contract() {
    let ended = |output: Value, text: &str| {
        let mut with_contract = flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]);
        with_contract["output"] = output;
        let mut sim = Sim::begin(with_contract);
        sim.exit("a", 1, ok(text));
        (
            sim.run.row.state,
            sim.run.row.output_json,
            sim.run.row.failure,
        )
    };
    assert_eq!(
        ended(json!({"kind": "agent-text"}), "made"),
        (RunState::Done, Some("\"made\"".to_owned()), None)
    );
    let structured =
        json!({"kind": "structured", "schema": {"type": "object", "required": ["ok"]}});
    assert_eq!(
        ended(structured.clone(), "{\"ok\": true}"),
        (RunState::Done, Some("{\"ok\":true}".to_owned()), None)
    );
    let (state, output, failure) = ended(structured, "not json");
    assert_eq!((state, output), (RunState::Failed, None));
    assert!(failure.unwrap().starts_with(
        "The flow's output does not match its contract: flow declares output.kind \
         'structured' but the terminal output is not valid JSON: "
    ));
}

#[test]
fn a_branch_ending_at_a_fail_terminal_fails_the_run_after_the_others() {
    let mut sim = Sim::begin(flow(
        vec![
            trigger("t"),
            agent("a"),
            with(
                transform("f", lit(json!("stop"))),
                "terminal",
                json!("fail"),
            ),
            agent("b"),
        ],
        vec![seq("t", "a"), seq("a", "f"), seq("t", "b")],
    ));
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.run.row.state, RunState::Running);
    assert_eq!(sim.row("b", 1).state, StepState::Running);
    sim.exit("b", 1, ok("from b"));
    assert_eq!(
        (
            sim.run.row.state,
            sim.run.row.failure.as_deref(),
            sim.run.row.output_json.as_deref()
        ),
        (
            RunState::Failed,
            Some("The flow ended at f, which ends the run as failed."),
            None
        )
    );
}

#[test]
fn steps_never_reached_are_not_reached_when_the_run_ends() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c")],
        vec![
            seq("t", "a"),
            cond("a", "b", lit(json!(false))),
            seq("b", "c"),
        ],
    ));
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.run.row.state, RunState::Done);
    assert_eq!(
        sim.states(),
        [
            s("t", StepState::Done, 1),
            s("a", StepState::Done, 1),
            s("b", StepState::NotReached, 0),
            s("c", StepState::NotReached, 0)
        ]
    );
}

#[test]
fn a_js_expression_fails_the_run_with_its_code() {
    let sim = Sim::begin(flow(
        vec![trigger("t"), agent("a")],
        vec![cond("t", "a", js("true"))],
    ));
    assert_eq!(
        (sim.run.row.state, sim.run.row.failure.as_deref()),
        (
            RunState::Failed,
            Some("The run stopped on an error in Helmsmith: expression_js.")
        )
    );
    assert!(sim.started().is_empty());
}

#[test]
fn an_exit_for_a_step_the_flow_lacks_changes_nothing() {
    let mut sim = Sim::begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let (row, steps, state) = (
        sim.run.row.clone(),
        sim.run.steps.clone(),
        sim.run.state.clone(),
    );
    assert!(sim.exit("zz", 1, ok("made")).is_empty());
    assert!(sim.exit("a", 9, ok("made")).is_empty());
    assert_eq!(
        (&sim.run.row, &sim.run.steps, &sim.run.state),
        (&row, &steps, &state)
    );
}

/// A runner that runs every step.
struct RunsAll;

#[async_trait::async_trait]
impl StepRunner for RunsAll {
    fn runs(&self, _step: &helmsmith_flow_spec::TaskStep) -> Result<(), NotBuilt> {
        Ok(())
    }
    async fn start(&self, _start: StepStart) -> Result<(), Refused> {
        Ok(())
    }
    async fn stop(&self, _run: FlowRunId, _step: &str, _attempt: u32) {}
    async fn status(&self, _run: FlowRunId, _step: &str, _attempt: u32) -> AttemptStatus {
        AttemptStatus::Running
    }
    async fn act(
        &self,
        _run: FlowRunId,
        _step: &str,
        _attempt: u32,
        _action: StepAction,
    ) -> Result<(), Refused> {
        Ok(())
    }
}

fn not_run(step: &str, message: &str) -> FlowNotRun {
    FlowNotRun {
        id: "not-built-yet".into(),
        step: Some(step.into()),
        message: message.into(),
    }
}

#[test]
fn not_built_lists_what_this_build_does_not_run() {
    let approval =
        json!({"approval": {"assigneeRole": "lead", "slaMs": 60000, "concurrency": "pessimistic"}});
    let value = flow(
        vec![
            trigger("t"),
            agent("a"),
            publish("p"),
            with(gate("g", &[(lit(json!(true)), "fine")]), "tags", approval),
        ],
        vec![seq("t", "a"), seq("a", "p"), seq("p", "g")],
    );
    let checked = check_flow(&value, "demo.flow.json").unwrap();
    assert_eq!(
        not_built(checked.flow(), &NotBuiltYet),
        [
            not_run("a", "Agent steps are not run by this Helmsmith yet."),
            not_run("p", "Publish steps are not run by this Helmsmith yet."),
        ]
    );
    // The engine runs approvals itself.
    assert_eq!(not_built(checked.flow(), &RunsAll), []);
}

#[test]
fn numbers_outside_their_range_are_refused_and_never_panic() {
    let value = flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"timeout": 1e300})),
            with_policy(agent("b"), json!({"retry": {"maxAttempts": 2.5}})),
            with_policy(
                agent("c"),
                json!({"retry": {"maxAttempts": 2, "backoff": {"kind": "exponential", "baseMs": -5, "multiplier": 1e300}}}),
            ),
            gate("g", &[(lit(json!(true)), "fine")]),
        ],
        vec![
            seq("t", "a"),
            seq("a", "b"),
            seq("b", "c"),
            seq("c", "g"),
            reject("g", "c", Some(1_000_000_000), None),
        ],
    );
    let checked = check_flow(&value, "demo.flow.json").unwrap();
    let lines = check_numbers(checked.flow());
    let steps: Vec<Option<&str>> = lines.iter().map(|l| l.step.as_deref()).collect();
    assert_eq!(
        steps,
        [Some("a"), Some("b"), Some("c"), Some("c"), Some("g")]
    );
    assert_eq!(
        lines[0],
        FlowNotRun {
            id: "number-out-of-range".into(),
            step: Some("a".into()),
            message: "a's timeout must be a whole number from 1 to 2,592,000,000, not 1e+300."
                .into()
        }
    );
    assert_eq!(
        lines[1].message,
        "b's retry.maxAttempts must be a whole number from 1 to 1,000, not 2.5."
    );
    assert_eq!(
        lines[2].message,
        "c's backoff.baseMs must be a whole number from 0 to 2,592,000,000, not -5."
    );
    assert_eq!(
        lines[3].message,
        "c's backoff.multiplier must be a finite number from 1 to 100, not 1e+300."
    );
    assert_eq!(
        lines[4].message,
        "g's reject edge's maxAttempts must be a whole number from 1 to 1,000, not 1000000000."
    );
    let at_bounds = flow(
        vec![
            trigger("t"),
            with_policy(
                agent("a"),
                json!({"timeout": 2_592_000_000_u64, "retry": {"maxAttempts": 1000,
                    "backoff": {"kind": "exponential", "baseMs": 2_592_000_000_u64,
                        "multiplier": 100, "maxMs": 2_592_000_000_u64}}}),
            ),
            with(agent("j"), "joinStrategy", json!({"nOfM": 1000})),
        ],
        vec![seq("t", "a"), seq("a", "j")],
    );
    let checked = check_flow(&at_bounds, "demo.flow.json").unwrap();
    assert!(check_numbers(checked.flow()).is_empty());
    let sim = Sim::begin(at_bounds);
    assert_eq!(sim.started_steps(), ["a"]);
}

#[test]
fn numbers_one_past_their_bounds_are_refused() {
    // Above and below (flow-spec itself refuses a count below 1).
    let past_bounds = flow(
        vec![
            trigger("t"),
            with_policy(
                agent("a"),
                json!({"timeout": 2_592_000_001_u64, "retry": {"maxAttempts": 1001,
                    "backoff": {"kind": "exponential", "baseMs": 2_592_000_001_u64,
                        "multiplier": 100.5, "maxMs": 2_592_000_001_u64}}}),
            ),
            with_policy(
                agent("b"),
                json!({"timeout": 0, "retry": {"maxAttempts": 1,
                    "backoff": {"kind": "fixed", "ms": 2_592_000_001_u64}}}),
            ),
            with_policy(
                agent("c"),
                json!({"retry": {"maxAttempts": 1,
                    "backoff": {"kind": "exponential", "baseMs": -1, "multiplier": 0.5}}}),
            ),
            with(agent("j"), "joinStrategy", json!({"nOfM": 1001})),
            gate("g", &[(lit(json!(true)), "fine")]),
        ],
        vec![
            seq("t", "a"),
            seq("a", "b"),
            seq("b", "j"),
            seq("j", "c"),
            seq("c", "g"),
            reject("g", "c", Some(1001), None),
        ],
    );
    let checked = check_flow(&past_bounds, "demo.flow.json").unwrap();
    let messages: Vec<String> = check_numbers(checked.flow())
        .into_iter()
        .map(|line| line.message)
        .collect();
    assert_eq!(
        messages,
        [
            "a's timeout must be a whole number from 1 to 2,592,000,000, not 2592000001.",
            "a's retry.maxAttempts must be a whole number from 1 to 1,000, not 1001.",
            "a's backoff.baseMs must be a whole number from 0 to 2,592,000,000, not 2592000001.",
            "a's backoff.multiplier must be a finite number from 1 to 100, not 100.5.",
            "a's backoff.maxMs must be a whole number from 0 to 2,592,000,000, not 2592000001.",
            "b's timeout must be a whole number from 1 to 2,592,000,000, not 0.",
            "b's backoff.ms must be a whole number from 0 to 2,592,000,000, not 2592000001.",
            "c's backoff.baseMs must be a whole number from 0 to 2,592,000,000, not -1.",
            "c's backoff.multiplier must be a finite number from 1 to 100, not 0.5.",
            "j's joinStrategy.nOfM must be a whole number from 1 to 1,000, not 1001.",
            "g's reject edge's maxAttempts must be a whole number from 1 to 1,000, not 1001.",
        ]
    );
}

fn applied(sim: &mut Sim, event: Event) -> Vec<Action> {
    let actions = apply(&mut sim.run, event, &ctx(sim.now));
    sim.actions.extend(actions.iter().cloned());
    actions
}

#[test]
fn stop_ends_every_live_attempt_and_owes_its_stop() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c")],
        vec![seq("t", "a"), seq("t", "b"), seq("b", "c")],
    ));
    let actions = applied(&mut sim, Event::Stop);
    assert_eq!(
        actions,
        [
            Action::Stop {
                step: "a".into(),
                attempt: 1
            },
            Action::Stop {
                step: "b".into(),
                attempt: 1
            }
        ]
    );
    assert_eq!(sim.run.row.state, RunState::Stopped);
    for step in ["a", "b"] {
        let row = sim.row(step, 1);
        assert_eq!(
            (
                row.state,
                row.stop_owed,
                row.note.as_deref(),
                row.error_name.as_deref()
            ),
            (StepState::Failed, true, Some("Stopped with the run."), None)
        );
    }
    assert_eq!(sim.states()[3], s("c", StepState::NotReached, 0));
    // An exit after Stop is dropped.
    assert!(sim.exit("a", 1, ok("late")).is_empty());
    assert_eq!(sim.row("a", 1).state, StepState::Failed);
}

#[test]
fn retry_from_starts_the_step_again_and_releases_the_held_steps() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c")],
        vec![seq("t", "a"), seq("t", "b"), seq("b", "c")],
    ));
    sim.exit("a", 1, err("Boom"));
    sim.exit("b", 1, ok("from b"));
    assert_eq!(sim.run.row.state, RunState::Failed);
    let actions = applied(&mut sim, Event::RetryFrom { step: "a".into() });
    let started: Vec<(String, u32, String, StartReason)> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Start(s) => Some((
                s.step.id.clone(),
                s.attempt,
                s.input.clone(),
                s.reason.clone(),
            )),
            Action::Stop { .. } | Action::Act { .. } => None,
        })
        .collect();
    assert_eq!(
        started,
        [
            ("a".into(), 2, "Do the thing.".into(), StartReason::Again),
            ("c".into(), 1, "from b".into(), StartReason::First)
        ]
    );
    assert_eq!(
        (sim.run.row.state, sim.run.row.failure.as_deref()),
        (RunState::Running, None)
    );
    assert!(sim.run.book.held.is_empty());
}

#[test]
fn again_ends_the_live_attempt_and_starts_the_next_with_its_input() {
    let mut sim = Sim::begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let actions = applied(&mut sim, Event::Again { step: "a".into() });
    assert_eq!(
        actions[0],
        Action::Stop {
            step: "a".into(),
            attempt: 1
        }
    );
    let Action::Start(second) = &actions[1] else {
        panic!("no start: {actions:?}")
    };
    assert_eq!(
        (second.attempt, second.input.as_str(), &second.reason),
        (2, "Do the thing.", &StartReason::Again)
    );
    assert!(sim.row("a", 1).stop_owed);
    assert!(sim.exit("a", 1, ok("late")).is_empty());
}

#[test]
fn stop_retry_and_again_change_nothing_on_a_run_in_the_wrong_state() {
    let mut sim = Sim::begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let before = (sim.run.row.clone(), sim.run.steps.clone());
    assert!(applied(&mut sim, Event::RetryFrom { step: "a".into() }).is_empty());
    assert!(applied(&mut sim, Event::Again { step: "zz".into() }).is_empty());
    assert_eq!((sim.run.row.clone(), sim.run.steps.clone()), before);
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.run.row.state, RunState::Done);
    let ended = (sim.run.row.clone(), sim.run.steps.clone());
    assert!(applied(&mut sim, Event::Stop).is_empty());
    assert!(applied(&mut sim, Event::Again { step: "a".into() }).is_empty());
    assert!(applied(&mut sim, Event::RetryFrom { step: "a".into() }).is_empty());
    assert_eq!((sim.run.row.clone(), sim.run.steps.clone()), ended);
}

/// An agent step `a` whose agent has `config`.
fn agent_with_config(config: Value) -> Value {
    json!({"id": "a", "kind": "agent",
        "config": {"agent": {"id": "a", "role": "Builder", "adapter": "claude-code-cli",
            "config": config}}})
}

#[test]
fn config_model_and_effort_are_checked_before_the_run() {
    let lines = |config: Value| -> Vec<String> {
        let checked = check_flow(
            &flow(
                vec![trigger("t"), agent_with_config(config)],
                vec![seq("t", "a")],
            ),
            "demo.flow.json",
        )
        .unwrap();
        check_numbers(checked.flow())
            .into_iter()
            .map(|line| line.message)
            .collect()
    };
    assert_eq!(
        lines(json!({"model": "no spaces allowed"})),
        ["a's config.model must be a model name, not no spaces allowed."]
    );
    assert_eq!(
        lines(json!({"effort": "extreme"})),
        ["a's config.effort must be one of low, medium, high, xhigh, max, not extreme."]
    );
    assert!(lines(json!({"model": "claude-sonnet-4-6", "effort": "xhigh"})).is_empty());
    assert!(lines(json!({})).is_empty());
}

#[test]
fn working_writes_the_attempt_s_ids_whatever_its_state_and_keeps_its_version() {
    let mut sim = Sim::begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    let intent = IntentId::new();
    let agent = AgentId::new();
    let version = sim.row("a", 1).version;
    let working = |agent_id| Event::Exit {
        step: "a".into(),
        attempt: 1,
        event: StepEvent::Working {
            intent_id: intent,
            agent_id,
        },
    };
    assert!(applied(&mut sim, working(None)).is_empty());
    assert_eq!(
        (sim.row("a", 1).intent_id, sim.row("a", 1).agent_id),
        (Some(intent), None)
    );
    assert_eq!(
        sim.row("a", 1).version,
        version,
        "the row keeps its version"
    );
    assert_eq!(sim.row("a", 1).state, StepState::Running);
    // After the attempt ended, and the run with it.
    sim.exit("a", 1, ok("made"));
    assert_eq!(sim.run.row.state, RunState::Done);
    applied(&mut sim, working(Some(agent)));
    assert_eq!(
        (sim.row("a", 1).agent_id, sim.row("a", 1).state),
        (Some(agent), StepState::Done)
    );
}

#[test]
fn a_start_carries_the_run_s_guidance() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    ));
    sim.run.state.steering = vec!["notes: keep the API stable".to_owned()];
    let actions = sim.exit("a", 1, ok("made"));
    let Some(Action::Start(b)) = actions.iter().find(|a| matches!(a, Action::Start(_))) else {
        panic!("b did not start: {actions:?}");
    };
    assert_eq!(b.guidance, ["notes: keep the API stable"]);
}

/// Applies `event` of `step`'s `attempt`, a merge it asks for left owed.
fn report(sim: &mut Sim, step: &str, attempt: u32, event: StepEvent) -> Vec<Action> {
    applied(
        sim,
        Event::Exit {
            step: step.into(),
            attempt,
            event,
        },
    )
}

#[test]
fn an_agent_success_makes_the_merge_owed() {
    let mut sim = Sim::begin(flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"timeout": 60000})),
            agent("b"),
        ],
        vec![seq("t", "a"), seq("a", "b")],
    ));
    report(&mut sim, "a", 1, StepEvent::TurnBegan);
    let actions = report(&mut sim, "a", 1, StepEvent::Exited(ok("made")));
    assert_eq!(
        actions,
        [Action::Act {
            step: "a".into(),
            attempt: 1,
            action: StepAction::MergeWork
        }]
    );
    let row = sim.row("a", 1);
    assert_eq!(
        (row.state, row.output_text.as_deref(), row.deadline_at),
        (StepState::Running, Some("made"), None)
    );
    assert!(!sim.started_steps().contains(&"b".to_owned()));
    // A gate's or a transform's success routes at once.
    let sim = Sim::begin(flow(
        vec![trigger("t"), transform("x", lit(json!("one"))), agent("b")],
        vec![seq("t", "x"), seq("x", "b")],
    ));
    assert_eq!(sim.started_steps(), ["b"]);
    assert!(sim.actions.iter().all(|a| !matches!(a, Action::Act { .. })));
}

#[test]
fn release_records_the_held_output_and_routes_it() {
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    ));
    report(&mut sim, "a", 1, StepEvent::Exited(ok("made")));
    let actions = report(&mut sim, "a", 1, StepEvent::Release);
    assert_eq!(sim.row("a", 1).state, StepState::Done);
    assert_eq!(sim.run.state.output, "made");
    let Some(Action::Start(b)) = actions.first() else {
        panic!("b did not start: {actions:?}");
    };
    assert_eq!(b.input, "made");
}

/// What `Conflict` makes of `a` under `routing` (its policy and edges).
fn conflicted(policy: Option<Value>, edges: Vec<Value>, extra: Vec<Value>) -> Sim {
    let a = match policy {
        Some(policy) => with_policy(agent("a"), policy),
        None => agent("a"),
    };
    let mut nodes = vec![trigger("t"), a];
    nodes.extend(extra);
    let mut all = vec![seq("t", "a")];
    all.extend(edges);
    let mut sim = Sim::begin(flow(nodes, all));
    report(&mut sim, "a", 1, StepEvent::Exited(ok("made")));
    report(
        &mut sim,
        "a",
        1,
        StepEvent::Conflict {
            message: "a could not be merged.".into(),
            merged: vec![],
        },
    );
    sim
}

#[test]
fn a_conflict_is_held_unless_an_edge_or_continue_takes_it() {
    let held = |sim: &Sim| {
        let row = sim.row("a", 1);
        row.state == StepState::NeedsYou
            && row.needs_you.as_ref().is_some_and(|n| {
                n.reason == helmsmith_protocol::flow_run::NeedsYouReason::MergeConflict
            })
            && row.output_text.as_deref() == Some("made")
    };
    // No edge: held, its output kept and counted.
    let sim = conflicted(None, vec![], vec![]);
    assert!(held(&sim));
    assert_eq!(sim.run.row.state, RunState::NeedsYou);
    // An error edge naming it, and a catch-all: the error exit, routed.
    for on in [vec!["MergeConflict"], vec![]] {
        let sim = conflicted(None, vec![error_edge("a", "fix", &on)], vec![agent("fix")]);
        assert_eq!(sim.row("a", 1).error_name.as_deref(), Some("MergeConflict"));
        assert!(sim.started_steps().contains(&"fix".to_owned()));
    }
    // Retries left: held, and no attempt 2.
    let sim = conflicted(Some(json!({"retry": {"maxAttempts": 2}})), vec![], vec![]);
    assert!(held(&sim));
    assert!(sim.run.row_of("a", 2).is_none());
    // A fallback: held, the fallback not taken.
    let sim = conflicted(
        Some(json!({"onError": "fallback"})),
        vec![fallback("a", "fb")],
        vec![agent("fb")],
    );
    assert!(held(&sim));
    assert!(!sim.started_steps().contains(&"fb".to_owned()));
    // `continue`: a success with an empty output and the note.
    let sim = conflicted(Some(json!({"onError": "continue"})), vec![], vec![]);
    let row = sim.row("a", 1);
    assert_eq!(
        (row.state, row.output_text.as_deref(), row.note.as_deref()),
        (
            StepState::Done,
            Some(""),
            Some("a's work was not merged: it stays on its own branch.")
        )
    );
}

#[test]
fn merge_refused_keeps_the_held_output_on_the_failed_row() {
    let mut sim = Sim::begin(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]));
    report(&mut sim, "a", 1, StepEvent::Exited(ok("made")));
    report(
        &mut sim,
        "a",
        1,
        StepEvent::Exited(StepExit::Error {
            name: "MergeRefused".into(),
            message: Some(
                "shop-web has no git identity for the merge, so a was not merged.".into(),
            ),
        }),
    );
    let row = sim.row("a", 1);
    assert_eq!(
        (row.state, row.output_text.as_deref()),
        (StepState::Failed, Some("made"))
    );
    assert_eq!(sim.run.row.state, RunState::Failed);
    let started_before = sim.started().len();
    let actions = applied(&mut sim, Event::RetryFrom { step: "a".into() });
    assert_eq!(
        actions,
        [Action::Act {
            step: "a".into(),
            attempt: 2,
            action: StepAction::MergeWork
        }]
    );
    let second = sim.row("a", 2);
    assert_eq!(
        (second.state, second.output_text.as_deref()),
        (StepState::Running, Some("made"))
    );
    assert_eq!(sim.started().len(), started_before, "no start");
}

#[test]
fn a_decision_on_a_step_not_waiting_on_its_approval_changes_nothing() {
    let a = with(
        agent("a"),
        "tags",
        json!({"approval": {"assigneeRole": "tech-lead", "slaMs": 86_400_000,
            "concurrency": "pessimistic"}}),
    );
    let mut sim = Sim::begin(flow(
        vec![trigger("t"), a, agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    ));
    let decide = |decision| Event::Decide {
        step: "a".into(),
        decision,
        steering: std::collections::BTreeMap::new(),
    };
    report(&mut sim, "a", 1, StepEvent::Exited(ok("made")));
    assert_eq!(
        applied(&mut sim, decide(StepDecision::Approve)),
        [Action::Act {
            step: "a".into(),
            attempt: 1,
            action: StepAction::MergeWork
        }]
    );
    // The merge owed: a second decision, either way, changes nothing.
    for decision in [StepDecision::Approve, StepDecision::Reject] {
        let before = (sim.row("a", 1).clone(), sim.run.state.clone());
        assert_eq!(applied(&mut sim, decide(decision)), [], "{decision:?}");
        assert_eq!((sim.row("a", 1).clone(), sim.run.state.clone()), before);
    }
    // Merged and gone on: the same.
    report(&mut sim, "a", 1, StepEvent::Release);
    assert_eq!(sim.row("a", 1).state, StepState::Done);
    let starts = sim.started().len();
    for decision in [StepDecision::Approve, StepDecision::Reject] {
        let before = (sim.row("a", 1).clone(), sim.run.state.clone());
        assert_eq!(applied(&mut sim, decide(decision)), [], "{decision:?}");
        assert_eq!((sim.row("a", 1).clone(), sim.run.state.clone()), before);
    }
    assert_eq!(sim.started().len(), starts);
    assert!(sim.run.row_of("a", 2).is_none());
}

#[test]
fn continue_past_a_conflict_partway_names_what_was_merged() {
    let mut sim = Sim::begin(flow(
        vec![
            trigger("t"),
            with_policy(agent("a"), json!({"onError": "continue"})),
        ],
        vec![seq("t", "a")],
    ));
    report(&mut sim, "a", 1, StepEvent::Exited(ok("made")));
    report(
        &mut sim,
        "a",
        1,
        StepEvent::Conflict {
            message: "a could not be merged.".into(),
            merged: vec!["shop-web".into(), "shop-docs".into()],
        },
    );
    assert_eq!(
        sim.row("a", 1).note.as_deref(),
        Some("a's work was merged in shop-web, shop-docs only: the rest stays on its own branch.")
    );
}
