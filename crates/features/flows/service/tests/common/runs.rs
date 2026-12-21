//! What the tests of flow runs share: a store with an intent, the rows of
//! a run, the flow builders, and a world that runs flows over the fake
//! runner and a fixed clock.

use std::sync::Arc;

use chrono::FixedOffset;
use helmsmith_flows_service::engine::{FakeRunner, NewRun, StepEvent, StepExit};
use helmsmith_flows_service::rows::runs::{FlowRunRows, RunRow, StepRow};
use helmsmith_flows_service::runs::{FlowRuns, RunParts};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_kernel::clock::FixedClock;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::{fixtures, Store};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_kernel::test_log::{Capturing, Log};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::flow_run::{
    FlowRun, RunState, StepDecision, StepDecisionRequest, StepState,
};
use helmsmith_protocol::ids::{FlowRunId, IntentId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::Value;

pub use helmsmith_flows_service::engine::testing::*;

use super::Must;

/// An in-memory store holding the repository `shop-web` and a complete
/// intent of it, `show-hometowns`.
pub async fn store_with_intent() -> (Store, IntentId) {
    let store = Store::open_in_memory().await.must();
    let repo = fixtures::repo("/tmp/shop-web");
    store.insert_repo(&repo).await.must();
    let mut intent = fixtures::intent(repo.id, "show-hometowns");
    intent.state = IntentState::Complete;
    store
        .insert_intent(&intent, &fixtures::version(&intent, 1))
        .await
        .must();
    (store, intent.id)
}

/// A run of `intent`, `running`, with an empty flow, begun at
/// 2026-12-29T10:00:00Z.
pub fn run_row(intent: IntentId) -> RunRow {
    RunRow {
        id: FlowRunId::new(),
        intent_id: intent,
        goal_id: None,
        flow_id: "demo".into(),
        revision: "r1".into(),
        flow_json: "{}".into(),
        state: RunState::Running,
        executions: 0,
        started_at: t("2026-12-29T10:00:00Z"),
        ended_at: None,
        output_json: None,
        failure: None,
        version: 0,
    }
}

/// Attempt `attempt` of step `step` of `run`, in `state`, with nothing
/// else.
pub fn step_row(run: &RunRow, step: &str, attempt: u32, state: StepState) -> StepRow {
    StepRow {
        run_id: run.id,
        step_id: step.into(),
        attempt,
        state,
        intent_id: None,
        agent_id: None,
        error_name: None,
        error_message: None,
        output_text: None,
        output_json: None,
        started_at: None,
        ended_at: None,
        deadline_at: None,
        retry_at: None,
        needs_you: None,
        note: None,
        input_text: None,
        stop_owed: false,
        version: run.version,
    }
}

/// The flows' runs over a store with one complete intent, the fake runner
/// and a fixed clock at 2026-12-29T10:00:00Z.
pub struct RunWorld {
    pub store: Store,
    pub bus: EventBus,
    pub clock: Arc<FixedClock>,
    pub runner: Arc<FakeRunner>,
    pub runs: FlowRuns,
    pub intent: IntentId,
    /// The runs' task scope.
    pub tasks: TaskScope,
}

impl RunWorld {
    pub async fn new() -> RunWorld {
        let (store, intent) = store_with_intent().await;
        let clock = Arc::new(FixedClock::new(
            t("2026-12-29T10:00:00Z"),
            FixedOffset::east_opt(0).must(),
        ));
        RunWorld::over(store, EventBus::new(1024), clock, intent)
    }

    fn over(store: Store, bus: EventBus, clock: Arc<FixedClock>, intent: IntentId) -> RunWorld {
        let runner = FakeRunner::new();
        let tasks = TaskScope::new();
        let runs = FlowRuns::new(RunParts {
            store: store.clone(),
            bus: bus.clone(),
            tasks: tasks.clone(),
            clock: clock.clone(),
            runner: runner.clone(),
            flows: None,
            intents: None,
        });
        runner.connect(runs.exits());
        RunWorld {
            store,
            bus,
            clock,
            runner,
            runs,
            intent,
            tasks,
        }
    }

    /// A new `FlowRuns` with a new fake runner over the same store, bus and
    /// clock: the daemon after a restart.
    pub fn restart(&self) -> RunWorld {
        RunWorld::over(
            self.store.clone(),
            self.bus.clone(),
            self.clock.clone(),
            self.intent,
        )
    }

    /// The run of `flow` the tests begin, on the world's intent.
    pub fn new_run(&self, flow: Value) -> NewRun {
        let mut new = new_run(flow);
        new.intent_id = self.intent;
        new
    }

    /// `flow` begun on the world's intent, within 10 seconds.
    pub async fn begin(&self, flow: Value) -> FlowRun {
        within(
            "the run's begin",
            self.runs.begin_unchecked(self.new_run(flow)),
        )
        .await
        .must()
    }

    /// The runner reports that `step`'s `attempt` exited, within 10
    /// seconds.
    pub async fn exit(&self, run: &FlowRun, step: &str, attempt: u32, exit: StepExit) {
        within(
            "the exit's report",
            self.runs
                .exits()
                .report(run.id, step, attempt, StepEvent::Exited(exit)),
        )
        .await
        .must();
    }

    /// The runner reports `event` of `step`'s `attempt`, within 10 seconds.
    pub async fn report(&self, run: &FlowRun, step: &str, attempt: u32, event: StepEvent) {
        within(
            "the report",
            self.runs.exits().report(run.id, step, attempt, event),
        )
        .await
        .must();
    }

    /// The runner reports that `step`'s `attempt` began its turn: an agent
    /// step's time limit is armed then.
    pub async fn turn_began(&self, run: &FlowRun, step: &str, attempt: u32) {
        self.report(run, step, attempt, StepEvent::TurnBegan).await;
    }

    /// The run read again, with its nodes.
    pub async fn run(&self, run: &FlowRun) -> FlowRun {
        self.runs.get(run.id, true).await.must()
    }

    /// The run's stored `$` (the stored state's `flow`).
    pub async fn state(&self, run: &FlowRun) -> Value {
        let stored = self.store.stored_run(run.id).await.must().must();
        let mut whole: Value = serde_json::from_str(&stored.state_json).must();
        whole["flow"].take()
    }

    /// The one run of the world's intent.
    pub async fn only_run_id(&self) -> FlowRunId {
        let runs = self.store.runs_of_intent(self.intent).await.must();
        assert_eq!(runs.len(), 1, "one run");
        runs[0].id()
    }
}

/// A decision on an approval, with its guidance by field.
pub fn decision(decision: StepDecision, steering: &[(&str, &str)]) -> StepDecisionRequest {
    StepDecisionRequest {
        decision,
        steering: steering
            .iter()
            .map(|(field, text)| ((*field).to_owned(), (*text).to_owned()))
            .collect(),
    }
}

/// Each step's id, state and attempt, in the flow's order.
pub fn states(run: &FlowRun) -> Vec<(String, StepState, u32)> {
    run.steps
        .iter()
        .map(|s| (s.id.clone(), s.state, s.attempt))
        .collect()
}

/// Yields until `ready` holds, at most 100,000 turns, then fails with
/// `label`. The store answers from its own thread, so the bound is in turns
/// given to it, never in time.
pub async fn wait_until(label: &str, ready: impl Fn() -> bool) {
    for _ in 0..100_000 {
        if ready() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("{label} did not happen");
}

/// `fut`'s answer, or a failure naming `label` when it has not ended
/// within 10 seconds: a wait that would hang fails instead.
pub async fn within<T>(label: &str, fut: impl std::future::Future<Output = T>) -> T {
    match tokio::time::timeout(std::time::Duration::from_secs(10), fut).await {
        Ok(answer) => answer,
        Err(_) => panic!("{label} did not end within 10 seconds"),
    }
}

/// Captures this thread's log, `debug` lines included.
pub fn capture_log() -> (Log, Capturing) {
    Log::capture_debug()
}

/// The lines asserts read, after checking there are some: a check of what
/// no line holds means nothing over no lines.
pub fn floored(lines: Vec<String>) -> Vec<String> {
    assert!(!lines.is_empty(), "the log has no lines to check");
    lines
}

/// What the bus carried so far, oldest first.
pub fn carried(bus: &EventBus) -> Vec<EventKind> {
    bus.subscribe(Some(0))
        .must()
        .backlog
        .into_iter()
        .map(|event| event.kind)
        .collect()
}
