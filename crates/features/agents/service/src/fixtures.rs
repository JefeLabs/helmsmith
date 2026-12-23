//! The agent service's tests' world, for its own tests and for the
//! runtime's tests of the agent service with the intents: a scratch
//! repository on `main`, a store, an event bus, the repository
//! coordinator, a scripted harness and the limits monitor on a fixed clock.
//! The coordinator's reads of the agents and the intents are given by the
//! caller: the service's own tests give [`agents_only_users`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, Utc};
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, Role,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::feedback::FeedbackOrigin;
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::{
    Content, Intent, IntentKind, IntentState, Phase, Seed, SeedSource,
};
use helmsmith_protocol::palette::palette;
use tempfile::TempDir;
use tokio::sync::broadcast;

use super::{AgentService, AgentServiceConfig, Reservation, ServiceError, Slot};
use crate::rows::agents::AgentRows;
use crate::rows::messages::MessageRows;
use crate::rows::working_copies::WorkingCopyRows;
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_contracts::agent::{Harness, HarnessEvent};
use helmsmith_kernel::events::{DeltaHub, DeltaRx, EventBus};
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_limits_service::{FixedClock, LimitsMonitor, ScriptedProbe};
use helmsmith_programs_service::ProgramService;
use helmsmith_protocol::chat::{ChatFrame, LiveKind};
use helmsmith_repositories_service::repo_coord::{RepoCoordinator, RepositoryUsers};
use helmsmith_repositories_service::rows::repos::repo_folders;
use helmsmith_secrets_service::AgentEnvSource;

pub use super::agents::{copy_with_base, own_copy};
pub use super::sets::copies_once_saved;

/// What the tests reach of the agent service beyond its public methods.
pub trait ServiceForTests {
    /// Claims agent `id` for `slot`, as the service's own reservation does.
    ///
    /// # Errors
    ///
    /// As the service's reservation: the agent is held for another slot.
    fn reserve(&self, id: AgentId, slot: Slot) -> Result<Reservation, ServiceError>;

    /// Claims agent `id` for its CLI under `name`, as an open of CLI does.
    ///
    /// # Errors
    ///
    /// As the service's reservation: the agent is held for another slot.
    fn reserve_cli(&self, id: AgentId, name: &str) -> Result<Reservation, ServiceError>;

    /// The agents the service holds reserved now, for whatever slot.
    fn reserved_agents(&self) -> Vec<AgentId>;
}

impl ServiceForTests for AgentService {
    fn reserve(&self, id: AgentId, slot: Slot) -> Result<Reservation, ServiceError> {
        AgentService::reserve(self, id, slot)
    }

    fn reserve_cli(&self, id: AgentId, name: &str) -> Result<Reservation, ServiceError> {
        AgentService::reserve_cli(self, id, name)
    }

    fn reserved_agents(&self) -> Vec<AgentId> {
        self.inner.reserved().agents.keys().copied().collect()
    }
}

/// What a test that panics on a store holding an intent says.
pub const STORES_INTENTS: &str = "this test stores intents: use the real repository_users";

/// The coordinator's reads for the agent service's own tests: the agents'
/// and their copies' are the store's own; the intents' are answered as the
/// store answers them while it holds no intent (none, and no open Feedback
/// intent). A read of the intents while the store holds one panics with
/// [`STORES_INTENTS`], so a test that stores an intent never gets a wrong
/// answer from it.
pub fn agents_only_users(store: &Store) -> Arc<dyn RepositoryUsers> {
    Arc::new(AgentsOnlyUsers(store.clone()))
}

/// The store, read as [`agents_only_users`] says.
struct AgentsOnlyUsers(Store);

impl AgentsOnlyUsers {
    /// Panics with [`STORES_INTENTS`] when the store holds an intent.
    async fn holds_no_intent(&self) -> Result<(), StoreError> {
        let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM intents")
            .fetch_one(self.0.reader())
            .await?;
        assert!(stored == 0, "{STORES_INTENTS}");
        Ok(())
    }
}

