#![allow(dead_code)]
//! The step intents' world: [`StartWorld`] (the sets' world with the flows and
//! their runs), whose agents run on the fake harness alone (`s.fx.harness`), with a stub
//! of the flows' seam that answers a fixed brief and records what it was told.

use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_contracts::agent::HarnessEvent;
use helmsmith_flow_spec::run_table::{Program, Programs};
use helmsmith_flows_service::runs::{FlowRuns, RunParts};
use helmsmith_flows_service::steps::{FlowStepRunner, StepParts};
use helmsmith_flows_service::ProgramsHere;
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::flow_run::FlowRun;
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

/// The daemon made again by [`StepWorld::restart`].
pub struct Restarted {
    pub agents: AgentService,
    pub intents: IntentService,
    pub runner: Arc<FlowStepRunner>,
    pub runs: FlowRuns,
}

impl Restarted {
    /// Waits, within 10 s, until the new runner's report queues are worked through.
    pub async fn queues_drained(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.runner.report_queues() > 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the report queues were not worked through within 10 s"));
    }

    /// The run as the new daemon reads it.
    pub async fn run(&self, run: &FlowRun) -> FlowRun {
        self.runs.get(run.id, false).await.must()
    }

    /// The run once `holds` holds of it, within 10 s.
    pub async fn until_run(&self, run: &FlowRun, holds: impl Fn(&FlowRun) -> bool) -> FlowRun {
        let read = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let now = self.run(run).await;
                if holds(&now) {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        match read {
            Ok(now) => now,
            Err(_) => panic!(
                "the run did not come to what the test waits for within 10 s: {:?}",
                self.run(run).await.steps
            ),
        }
    }
}

/// [`StartWorld`] with the stub seam.
pub struct StepWorld {
    pub start: StartWorld,
    pub stub: Arc<StubSteps>,
    /// What Claude Code offers here, in a world with the daemon's runner.
    pub models: Arc<ModelsHere>,
}

impl Deref for StepWorld {
    type Target = StartWorld;

    fn deref(&self) -> &StartWorld {
        &self.start
    }
}

/// Claude Code here, and the models a test says it offers (`None`: not known).
#[derive(Default)]
pub struct ModelsHere(pub Mutex<Option<Vec<String>>>);

#[async_trait]
impl ProgramsHere for ModelsHere {
    async fn programs(&self) -> Programs {
        Programs {
            on_this_runtime: vec![Program::ClaudeCode],
        }
    }

    async fn models(&self, program: Program) -> Option<Vec<String>> {
        match program {
            Program::ClaudeCode => held(&self.0).clone(),
            Program::Agy => None,
        }
    }
}

impl StepWorld {
    /// The world with the daemon's step runner (no stub): its steps run as step intents
    /// on the fake harness.
    pub async fn with_steps() -> StepWorld {
        isolate_git_config();
        crate::common::sets::daemon_git();
        let models = Arc::new(ModelsHere::default());
        StepWorld {
            start: StartWorld::with_steps(models.clone()).await,
            stub: Arc::new(StubSteps::new()),
            models,
        }
    }

    /// [`Self::with_steps`], the agents' turns given the variable `name` = `value`.
    pub async fn with_steps_and_secret(name: &str, value: &str) -> StepWorld {
        isolate_git_config();
        crate::common::sets::daemon_git();
        let models = Arc::new(ModelsHere::default());
        let env = helmsmith_runtime::secrets::AgentEnv::new(vec![(
            name.to_owned(),
            helmsmith_plugin_host::Secret::new(value),
        )]);
        StepWorld {
            start: StartWorld::with_steps_and_env(models.clone(), env).await,
            stub: Arc::new(StubSteps::new()),
            models,
        }
    }

    /// [`Self::with_steps`] with feedback over `commands` (the fake `gh`).
    pub async fn with_steps_and_gh(commands: helmsmith_plugin_host::CommandFinder) -> StepWorld {
        isolate_git_config();
        crate::common::sets::daemon_git();
        let models = Arc::new(ModelsHere::default());
        StepWorld {
            start: StartWorld::with_steps_and_gh(models.clone(), commands).await,
            stub: Arc::new(StubSteps::new()),
            models,
        }
    }

    /// The agent of `step`'s live attempt, once its row names it, within 10 s.
    pub async fn agent_of(&self, run: &FlowRun, step: &str) -> AgentId {
        let read = self
            .until_run(run, |r| {
                r.steps
                    .iter()
                    .any(|row| row.id == step && row.agent_id.is_some())
            })
            .await;
        read.steps
            .iter()
            .find(|row| row.id == step)
            .and_then(|row| row.agent_id)
            .must()
    }

    /// The person's message `text` to `step`'s agent, as the app sends one.
    pub async fn say_in_chat(&self, run: &FlowRun, step: &str, text: &str) {
        let agent = self.agent_of(run, step).await;
        self.until_idle(agent).await;
        self.fx.agents.send_message(agent, text.into()).await.must();
    }

