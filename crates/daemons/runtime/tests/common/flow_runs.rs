#![allow(dead_code)]
//! The flow runs' tests over the daemon's services: the sets' world
//! ([`SetFx`]) with `shop-web` and `shop-api`, the flows kept in the
//! runtime's folder (or in a scratch META), and the runs over the fake step
//! runner and a fixed clock.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::FixedOffset;
use helmsmith_flow_spec::run_table::Program;
use helmsmith_flows_service::engine::{FakeRunner, StepRunner};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_flows_service::runs::{FlowRuns, RunParts};
use helmsmith_flows_service::steps::{FlowStepRunner, StepParts};
use helmsmith_flows_service::{FlowId, FlowsParts, FlowsService, ProgramsHere};
use helmsmith_kernel::clock::FixedClock;
use helmsmith_kernel::paths::UnitKey;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::flow_run::StartFlowRunRequest;
use helmsmith_protocol::ids::{FlowRunId, IntentId, ItemId, RepoId};
use helmsmith_protocol::intent::{
    CreateIntentRequest, IntentState, Item, ItemStatus, Phase, SeedInput,
};
use helmsmith_runtime::intents::queue::{Scheduler, SchedulerHandle};
use helmsmith_runtime::intents::rows::intents::IntentRows;
use serde_json::Value;

use crate::common::scratch_git;
use crate::common::sets::SetFx;
use crate::flows_support::{plugins_for, Fixed, Must};
use helmsmith_plugin_host::CommandFinder;
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::plugins::PluginManager;

pub use helmsmith_flows_service::engine::testing::*;

/// The sets' world with the flows and their runs over it.
pub struct StartWorld {
    pub fx: SetFx,
    pub web: Repo,
    pub api: Repo,
    pub meta: Option<Repo>,
    pub tasks: TaskScope,
    pub flows: FlowsService,
    pub runs: FlowRuns,
    /// The runs' runner, unless the world was made with another.
    pub runner: Arc<FakeRunner>,
    pub clock: Arc<FixedClock>,
    /// Feedback over the fake commands, when the world was made with them.
    pub feedback: Option<(FeedbackService, PluginManager)>,
    /// The daemon's step runner, when the world runs its steps with it.
    pub steps: Option<Arc<FlowStepRunner>>,
}

/// How a [`StartWorld`] is made.
struct Options {
    runner: Option<Arc<dyn StepRunner>>,
    programs: Arc<dyn ProgramsHere>,
    meta: bool,
    commands: Option<CommandFinder>,
    /// Steps run by the daemon's step runner over the world's agents.
    steps: bool,
    /// The agents' environment, when they have one.
    env: Option<helmsmith_runtime::secrets::AgentEnv>,
}

impl StartWorld {
    pub async fn new() -> StartWorld {
        Self::build(Options {
            runner: None,
            programs: Arc::new(Fixed(vec![Program::ClaudeCode])),
            meta: false,
            commands: None,
            steps: false,
            env: None,
        })
        .await
    }

    /// With another runner than the fake one.
    pub async fn with_runner(runner: Arc<dyn StepRunner>) -> StartWorld {
        Self::build(Options {
            runner: Some(runner),
            programs: Arc::new(Fixed(vec![Program::ClaudeCode])),
            meta: false,
            commands: None,
            steps: false,
            env: None,
        })
        .await
    }

    /// With other programs on this runtime.
    pub async fn with_programs(programs: Arc<dyn ProgramsHere>) -> StartWorld {
        Self::build(Options {
            runner: None,
            programs,
            meta: false,
            commands: None,
            steps: false,
            env: None,
        })
        .await
    }

    /// With a scratch `shop-meta` named META, its flows kept there.
    pub async fn with_meta() -> StartWorld {
        Self::build(Options {
            runner: None,
            programs: Arc::new(Fixed(vec![Program::ClaudeCode])),
            meta: true,
            commands: None,
            steps: false,
            env: None,
        })
        .await
    }

    /// With feedback over `commands` (the fake `gh`), so a run's pull
    /// request can be opened.
    pub async fn with_gh(commands: CommandFinder) -> StartWorld {
        Self::build(Options {
            runner: None,
            programs: Arc::new(Fixed(vec![Program::ClaudeCode])),
            meta: false,
            commands: Some(commands),
            steps: false,
            env: None,
        })
        .await
    }

    /// With the daemon's step runner over the world's agents and intents (its seams
    /// set), `programs` the programs and their models here.
    pub async fn with_steps(programs: Arc<dyn ProgramsHere>) -> StartWorld {
        Self::build(Options {
            runner: None,
            programs,
            meta: false,
            commands: None,
            steps: true,
            env: None,
        })
        .await
    }