#[async_trait]
impl RepositoryUsers for AgentsOnlyUsers {
    async fn get_agent(&self, id: AgentId) -> Result<Option<Agent>, StoreError> {
        AgentRows::get_agent(&self.0, id).await
    }

    async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError> {
        AgentRows::list_agents(&self.0, include_closed).await
    }

    async fn get_intent(&self, _id: IntentId) -> Result<Option<Intent>, StoreError> {
        self.holds_no_intent().await?;
        Ok(None)
    }

    async fn repo_in_use(&self, repo_id: RepoId) -> Result<bool, StoreError> {
        WorkingCopyRows::repo_in_use(&self.0, repo_id).await
    }

    async fn has_open_feedback_intent_in_repo(&self, _repo_id: RepoId) -> Result<bool, StoreError> {
        self.holds_no_intent().await?;
        Ok(false)
    }
}

/// A `quiet_after` long enough that no test without a delay ever goes quiet.
pub const NEVER_QUIET: Duration = Duration::from_secs(60);
pub const TURN_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Fx {
    pub svc: AgentService,
    pub store: Store,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub tasks: TaskScope,
    pub repo_coord: RepoCoordinator,
    pub harness: FakeHarness,
    pub paths: Paths,
    pub repo: Repo,
    pub repo_dir: PathBuf,
    pub tmp: TempDir,
    /// The clock of the limits monitor connected to `svc`.
    pub clock: Arc<FixedClock>,
}

impl Fx {
    pub async fn messages(&self, id: AgentId) -> Vec<(Role, String)> {
        self.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("the messages were not read: {e}"))
            .into_iter()
            .map(|m| (m.role, m.text))
            .collect()
    }

    pub async fn agent(&self, id: AgentId) -> Agent {
        self.store
            .get_agent(id)
            .await
            .unwrap_or_else(|e| panic!("the agent was not read: {e}"))
            .unwrap_or_else(|| panic!("the agent is not stored"))
    }

    pub fn live(&self) -> broadcast::Receiver<Event> {
        self.bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("the bus was not subscribed to: {e}"))
            .live
    }

    pub fn deltas(&self, id: AgentId) -> DeltaRx {
        self.deltas.subscribe(id)
    }

    pub fn svc_with(
        &self,
        harness: Arc<dyn Harness>,
        limits: Option<LimitsMonitor>,
        programs: Option<ProgramService>,
        agent_env: Option<Arc<dyn AgentEnvSource>>,
    ) -> AgentService {
        AgentService::new(AgentServiceConfig {
            store: self.store.clone(),
            bus: self.bus.clone(),
            deltas: self.deltas.clone(),
            harness,
            paths: self.paths.clone(),
            quiet_after: NEVER_QUIET,
            tasks: self.tasks.clone(),
            repo_coord: self.repo_coord.clone(),
            limits,
            programs,
            agent_env,
        })
    }
}

/// The deltas of live texts `drx` holds now, in order; its other frames
/// are passed over.
pub fn texts(drx: &mut DeltaRx) -> Vec<String> {
    text_deltas(std::iter::from_fn(|| drx.try_recv().ok()).map(|delta| delta.frame))
}

/// The deltas of `frames`' live texts, in order: the deltas of each id a
/// `part_started` of kind `text` began.
pub fn text_deltas(frames: impl IntoIterator<Item = ChatFrame>) -> Vec<String> {
    let mut started = std::collections::HashSet::new();
    let mut texts = Vec::new();
    for frame in frames {
        match frame {
            ChatFrame::PartStarted {
                id,
                kind: LiveKind::Text,
            } => {
                started.insert(id);
            }
            ChatFrame::PartDelta { id, text } if started.contains(&id) => texts.push(text),
            _ => {}
        }
    }
    texts
}

