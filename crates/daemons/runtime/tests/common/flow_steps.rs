#![allow(dead_code)]
//! The step intents' world: plan 3's [`StartWorld`] (the sets' world with the flows and
//! their runs), whose agents run on the fake harness alone (`s.fx.harness`), with a stub
//! of the flows' seam that answers a fixed brief and records what it was told.

use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_contracts::agent::HarnessEvent;
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId, MessageId};
use helmsmith_protocol::intent::Intent;
use helmsmith_runtime::events::DeltaHub;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{
    FlowSteps, IntentService, IntentServiceConfig, NewStepIntent, StepBrief, StepRefusal,
};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::tasks::TaskScope;

use crate::common::scratch_git;
use crate::common::sets::Recorder;
use crate::flow_runs::{agent, flow, seq, trigger, StartWorld};
use crate::flows_support::{isolate_git_config, Must};

/// What the stub of the flows' seam answers and was told.
pub struct StubSteps {
    message: Mutex<MessageId>,
    withdraw: AtomicBool,
    refuse: Mutex<Option<String>>,
    model: Mutex<(Option<String>, Option<Effort>)>,
    started: Mutex<Vec<(IntentId, AgentId, MessageId)>>,
    failed: Mutex<Vec<(IntentId, MessageId, String)>>,
}

impl StubSteps {
    fn new() -> StubSteps {
        StubSteps {
            // One id for the world, until a test gives the stub another.
            message: Mutex::new(MessageId::new()),
            withdraw: AtomicBool::new(false),
            refuse: Mutex::new(None),
            model: Mutex::new((None, None)),
            started: Mutex::default(),
            failed: Mutex::default(),
        }
    }
}

fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[async_trait]
impl FlowSteps for StubSteps {
    async fn brief(&self, _intent: &Intent) -> Result<StepBrief, StepRefusal> {
        let message_id = *held(&self.message);
        if self.withdraw.load(Ordering::SeqCst) {
            return Err(StepRefusal::Withdrawn);
        }
        if let Some(sentence) = held(&self.refuse).clone() {
            return Err(StepRefusal::Refused {
                message: message_id,
                sentence,
            });
        }
        let (model, effort) = held(&self.model).clone();
        Ok(StepBrief {
            system_append: "Stub step words.".into(),
            first_message: "Your part: Builder.\n\nDo the thing.".into(),
            message_id,
            model,
            effort,
        })
    }

    async fn started(&self, intent: &Intent, agent: AgentId, message: MessageId) {
        held(&self.started).push((intent.id, agent, message));
    }

    async fn start_failed(&self, intent: &Intent, message: MessageId, sentence: &str) {
        held(&self.failed).push((intent.id, message, sentence.to_owned()));
    }
}

/// [`StartWorld`] with the stub seam.
pub struct StepWorld {
    pub start: StartWorld,
    pub stub: Arc<StubSteps>,
}

impl Deref for StepWorld {
    type Target = StartWorld;

    fn deref(&self) -> &StartWorld {
        &self.start
    }
}

impl StepWorld {
    /// The world, its git kept from the user's configuration, and no seam set.
    pub async fn new() -> StepWorld {
        isolate_git_config();
        crate::common::sets::daemon_git();
        StepWorld {
            start: StartWorld::new().await,
            stub: Arc::new(StubSteps::new()),
        }
    }

    /// A complete intent of `shop-web` (and `others`), started with the flow `t → a` over
    /// the fake runner: its integration copies are on `intent/show-hometowns`.
    pub async fn started_parent(&self, others: &[&str]) -> IntentId {
        let intent = self.complete_intent(others).await;
        self.keep_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
            .await;
        self.runs.start(intent, self.request("demo")).await.must();
        intent
    }

    /// The run `parent` was sent with.
    pub async fn run_of(&self, parent: IntentId) -> FlowRunId {
        self.fx.intents.get(parent).await.must().flow_run_id.must()
    }

    /// A step intent of `parent`'s run for `step`, role `Builder`, Claude Code, cut from
    /// the run's branch.
    pub async fn step_intent(&self, parent: IntentId, step: &str) -> IntentId {
        let run_id = self.run_of(parent).await;
        let made = self
            .fx
            .intents
            .make_step_intent(NewStepIntent {
                parent,
                run_id,
                step_id: step.into(),
                role: "Builder".into(),
                program: AgentProgram::ClaudeCode,
                base_branch: "intent/show-hometowns".into(),
            })
            .await
            .must();
        made.id
    }

    /// Commits `file` (holding its own name) in `intent`'s copy `name`, through the
    /// test's own git.
    pub async fn commit_in_copy(&self, intent: IntentId, name: &str, file: &str) {
        let copy = self.copy(intent, name);
        std::fs::write(copy.join(file), file).must();
        scratch_git(&copy, &["add", "--", file]);
        scratch_git(&copy, &["commit", "-q", "-m", file]);
    }

    /// Whether `file` is in `intent`'s copy `name`.
    pub fn exists_in_copy(&self, intent: IntentId, name: &str, file: &str) -> bool {
        self.copy(intent, name).join(file).exists()
    }

    /// The stub set as the intents' seam.
    pub fn stub_steps(&self) {
        let steps: Arc<dyn FlowSteps> = self.stub.clone();
        self.fx.intents.set_flow_steps(Some(steps));
    }

    /// The message id the stub's brief answers from now on.
    pub fn stub_message_id(&self, id: MessageId) {
        *held(&self.stub.message) = id;
    }

    /// Whether the stub's brief answers `Withdrawn`.
    pub fn stub_withdraws(&self, withdraw: bool) {
        self.stub.withdraw.store(withdraw, Ordering::SeqCst);
    }

    /// The model and the effort the stub's brief gives.
    pub fn stub_model(&self, model: Option<&str>, effort: Option<Effort>) {
        *held(&self.stub.model) = (model.map(str::to_owned), effort);
    }

    /// What the stub was told was started: the intent and its agent.
    pub fn steps_started(&self) -> Vec<(IntentId, AgentId)> {
        held(&self.stub.started)
            .iter()
            .map(|(intent, agent, _)| (*intent, *agent))
            .collect()
    }

    /// What the stub was told failed: the intent and the sentence.
    pub fn steps_failed(&self) -> Vec<(IntentId, String)> {
        held(&self.stub.failed)
            .iter()
            .map(|(intent, _, sentence)| (*intent, sentence.clone()))
            .collect()
    }

    /// The agents and the intents made again over the world's store, folders and harness,
    /// as a daemon that stopped and started again: no lock or task of the first is shared.
    pub fn services_again(&self) -> IntentService {
        let fx = &self.fx;
        let tasks = TaskScope::new();
        let agents = AgentService::new(AgentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            deltas: DeltaHub::new(),
            harness: fx.harness.clone(),
            paths: fx.paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: tasks.clone(),
            repo_coord: RepoCoordinator::new(
                fx.store.clone(),
                fx.paths.clone(),
                repository_users(&fx.store),
            ),
            limits: None,
            programs: None,
            agent_env: None,
        });
        IntentService::new(IntentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            harness: fx.harness.clone(),
            agents,
            paths: fx.paths.clone(),
            kicker: None,
            tasks,
        })
        .with_polish_runner(Arc::new(Recorder::default()))
    }

    /// The next turn: `text`, then its end.
    pub fn turn(&self, text: &str) {
        self.fx.harness.push_turn(vec![
            HarnessEvent::AssistantText { text: text.into() },
            HarnessEvent::TurnCompleted {
                session_id: "step-session".into(),
                is_error: false,
                result_text: None,
            },
        ]);
    }
}