    /// [`Self::with_steps`], the agents' turns given `env`.
    pub async fn with_steps_and_env(
        programs: Arc<dyn ProgramsHere>,
        env: helmsmith_runtime::secrets::AgentEnv,
    ) -> StartWorld {
        Self::build(Options {
            runner: None,
            programs,
            meta: false,
            commands: None,
            steps: true,
            env: Some(env),
        })
        .await
    }

    /// [`Self::with_steps`] with feedback over `commands` (the fake `gh`).
    pub async fn with_steps_and_gh(
        programs: Arc<dyn ProgramsHere>,
        commands: CommandFinder,
    ) -> StartWorld {
        Self::build(Options {
            runner: None,
            programs,
            meta: false,
            commands: Some(commands),
            steps: true,
            env: None,
        })
        .await
    }

    async fn build(options: Options) -> StartWorld {
        let fx = match options.env.clone() {
            Some(env) => SetFx::with_env(env).await,
            None => SetFx::new().await,
        };
        let web = fx.repo("shop-web").await;
        let api = fx.repo("shop-api").await;
        let meta = if options.meta {
            let meta = fx.repo("shop-meta").await;
            scratch_git(&meta.path, &["config", "user.name", "Flow Tester"]);
            scratch_git(
                &meta.path,
                &["config", "user.email", "flows@example.invalid"],
            );
            fx.set_meta(&meta).await;
            Some(meta)
        } else {
            None
        };
        let tasks = TaskScope::new();
        let feedback = match options.commands {
            Some(finder) => {
                let plugins = plugins_for(&fx.store, &fx.bus, Some(finder)).await;
                Some((feedback_of(&fx, &plugins, &tasks), plugins))
            }
            None => None,
        };
        let flows = FlowsService::new(FlowsParts {
            store: fx.store.clone(),
            paths: fx.paths.clone(),
            bus: fx.bus.clone(),
            tasks: tasks.clone(),
            feedback: feedback.as_ref().map(|(f, _)| f.clone()),
            programs: options.programs.clone(),
        });
        let fake = FakeRunner::new();
        let steps = options.steps.then(|| {
            FlowStepRunner::new(StepParts {
                store: fx.store.clone(),
                intents: fx.intents.clone(),
                agents: fx.agents.clone(),
                flows: flows.clone(),
                tasks: tasks.clone(),
                programs: options.programs.clone(),
            })
        });
        let runner: Arc<dyn StepRunner> = match (&steps, options.runner) {
            (Some(steps), _) => steps.clone(),
            (None, Some(runner)) => runner,
            (None, None) => fake.clone(),
        };
        let clock = Arc::new(FixedClock::new(
            t("2026-12-29T10:00:00Z"),
            FixedOffset::east_opt(0).must(),
        ));
        let runs = FlowRuns::new(RunParts {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            tasks: tasks.clone(),
            clock: clock.clone(),
            runner,
            flows: Some(flows.clone()),
            intents: Some(fx.intents.clone()),
        });
        fx.intents.set_resolve_guard(Some(runs.resolve_guard()));
        fake.connect(runs.exits());
        if let Some(steps) = &steps {
            steps.connect(runs.exits());
            fx.intents.set_flow_steps(Some(steps.flow_steps()));
            fx.agents.set_turn_watch(Some(steps.turn_watch()));
        }
        StartWorld {
            fx,
            web,
            api,
            meta,
            tasks,
            flows,
            runs,
            runner: fake,
            clock,
            feedback,
            steps,
        }
    }

    /// A scheduler of its own channel, its pass run by its handle.
    pub fn scheduler(&self) -> SchedulerHandle {
        Scheduler::spawn(
            Scheduler::channel().1,
            self.fx.intents.clone(),
            self.fx.agents.clone(),
            self.fx.store.clone(),
            self.fx.bus.clone(),
        )
    }

    /// An intent of `shop-web`, slug `show-hometowns`, title `Show
    /// applicants' hometowns`, naming `others` beside it, `Complete` with one
    /// accepted criterion.
    pub async fn complete_intent(&self, others: &[&str]) -> IntentId {
        self.complete_intent_as(others, "show-hometowns").await
    }

    /// [`Self::complete_intent`] with the slug `slug`.
    pub async fn complete_intent_as(&self, others: &[&str], slug: &str) -> IntentId {
        let more: Vec<RepoId> = others
            .iter()
            .map(|name| match *name {
                "shop-api" => self.api.id,
                other => panic!("no repository {other} in the world"),
            })
            .collect();
        let made = self
            .fx
            .intents
            .create(CreateIntentRequest {
                kind: None,
                repo_id: Some(self.web.id),
                seed: SeedInput::Text("show where applicants come from".into()),
                more_repo_ids: more,
                references: vec![],
            })
            .await
            .must();
        let mut intent = self.fx.store.get_intent(made.id).await.must().must();
        intent.slug = slug.into();
        intent.content.title = "Show applicants' hometowns".into();
        intent.content.criteria = vec![Item {
            id: ItemId::new(),
            text: "Each applicant shows a hometown".into(),
            status: ItemStatus::Accepted,
            edited: false,
            intent_ref: None,
            fixed: false,
        }];
        intent.phase = Phase::Review;
        intent.state = IntentState::Complete;
        self.fx.store.save_intent(&intent).await.must();
        intent.id
    }