/// Runs git with a fixed identity and locale, independent of user config.
pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap_or_else(|e| panic!("git did not start: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The world over `harness`, its agents going quiet after `quiet_after`,
/// its coordinator reading the agents and the intents through what `users`
/// gives over its store.
pub async fn fixture_with(
    harness: FakeHarness,
    quiet_after: Duration,
    users: fn(&Store) -> Arc<dyn RepositoryUsers>,
) -> Fx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let repo_dir = tmp.path().join("my-repo");
    std::fs::create_dir(&repo_dir).unwrap_or_else(|e| panic!("my-repo was not made: {e}"));
    git(&repo_dir, &["init", "-b", "main"]);
    git(&repo_dir, &["commit", "--allow-empty", "-m", "init"]);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let bus = EventBus::new(1024);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), users(&store));
    let clock = Arc::new(FixedClock::new(
        t("2026-11-28T15:04:05Z"),
        FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("no offset")),
    ));
    let limits = LimitsMonitor::new(
        store.clone(),
        repo_folders(&store),
        bus.clone(),
        paths.home.clone(),
        Arc::new(ScriptedProbe::plenty()),
        clock.clone(),
        None,
    );
    let svc = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after,
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: Some(limits),
        programs: None,
        agent_env: None,
    });
    let repo = svc
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("my-repo was not added: {e}"));
    Fx {
        svc,
        store,
        bus,
        deltas,
        tasks,
        repo_coord,
        harness,
        paths,
        repo,
        repo_dir,
        tmp,
        clock,
    }
}

pub fn t(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .unwrap_or_else(|e| panic!("{rfc3339} is not a time: {e}"))
        .with_timezone(&Utc)
}

/// An intent of `repo_id` in `state`, made by Feedback when `feedback`.
pub fn intent_in(repo_id: RepoId, slug: &str, state: IntentState, feedback: bool) -> Intent {
    let now = Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id,
        more_repo_ids: Vec::new(),
        slug: slug.into(),
        state,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: "seed".into(),
            kind: None,
        },
        content: Content {
            title: slug.into(),
            kind: IntentKind::Bug,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: feedback.then(|| format!("feedback/{slug}")),
        origin: feedback.then(|| {
            FeedbackOrigin {
                folder: format!("docs/issues/{slug}"),
                branch: format!("feedback/{slug}"),
                commit: "0".repeat(40),
                idea: None,
            }
            .into()
        }),
        program: None,
        flow_run_id: None,
        parent_intent_id: None,
        group_id: None,
        role: None,
        references: vec![],
        skills: vec![],
    }
}

/// An agent of `repo` with no set, as its creator saves it before its
/// read-back: the fields a copy is read from (`branch`, `intent_id`) are
/// the caller's to set.
pub fn agent_with_no_set(repo: &Repo, worktree_path: PathBuf) -> Agent {
    Agent {
        id: AgentId::new(),
        name: "Mercury".into(),
        color: palette()[0],
        repo_id: repo.id,
        isolation: Isolation::Worktree,
        worktree_path,
        branch: Some("agent/mercury-1".into()),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        in_cli: None,
        role: None,
    }
}

/// A second repository with source control on `main`, `other-repo`, added to `fx`.
pub async fn other_repo(fx: &Fx) -> Repo {
    let dir = fx.tmp.path().join("other-repo");
    std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("other-repo was not made: {e}"));
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["commit", "--allow-empty", "-m", "init"]);
    fx.svc
        .add_repo(&dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("other-repo was not added: {e}"))
}

pub fn started(session_id: &str) -> HarnessEvent {
    HarnessEvent::SessionStarted {
        session_id: session_id.into(),
    }
}

pub fn text(t: &str) -> HarnessEvent {
    HarnessEvent::AssistantText { text: t.into() }
}

pub fn completed(session_id: &str, result: Option<&str>) -> HarnessEvent {
    HarnessEvent::TurnCompleted {
        session_id: session_id.into(),
        is_error: false,
        result_text: result.map(Into::into),
    }
}

/// One turn that completes, for a harness with a delay.
pub fn a_turn() -> Vec<HarnessEvent> {
    vec![started("s1"), completed("s1", Some("ok"))]
}