    /// Waits, within 10 s, until every run's report queue has been worked through.
    pub async fn queues_drained(&self) {
        let runner = self.steps.clone().must();
        tokio::time::timeout(Duration::from_secs(10), async {
            while runner.report_queues() > 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the report queues were not worked through within 10 s"));
    }

    /// Waits, within 10 s, until no turn of `agent` runs.
    pub async fn until_idle(&self, agent: AgentId) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.fx.agents.turn_in_flight(agent) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the agent's turn did not end within 10 s"));
    }

    /// A failed turn next: the program's run begins its session, then fails with
    /// `message`.
    pub fn turn_fails(&self, message: &str) {
        self.fx.harness.push_turn(vec![
            HarnessEvent::SessionStarted {
                session_id: "step-session".into(),
            },
            HarnessEvent::Failed {
                message: message.into(),
            },
        ]);
    }

    /// The daemon made again over the world's store, folders and harness: new agents,
    /// intents, step runner and runs, their seams set, and the runs taken up. With
    /// `stale`, the agents left working are marked `Dead` first, as the daemon's start
    /// does.
    pub async fn restart(&self, stale: bool) -> Restarted {
        use helmsmith_runtime::agents::rows::agents::AgentRows;
        if stale {
            self.fx.store.mark_stale_running_agents_dead().await.must();
        }
        let (agents, intents) = self.services_again_with_agents();
        let tasks = TaskScope::new();
        let runner = FlowStepRunner::new(StepParts {
            store: self.fx.store.clone(),
            intents: intents.clone(),
            agents: agents.clone(),
            flows: self.flows.clone(),
            tasks: tasks.clone(),
            programs: self.models.clone(),
        });
        let runs = FlowRuns::new(RunParts {
            store: self.fx.store.clone(),
            bus: self.fx.bus.clone(),
            tasks,
            clock: self.clock.clone(),
            runner: runner.clone(),
            flows: Some(self.flows.clone()),
            intents: Some(intents.clone()),
        });
        runner.connect(runs.exits());
        intents.set_flow_steps(Some(runner.flow_steps()));
        intents.set_resolve_guard(Some(runs.resolve_guard()));
        agents.set_turn_watch(Some(runner.turn_watch()));
        runs.recover().await.must();
        Restarted {
            agents,
            intents,
            runner,
            runs,
        }
    }

    /// The first world's seams taken away, as a daemon that stopped: no turn of its
    /// agents is told to its runner from now on.
    pub fn stop_daemon(&self) {
        self.fx.agents.set_turn_watch(None);
        self.fx.intents.set_flow_steps(None);
    }

    /// `name`'s repository given an `origin` (a bare repository in the test's folder)
    /// that has its `main`, fetched: its base commits are published.
    pub fn origin(&self, name: &str) {
        let repo = if name == "shop-api" {
            &self.api
        } else {
            &self.web
        };
        let bare = self.fx.tmp.path().join(format!("{name}-origin.git"));
        scratch_git(
            self.fx.tmp.path(),
            &["init", "-q", "--bare", bare.to_str().must()],
        );
        scratch_git(
            &repo.path,
            &["remote", "add", "origin", bare.to_str().must()],
        );
        scratch_git(&repo.path, &["push", "-q", "origin", "main"]);
        scratch_git(&repo.path, &["fetch", "-q", "origin"]);
    }

    /// `name`'s repository given the identity merges are made with.
    pub fn identity(&self, name: &str) {
        let repo = if name == "shop-api" {
            &self.api
        } else {
            &self.web
        };
        scratch_git(&repo.path, &["config", "user.name", "Flow Tester"]);
        scratch_git(
            &repo.path,
            &["config", "user.email", "flows@example.invalid"],
        );
    }

    /// The step intent of `run`'s `step`, once made, within 10 s.
    pub async fn step_of(&self, run: &FlowRun, step: &str) -> IntentId {
        self.wait_step_intent(run.intent_id, step).await
    }

    /// Commits `file` holding `text` in `step`'s copy `name`, as its agent would.
    pub async fn commit_in_step(
        &self,
        run: &FlowRun,
        step: &str,
        name: &str,
        file: &str,
        text: &str,
    ) {
        let intent = self.step_of(run, step).await;
        let copy = self.copy(intent, name);
        std::fs::write(copy.join(file), text).must();
        scratch_git(&copy, &["add", "--", file]);
        scratch_git(&copy, &["commit", "-q", "-m", file]);
    }

    /// The test's own git in the run's integration copy `name`, its output trimmed.
    pub fn git_in_run_copy(&self, run: &FlowRun, name: &str, args: &[&str]) -> String {
        self.git_in_copy(run.intent_id, name, args)
    }

    /// Whether `file` is in the run's integration copy `name`.
    pub fn exists_in_run_copy(&self, run: &FlowRun, name: &str, file: &str) -> bool {
        self.copy(run.intent_id, name).join(file).exists()
    }

    /// Ends the held turns of `steps` with `text` before either end is applied: the
    /// run's report queue held while both end, then let go.
    pub async fn end_turns_together(&self, run: &FlowRun, steps: &[&str], text: &str) {
        let runner = self.steps.clone().must();
        let mut agents = Vec::new();
        for step in steps {
            agents.push(self.agent_of(run, step).await);
        }
        let held = runner.hold_turn_ends(run.id).await;
        for _ in steps {
            self.turn_now(text).await;
        }
        for agent in agents {
            self.until_idle(agent).await;
        }
        drop(held);
    }

    /// The models Claude Code offers here from now on.
    pub fn offers(&self, models: &[&str]) {
        *held(&self.models.0) = Some(models.iter().map(|m| (*m).to_owned()).collect());
    }

    /// `flow` kept as `demo` and started on a new complete intent of `shop-web`.
    pub async fn start_flow(&self, flow: serde_json::Value) -> FlowRun {
        let intent = self.complete_intent(&[]).await;
        self.keep_flow(flow).await;
        self.runs.start(intent, self.request("demo")).await.must()
    }

    /// [`Self::start_flow`] over `shop-web` and `others`.
    pub async fn start_flow_in(&self, flow: serde_json::Value, others: &[&str]) -> FlowRun {
        let intent = self.complete_intent(others).await;
        self.keep_flow(flow).await;
        self.runs.start(intent, self.request("demo")).await.must()
    }

    /// For each of `names`, the run branch's tip, its tree, and the integration
    /// copy's `git status --porcelain`.
    pub fn run_tips(&self, run: &FlowRun, names: &[&str]) -> Vec<(String, String, String)> {
        names
            .iter()
            .map(|name| {
                (
                    self.git_in_run_copy(run, name, &["rev-parse", "HEAD"]),
                    self.git_in_run_copy(run, name, &["rev-parse", "HEAD^{tree}"]),
                    self.git_in_run_copy(run, name, &["status", "--porcelain"]),
                )
            })
            .collect()
    }

    /// Whether a merge is under way in the run's integration copy `name`.
    pub fn merging_in_run_copy(&self, run: &FlowRun, name: &str) -> bool {
        let path = self.git_in_run_copy(run, name, &["rev-parse", "--git-path", "MERGE_HEAD"]);
        self.copy(run.intent_id, name).join(path).exists()
    }

    /// The run as it is now.
    pub async fn run(&self, run: &FlowRun) -> FlowRun {
        self.runs.get(run.id, false).await.must()
    }

    /// The run once `holds` holds of it, read again until then, within 10 s.
    pub async fn until_run(&self, run: &FlowRun, holds: impl Fn(&FlowRun) -> bool) -> FlowRun {
        let read = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let now = self.run(run).await;
                if holds(&now) {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        match read {
            Ok(now) => now,
            Err(_) => panic!(
                "the run did not come to what the test waits for within 10 s: {:?}",
                self.run(run).await.steps
            ),
        }
    }

    /// The step intent of `intent`'s run for `step`, once made, within 10 s.
    pub async fn wait_step_intent(&self, intent: IntentId, step: &str) -> IntentId {
        let run_id = self.run_of(intent).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let made = self
                    .fx
                    .intents
                    .step_intent(intent, run_id, step)
                    .await
                    .must();
                if let Some(made) = made {
                    return made.id;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no step intent of {step} within 10 s"))
    }

    /// The harness's requests once there are `n` of them, within 10 s.
    pub async fn requests(&self, n: usize) -> Vec<helmsmith_contracts::agent::TurnRequest> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let requests = self.fx.harness.requests();
                if requests.len() >= n {
                    return requests;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the harness was not given {n} turns within 10 s"))
    }

    /// The next turn held open until [`Self::turn_now`] ends it.
    pub fn turn_pending(&self) {
        self.fx.harness.pending_turn();
    }

    /// Ends the oldest held turn with `text`, once one runs (within 10 s).
    pub async fn turn_now(&self, text: &str) {
        let ended = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if self.fx.harness.pending_turns() > 0 {
                    return self.fx.harness.end_pending_turn(vec![
                        HarnessEvent::AssistantText { text: text.into() },
                        HarnessEvent::TurnCompleted {
                            session_id: helmsmith_agent_run::fake::PENDING_SESSION.into(),
                            is_error: false,
                            result_text: None,
                        },
                    ]);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(matches!(ended, Ok(true)), "no held turn ran within 10 s");
    }

    /// The world, its git kept from the user's configuration, and no seam set.
    pub async fn new() -> StepWorld {
        isolate_git_config();
        crate::common::sets::daemon_git();
        StepWorld {
            start: StartWorld::new().await,
            stub: Arc::new(StubSteps::new()),
            models: Arc::default(),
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
        self.services_again_with_agents().1
    }

    /// [`Self::services_again`], with the agents made again.
    pub fn services_again_with_agents(&self) -> (AgentService, IntentService) {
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
        let intents = IntentService::new(IntentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            harness: fx.harness.clone(),
            agents: agents.clone(),
            paths: fx.paths.clone(),
            kicker: None,
            tasks,
        })
        .with_polish_runner(Arc::new(Recorder::default()));
        (agents, intents)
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