    /// `flow` kept as `demo`, over what is kept now.
    pub async fn keep_flow(&self, flow: Value) {
        let id = FlowId::parse("demo").must();
        let base = self.flows.get(&id).await.ok().map(|record| record.revision);
        self.flows.save(&id, flow, base.as_deref()).await.must();
    }

    /// The start of `demo`'s current revision with no goal.
    pub fn request(&self, flow_id: &str) -> StartFlowRunRequest {
        StartFlowRunRequest {
            flow_id: flow_id.into(),
            revision: None,
            goal_id: None,
        }
    }

    /// The intent's unit's folder.
    pub fn unit_folder(&self, intent: IntentId) -> PathBuf {
        self.fx.paths.unit_dir(&UnitKey::Intent(intent))
    }

    /// The unit's copy `name`.
    pub fn copy(&self, intent: IntentId, name: &str) -> PathBuf {
        self.fx
            .paths
            .unit_worktree_dir(&UnitKey::Intent(intent))
            .join(name)
    }

    /// The test's own git in the unit's copy `name`, its output trimmed.
    pub fn git_in_copy(&self, intent: IntentId, name: &str, args: &[&str]) -> String {
        scratch_git(&self.copy(intent, name), args)
            .trim()
            .to_owned()
    }

    /// `$.input`, as the run's stored state holds it.
    pub async fn state_input(&self, run: FlowRunId) -> Value {
        let stored = self.fx.store.stored_run(run).await.must().must();
        let state: Value = serde_json::from_str(&stored.state_json).must();
        state["flow"]["input"].clone()
    }

    /// The runtime folder's file of the flow `id`, written as it is.
    pub fn write_runtime_flow(&self, id: &str, text: &str) {
        let dir = self.fx.paths.home.join("flows");
        std::fs::create_dir_all(&dir).must();
        std::fs::write(dir.join(format!("{id}.flow.json")), text).must();
    }
}

/// The daemon's router over the world's services, with its flows and their
/// runs; the token is the flows' tests' own.
pub async fn app_with_runs(s: &StartWorld) -> axum::Router {
    helmsmith_runtime::api::router(state_with_runs(s).await)
}

/// The state [`app_with_runs`] serves, for a test that adds a service to it.
pub async fn state_with_runs(s: &StartWorld) -> helmsmith_runtime::api::AppState {
    use helmsmith_runtime::api::AppState;
    use helmsmith_runtime::events::DeltaHub;
    use helmsmith_runtime::secrets::SecretsService;

    let fx = &s.fx;
    let (feedback, plugins) = match &s.feedback {
        Some((feedback, plugins)) => (feedback.clone(), plugins.clone()),
        None => {
            let plugins = plugins_for(&fx.store, &fx.bus, None).await;
            (feedback_of(fx, &plugins, &s.tasks), plugins)
        }
    };
    let secrets = SecretsService::new(
        &fx.paths,
        &[],
        CommandFinder::new(Vec::new()),
        fx.bus.clone(),
        None,
    );
    AppState {
        service: fx.agents.clone(),
        intents: fx.intents.clone(),
        feedback,
        bus: fx.bus.clone(),
        deltas: DeltaHub::new(),
        store: fx.store.clone(),
        plugins,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        flows: Some(s.flows.clone()),
        flow_runs: Some(s.runs.clone()),
        terminals: None,
        live: None,
        skill_packs: None,
        artifacts: None,
        routines: None,
        tasks: s.tasks.clone(),
        token: Arc::from(crate::flows_support::TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        started_at: std::time::Instant::now(),
    }
}

/// Feedback over the world's services and `plugins`.
fn feedback_of(fx: &SetFx, plugins: &PluginManager, tasks: &TaskScope) -> FeedbackService {
    use helmsmith_runtime::intents::rows::intents::repository_users;
    use helmsmith_runtime::repo_coord::RepoCoordinator;

    let repo_coord = RepoCoordinator::new(
        fx.store.clone(),
        fx.paths.clone(),
        repository_users(&fx.store),
    );
    FeedbackService::new(
        fx.store.clone(),
        fx.intents.clone(),
        fx.agents.clone(),
        repo_coord,
        plugins.clone(),
        fx.paths.clone(),
        tasks.clone(),
    )
}

/// Whether `path` is there, as a link or anything else.
pub fn there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}