/// Receives events until `pred` matches one; returns everything seen, in order.
pub async fn recv_until(
    rx: &mut broadcast::Receiver<Event>,
    mut pred: impl FnMut(&EventKind) -> bool,
) -> Vec<EventKind> {
    tokio::time::timeout(TURN_TIMEOUT, async {
        let mut seen = Vec::new();
        loop {
            let kind = rx
                .recv()
                .await
                .unwrap_or_else(|e| panic!("bus closed or lagged: {e}"))
                .kind;
            let done = pred(&kind);
            seen.push(kind);
            if done {
                return seen;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected event did not arrive in time"))
}

/// Receives events until agent `id` reaches `Done` or `Dead`.
pub async fn until_turn_ends(rx: &mut broadcast::Receiver<Event>, id: AgentId) -> Vec<EventKind> {
    recv_until(rx, |k| {
        matches!(k, EventKind::AgentUpdated(a)
                if a.id == id && matches!(a.state, AgentState::Done | AgentState::Dead))
    })
    .await
}

/// What the tests of the quiet window share.
pub mod quiet_window {
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use helmsmith_protocol::agent::AgentProgram;
    use helmsmith_protocol::ids::AgentId;

    use super::TURN_TIMEOUT;
    use crate::AgentService;
    use helmsmith_contracts::agent::TurnSignal;
    use helmsmith_secrets_service::{AgentEnv, AgentEnvSource, EnvRefusal, GitCredential, SkipFn};

    pub const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
    pub const SHORT: Duration = Duration::from_millis(150);

    /// A source that counts what a window must keep a turn, a start or a
    /// polish pass from reaching.
    #[derive(Clone, Default)]
    pub struct CountingSource {
        checked: Arc<AtomicUsize>,
        noted: Arc<AtomicUsize>,
    }

    impl CountingSource {
        pub fn counts(&self) -> (usize, usize) {
            (
                self.checked.load(AtomicOrdering::SeqCst),
                self.noted.load(AtomicOrdering::SeqCst),
            )
        }
    }

    #[async_trait]
    impl AgentEnvSource for CountingSource {
        async fn container_git(&self) -> Result<Option<GitCredential>, String> {
            Ok(None)
        }

        async fn container_git_host(&self) -> Option<String> {
            None
        }

        async fn agent_env(&self) -> Result<AgentEnv, String> {
            Ok(AgentEnv::default())
        }

        async fn agent_env_checked(
            &self,
            _program: AgentProgram,
            _skip: &SkipFn<'_>,
        ) -> Result<AgentEnv, EnvRefusal> {
            self.checked.fetch_add(1, AtomicOrdering::SeqCst);
            Ok(AgentEnv::default())
        }

        async fn note_turn(&self, _program: AgentProgram, _signal: TurnSignal) {
            self.noted.fetch_add(1, AtomicOrdering::SeqCst);
        }
    }

    /// Waits until agent `id` is released (its turn's reservation is
    /// dropped, after the program's end was told).
    pub async fn until_released(svc: &AgentService, id: AgentId) {
        let released = tokio::time::timeout(TURN_TIMEOUT, async {
            while svc.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(released.is_ok(), "the agent was not released in time");
    }
}

/// What the tests of a turn's mode share.
pub mod turn_modes {
    use helmsmith_protocol::agent::{Role, TurnMode};
    use helmsmith_protocol::ids::AgentId;

    use super::{completed, started, text, Fx};
    use crate::rows::messages::MessageRows;
    use helmsmith_contracts::agent::HarnessEvent;

    pub fn reply(words: &str) -> Vec<HarnessEvent> {
        vec![started("s1"), text(words), completed("s1", None)]
    }

    pub async fn stored_modes(fx: &Fx, id: AgentId) -> Vec<(Role, Option<TurnMode>)> {
        fx.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("no messages: {e}"))
            .into_iter()
            .map(|m| (m.role, m.mode))
            .collect()
    }
}

/// What the tests of a turn's parts share.
pub mod parts {
    use helmsmith_protocol::agent::ChatMessage;
    use helmsmith_protocol::event::EventKind;
    use helmsmith_protocol::ids::AgentId;
    use helmsmith_protocol::parts::{FoldMeta, PlanForm, PlanPart, ToolCall, ToolKind, ToolStatus};

    use super::{completed, started, text, until_turn_ends, Fx};
    use crate::parts::fixtures;
    use crate::rows::messages::MessageRows;
    use helmsmith_contracts::agent::{HarnessEvent, PartEvent, TodoChange};

    pub fn part(event: PartEvent) -> HarnessEvent {
        HarnessEvent::Part(event)
    }

    /// A `Bash` call of `cargo test`, of id `id`, in `status`.
    pub fn bash(id: &str, status: ToolStatus) -> ToolCall {
        let mut call = fixtures::call("Bash", ToolKind::Execute);
        call.tool_call_id = id.into();
        call.title = "cargo test".into();
        call.status = status;
        call
    }

    pub fn call(id: &str, status: ToolStatus) -> HarnessEvent {
        part(PartEvent::ToolCall(Box::new(bash(id, status))))
    }

    pub fn thought_start() -> HarnessEvent {
        part(PartEvent::ThoughtStarted)
    }

    pub fn thought_text(text: &str) -> HarnessEvent {
        part(PartEvent::ThoughtText { text: text.into() })
    }

    pub fn tokens(estimated: u64) -> HarnessEvent {
        part(PartEvent::ThinkingTokens { estimated })
    }

    pub fn thought_end(duration_ms: Option<u64>) -> HarnessEvent {
        part(PartEvent::ThoughtEnded { duration_ms })
    }

    pub fn added(task_id: &str, content: &str) -> HarnessEvent {
        added_doing(task_id, content, None)
    }

    pub fn added_doing(task_id: &str, content: &str, active_form: Option<&str>) -> HarnessEvent {
        part(PartEvent::Todo(TodoChange::Added {
            task_id: task_id.into(),
            content: content.into(),
            active_form: active_form.map(Into::into),
        }))
    }

    pub fn plan(content: &str) -> HarnessEvent {
        part(PartEvent::Plan(Box::new(PlanPart {
            form: PlanForm::Markdown,
            plan_id: "plan-1".into(),
            content: content.into(),
            path: None,
            meta: FoldMeta { more: false },
        })))
    }

    /// An artifact `/work/<name>` of `size` bytes.
    pub fn artifact(name: &str, size: u64) -> HarnessEvent {
        let mut link = fixtures::link();
        link.uri = format!("file:///work/{name}");
        link.name = name.into();
        link.meta.relative_path = name.into();
        link.size = Some(size);
        part(PartEvent::Artifact(Box::new(link)))
    }

    /// A turn with text, a thought, a tool call that runs and completes, a
    /// to-do entry, a plan, an artifact and text again.
    pub fn a_turn_of_every_part() -> Vec<HarnessEvent> {
        vec![
            started("s1"),
            text("Let me look."),
            thought_start(),
            thought_text("Why"),
            tokens(240),
            thought_end(Some(6_000)),
            call("toolu_1", ToolStatus::Pending),
            call("toolu_1", ToolStatus::InProgress),
            call("toolu_1", ToolStatus::Completed),
            added("1", "Write the test"),
            plan("# Plan\n"),
            artifact("report.md", 12),
            text("Done."),
            completed("s1", None),
        ]
    }

    /// A new agent of `fx`, sent `hi`: its id, and the events until its turn
    /// ends.
    pub async fn first_turn(fx: &Fx) -> (AgentId, Vec<EventKind>) {
        let Ok(agent) = fx.svc.create_agent(fx.repo.id).await else {
            panic!("the agent was not made");
        };
        let events = next_turn(fx, agent.id).await;
        (agent.id, events)
    }

    /// `agent` sent `hi`: the events until its turn ends.
    pub async fn next_turn(fx: &Fx, agent: AgentId) -> Vec<EventKind> {
        let mut rx = fx.live();
        let sent = fx.svc.send_message(agent, "hi".into()).await;
        assert!(sent.is_ok(), "the message was refused");
        until_turn_ends(&mut rx, agent).await
    }

    pub async fn rows(fx: &Fx, agent: AgentId) -> Vec<ChatMessage> {
        let Ok(rows) = fx.store.list_messages(agent, 0, 1000).await else {
            panic!("the rows did not read");
        };
        rows
    }
}
