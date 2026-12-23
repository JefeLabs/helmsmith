//! A routine's intents: made `Complete` by its run with no polish, sent only by it, never a
//! probing program's probe, and ended in one step while they wait. Over the daemon's intents
//! and agents services, a harness whose turns the tests control, and a stand-in `claude`
//! that answers `--version` only: no real program and no model turn runs.
#![cfg(unix)]

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use futures::stream::{self, BoxStream, StreamExt};
use helmsmith_contracts::agent::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_programs_service::{ProgramService, ProgramServiceHandle};
use helmsmith_protocol::agent::{AddSourceControl, AgentProgram, Effort, Repo};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{IntentId, ItemId, QuestionId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, Content, Intent, IntentKind, IntentOrigin, IntentState,
    IntentVersion, Item, ItemStatus, Patch, Phase, ReviewAction, RoutineRunOrigin, Seed,
    SeedSource, VersionAuthor,
};
use helmsmith_protocol::limits::{DiskReading, Limits, MemoryReading, GIB};
use helmsmith_protocol::program::HoldReason;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::intents::rows::intents::{repository_users, IntentRows};
use helmsmith_runtime::intents::{
    IntentError, IntentService, IntentServiceConfig, NewRoutineIntent, PolishRunner, StartCheck,
    Withdrawn,
};
use helmsmith_runtime::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use helmsmith_runtime::queue::{Scheduler, SchedulerHandle};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::repo_folders;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// Upper bound for anything the tests wait on; only guards against a hang.
const WAIT: Duration = Duration::from_secs(10);
const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;

// ---------------------------------------------------------------------------
// The harness

/// Turns under the test's control: a turn is one `TurnCompleted`. While [`Self::hold`] is
/// on, a turn started from then waits for a [`Self::release`] first, so its agent stays
/// working. Every request is kept.
struct GateHarness {
    held: AtomicBool,
    gate: Arc<Semaphore>,
    turns: AtomicUsize,
    requests: Mutex<Vec<TurnRequest>>,
}

impl GateHarness {
    fn new() -> Self {
        GateHarness {
            held: AtomicBool::new(false),
            gate: Arc::new(Semaphore::new(0)),
            turns: AtomicUsize::new(0),
            requests: Mutex::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<TurnRequest> {
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn hold(&self) {
        self.held.store(true, Ordering::SeqCst);
    }

    fn release(&self, turns: usize) {
        self.gate.add_permits(turns);
    }

    /// Waits until the harness has been asked to run `n` turns.
    async fn wait_turns(&self, n: usize) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.turns.load(Ordering::SeqCst) < n {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out; {} turns asked for, expected {n}",
                self.turns.load(Ordering::SeqCst)
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

#[async_trait]
impl Harness for GateHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let gate = self.held.load(Ordering::SeqCst).then(|| self.gate.clone());
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(req);
        self.turns.fetch_add(1, Ordering::SeqCst);
        Ok(stream::once(async move {
            if let Some(gate) = gate {
                if let Ok(permit) = gate.acquire().await {
                    permit.forget();
                }
            }
            stream::iter([HarnessEvent::TurnCompleted {
                session_id: "s1".into(),
                is_error: false,
                result_text: Some("done".into()),
            }])
        })
        .flatten()
        .boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used by these tests".into()))
    }
}

struct NoPolish;

impl PolishRunner for NoPolish {
    fn start(&self, _id: IntentId, _pass: u8) {}
}

// ---------------------------------------------------------------------------
// The fixture

struct Fx {
    tmp: TempDir,
    store: Store,
    bus: EventBus,
    h: Arc<GateHarness>,
    agents: AgentService,
    svc: IntentService,
    sched: SchedulerHandle,
    programs: ProgramService,
    clock: Arc<FixedClock>,
    repo: Repo,
    _plugins: PluginManager,
    _program_handle: ProgramServiceHandle,
    limits: LimitsMonitor,
    probe: ScriptedProbe,
    _tasks: TaskScope,
}

fn now() -> DateTime<Utc> {
    "2026-11-28T15:04:05Z"
        .parse()
        .unwrap_or_else(|e| panic!("the time parses: {e}"))
}

/// A `claude` that answers `--version` and does nothing else.
fn stand_in_claude(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude");
    std::fs::write(
        &path,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
    )
    .unwrap_or_else(|e| panic!("writes the stand-in: {e}"));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("makes the stand-in runnable: {e}"));
}

/// The plugins over a folder of `dir` holding a stand-in `claude`, and the program status
/// with its holds kept in `store` on `clock`.
async fn program_status(
    dir: &Path,
    store: &Store,
    bus: &EventBus,
    clock: &Arc<FixedClock>,
) -> (PluginManager, ProgramService) {
    let bin = dir.join("program-bin");
    std::fs::create_dir(&bin).unwrap_or_else(|e| panic!("makes the program folder: {e}"));
    stand_in_claude(&bin);
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![bin]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("starts the plugins: {e}"));
    let programs = ProgramService::new(plugins.clone())
        .with_holds(store.clone(), clock.clone())
        .await
        .unwrap_or_else(|e| panic!("opens the holds: {e}"));
    (plugins, programs)
}

/// A file database, one repository with git, the program status with its holds kept in
/// the store on a fixed clock (a stand-in `claude` its only program), a limits monitor
/// with every limit off, the intents service and a running scheduler.
async fn fx() -> Fx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let store = Store::open(&tmp.path().join("helmsmith.db"))
        .await
        .unwrap_or_else(|e| panic!("opens the store: {e}"));
    let bus = EventBus::new(4096);
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("makes the home: {e}"));
    let h = Arc::new(GateHarness::new());
    let clock = Arc::new(FixedClock::new(
        now(),
        FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("an offset")),
    ));
    let (plugins, programs) = program_status(tmp.path(), &store, &bus, &clock).await;
    let (kicker, sched_rx) = Scheduler::channel();
    let probe = ScriptedProbe::starved();
    let limits = LimitsMonitor::new(
        store.clone(),
        repo_folders(&store),
        bus.clone(),
        paths.home.clone(),
        Arc::new(probe.clone()),
        clock.clone(),
        Some(kicker.as_kick()),
    );
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
    let agents = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: h.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord,
        limits: Some(limits.clone()),
        programs: Some(programs.clone()),
        agent_env: None,
    });
    let repo_dir = tmp.path().join("shop-web");
    common::init_repo(&repo_dir);
    let repo = agents
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("adds the repository: {e}"));
    let svc = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: h.clone(),
        agents: agents.clone(),
        paths: paths.clone(),
        kicker: Some(kicker),
        tasks: tasks.clone(),
    })
    .with_polish_runner(Arc::new(NoPolish));
    let sched = Scheduler::spawn(
        sched_rx,
        svc.clone(),
        agents.clone(),
        store.clone(),
        bus.clone(),
    );
    let program_handle = programs.start(bus.clone(), CancellationToken::new());
    Fx {
        tmp,
        store,
        bus,
        h,
        agents,
        svc,
        sched,
        programs,
        clock,
        repo,
        _plugins: plugins,
        _program_handle: program_handle,
        limits,
        probe,
        _tasks: tasks,
    }
}

fn disk_gib(free: u64) -> DiskReading {
    DiskReading {
        available_bytes: free * GIB,
        total_bytes: 1000 * GIB,
    }
}

fn origin(automatic: bool) -> RoutineRunOrigin {
    RoutineRunOrigin {
        run_id: RoutineRunId::new(),
        routine_id: RoutineId::new(),
        label: "Start of day".into(),
        automatic,
        records: vec![],
        record_count: 0,
        model: None,
        effort: None,
    }
}

impl Fx {
    /// A routine's run's intent on the fixture's repository, made by the service.
    fn new_routine(&self, automatic: bool) -> NewRoutineIntent {
        NewRoutineIntent {
            origin: origin(automatic),
            title: "Start of day · Jan 11".into(),
            slug: format!("routine-20270111-{}", &RoutineRunId::new().to_string()[..6]),
            message: "Plan my day".into(),
            kind: IntentKind::Task,
            repo: self.repo.id,
            more_repos: vec![],
            program: Some(CLAUDE),
        }
    }

    async fn routine_intent(&self, automatic: bool) -> Intent {
        self.svc
            .make_routine_intent(self.new_routine(automatic))
            .await
            .unwrap_or_else(|e| panic!("makes the routine's intent: {e}"))
    }

    /// A person's `Complete` intent, inserted in the store.
    async fn person_intent(&self, slug: &str) -> Intent {
        let at = Utc::now();
        let content = Content {
            title: format!("Title of {slug}"),
            kind: IntentKind::Task,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        };
        let intent = Intent {
            id: IntentId::new(),
            repo_id: self.repo.id,
            more_repo_ids: vec![],
            slug: slug.into(),
            state: IntentState::Complete,
            phase: Phase::Review,
            seed: Seed {
                kind: None,
                source: SeedSource::Text,
                text: "seed".into(),
            },
            content: content.clone(),
            agent_id: None,
            created_at: at,
            updated_at: at,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: None,
            program: Some(CLAUDE),
            flow_run_id: None,
            parent_intent_id: None,
            group_id: None,
            role: None,
            references: vec![],
            skills: vec![],
        };
        let first = IntentVersion {
            intent_id: intent.id,
            version: 1,
            author: VersionAuthor::Seed,
            content,
            at,
        };
        self.store
            .insert_intent(&intent, &first)
            .await
            .unwrap_or_else(|e| panic!("inserts the intent: {e}"));
        intent
    }

    async fn get_opt(&self, id: IntentId) -> Option<Intent> {
        self.store
            .get_intent(id)
            .await
            .unwrap_or_else(|e| panic!("reads the intent: {e}"))
    }

    async fn get(&self, id: IntentId) -> Intent {
        self.store
            .get_intent(id)
            .await
            .unwrap_or_else(|e| panic!("reads the intent: {e}"))
            .unwrap_or_else(|| panic!("the intent is there"))
    }

    async fn agents_for(&self, id: IntentId) -> usize {
        let all = self
            .store
            .list_agents(true)
            .await
            .unwrap_or_else(|e| panic!("lists the agents: {e}"));
        all.iter().filter(|a| a.intent_id == Some(id)).count()
    }

    /// Another git repository beside the first.
    async fn git_repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        common::init_repo(&dir);
        self.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("adds the repository: {e}"))
    }

    /// A folder with no source control.
    async fn plain_repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("makes the folder: {e}"));
        self.agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("adds the folder: {e}"))
    }

    /// The agent defaults with `queue_limit` and `limits`.
    async fn set_defaults(&self, queue_limit: Option<u32>, limits: Limits) {
        self.svc
            .set_agent_defaults(AgentDefaults {
                queue_limit,
                limits,
                ..AgentDefaults::default()
            })
            .await
            .unwrap_or_else(|e| panic!("sets the defaults: {e}"));
    }

    /// The machine with plenty free, sampled.
    async fn plenty(&self) {
        self.probe.set_cpu(Some(10.0));
        self.probe.set_memory(Some(MemoryReading {
            available_bytes: 16 * GIB,
            total_bytes: 32 * GIB,
        }));
        self.probe.set_disks(Some(disk_gib(500)));
        self.limits.sample_now().await;
    }

    /// The intent a routine's run would make on `repo` (with `more` beside it), queued now:
    /// never written.
    fn candidate(&self, repo: &Repo, more: Vec<helmsmith_protocol::ids::RepoId>) -> Intent {
        let at = Utc::now();
        Intent {
            id: IntentId::new(),
            repo_id: repo.id,
            more_repo_ids: more,
            slug: "routine-20270111-6f1c2a".into(),
            state: IntentState::Queued,
            phase: Phase::Review,
            seed: Seed {
                kind: Some(IntentKind::Task),
                source: SeedSource::Text,
                text: "Plan my day".into(),
            },
            content: Content {
                title: "Start of day · Jan 11".into(),
                kind: IntentKind::Task,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: vec![],
            },
            agent_id: None,
            created_at: at,
            updated_at: at,
            queued_at: Some(at),
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: Some(IntentOrigin::Routine(origin(true))),
            program: Some(CLAUDE),
            flow_run_id: None,
            parent_intent_id: None,
            group_id: None,
            role: None,
            references: vec![],
            skills: vec![],
        }
    }

    async fn check(&self, candidate: &Intent, freeing: Option<IntentId>) -> StartCheck {
        self.svc
            .would_start_now(candidate, freeing)
            .await
            .unwrap_or_else(|e| panic!("the check reads: {e}"))
    }

    /// Claude Code held for 15 minutes from the clock's now.
    async fn hold_claude(&self) {
        let until = Some(self.clock.now() + TimeDelta::minutes(15));
        self.programs
            .set_hold(CLAUDE, HoldReason::Failing, until, None)
            .await
            .unwrap_or_else(|e| panic!("sets the hold: {e}"));
    }

    /// Claude Code held, then its hold's end passed: it is probing.
    async fn claude_probing(&self) {
        self.hold_claude().await;
        self.clock.advance(TimeDelta::minutes(15));
        self.programs.expire_due().await;
        assert_eq!(self.programs.held_programs().probing, [CLAUDE].into());
    }

    /// Events of `id` published after `seq`: (created, updated).
    fn events_since(&self, seq: u64, id: IntentId) -> (usize, usize) {
        let backlog = self
            .bus
            .subscribe(Some(seq))
            .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
            .backlog;
        let mut counts = (0, 0);
        for event in backlog {
            match event.kind {
                EventKind::IntentCreated(i) if i.id == id => counts.0 += 1,
                EventKind::IntentUpdated(i) if i.id == id => counts.1 += 1,
                _ => {}
            }
        }
        counts
    }
}

fn is_made_by_routine<T: std::fmt::Debug>(answer: Result<T, IntentError>) -> bool {
    match answer {
        Err(IntentError::MadeByRoutine) => true,
        other => panic!("expected made_by_routine, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// A routine's intents

#[tokio::test]
async fn a_routine_intent_is_made_complete_with_its_message_as_the_seed() {
    let f = fx().await;
    let seq = f.bus.latest_seq();
    let new = f.new_routine(true);
    let made_origin = new.origin.clone();
    let made = f
        .svc
        .make_routine_intent(new)
        .await
        .unwrap_or_else(|e| panic!("makes it: {e}"));
    assert_eq!(
        (made.state, made.phase.clone()),
        (IntentState::Complete, Phase::Review)
    );
    assert_eq!(
        (
            made.seed.source.clone(),
            made.seed.text.as_str(),
            made.seed.kind,
            made.content.title.as_str(),
            made.content.kind
        ),
        (
            SeedSource::Text,
            "Plan my day",
            Some(IntentKind::Task),
            "Start of day · Jan 11",
            IntentKind::Task
        )
    );
    assert_eq!(made.routine_origin(), Some(&made_origin));
    let c = &made.content;
    assert!(
        c.current_behavior.is_empty()
            && c.questions.is_empty()
            && c.preconditions.is_empty()
            && c.criteria.is_empty()
            && c.stories.is_empty()
            && c.depends_on.is_empty(),
        "no items"
    );
    assert_eq!(made.program, Some(CLAUDE));
    assert_eq!(f.get(made.id).await, made);
    assert_eq!(f.events_since(seq, made.id), (1, 0));
}

#[tokio::test]
async fn a_person_cannot_send_or_start_a_routine_intent_but_can_resolve_it() {
    let f = fx().await;
    let made = f.routine_intent(true).await;
    let id = made.id;
    assert!(is_made_by_routine(f.svc.send(id).await));
    assert!(is_made_by_routine(f.svc.start(id).await));
    assert!(is_made_by_routine(f.svc.update(id, Patch::default()).await));
    assert!(is_made_by_routine(f.svc.set_program(id, None).await));
    assert!(is_made_by_routine(
        f.svc.review(id, ItemId::new(), ReviewAction::Accept).await
    ));
    assert!(is_made_by_routine(
        f.svc.answer(id, QuestionId::new(), AnswerInput::Skip).await
    ));
    assert!(is_made_by_routine(f.svc.retry_polish(id).await));
    assert_eq!(f.agents_for(id).await, 0, "nothing was made");

    let sent = f
        .svc
        .send_routine_intent(id)
        .await
        .unwrap_or_else(|e| panic!("its routine sends it: {e}"));
    assert_eq!(sent.state, IntentState::Sent);
    let resolved = f
        .svc
        .resolve(id)
        .await
        .unwrap_or_else(|e| panic!("a person resolves it: {e}"));
    assert_eq!(resolved.state, IntentState::Resolved);

    // Held: Send answers Queued for both.
    f.hold_claude().await;
    let queued = f.routine_intent(true).await;
    let read = f.svc.send_routine_intent(queued.id).await;
    assert_eq!(read.map(|i| i.state).ok(), Some(IntentState::Queued));
    let resolved = f
        .svc
        .resolve(queued.id)
        .await
        .unwrap_or_else(|e| panic!("a person resolves a queued routine intent: {e}"));
    assert_eq!(resolved.state, IntentState::Resolved);
    assert_eq!(f.agents_for(queued.id).await, 0, "no agent was made");
    let own = f.person_intent("own").await;
    let read = f.svc.send(own.id).await;
    assert_eq!(read.map(|i| i.state).ok(), Some(IntentState::Queued));
    match f.svc.resolve(own.id).await {
        Err(IntentError::InvalidState {
            actual: IntentState::Queued,
            ..
        }) => {}
        other => panic!("a person's own queued intent is refused as today: {other:?}"),
    }
}

#[tokio::test]
async fn send_routine_intent_refuses_any_other_intent() {
    let f = fx().await;
    let own = f.person_intent("own").await;
    match f.svc.send_routine_intent(own.id).await {
        Err(IntentError::InvalidState { .. }) => {}
        other => panic!("expected invalid_state, got {other:?}"),
    }
    assert_eq!(f.get(own.id).await.state, IntentState::Complete);
}

#[tokio::test]
async fn a_routine_intent_is_never_a_dependency() {
    let f = fx().await;
    let routine = f.routine_intent(true).await;
    let own = f.person_intent("own").await;
    let mut with_item = f.get(own.id).await;
    let item = Item {
        id: ItemId::new(),
        text: "must land first".into(),
        status: ItemStatus::Pending,
        edited: false,
        intent_ref: Some(routine.id),
        fixed: false,
    };
    with_item.content.depends_on.push(item.clone());
    f.store
        .save_intent(&with_item)
        .await
        .unwrap_or_else(|e| panic!("saves the item: {e}"));
    match f.svc.review(own.id, item.id, ReviewAction::Accept).await {
        Err(IntentError::Invalid(sentence)) => assert_eq!(
            sentence,
            "an intent made by a routine cannot be a dependency"
        ),
        other => panic!("expected the refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn the_owned_pair_takes_routine_and_step_intents_only() {
    let f = fx().await;
    f.hold_claude().await;
    let made = f.routine_intent(true).await;
    let queued = f
        .svc
        .send_routine_intent(made.id)
        .await
        .unwrap_or_else(|e| panic!("sends it: {e}"));
    assert_eq!(queued.state, IntentState::Queued);
    let withdrawn = f
        .svc
        .withdraw_owned(made.id)
        .await
        .unwrap_or_else(|e| panic!("withdraws it: {e}"));
    assert_eq!(withdrawn.state, IntentState::Complete);
    let resolved = f
        .svc
        .resolve_owned(made.id)
        .await
        .unwrap_or_else(|e| panic!("resolves it: {e}"));
    assert_eq!(resolved.state, IntentState::Resolved);

    let own = f.person_intent("own").await;
    for answer in [
        f.svc.withdraw_owned(own.id).await,
        f.svc.resolve_owned(own.id).await,
    ] {
        match answer {
            Err(IntentError::InvalidState { .. }) => {}
            other => panic!("a person's intent is refused: {other:?}"),
        }
    }
    assert_eq!(f.get(own.id).await.state, IntentState::Complete);
}

#[tokio::test]
async fn withdraw_and_resolve_ends_only_a_waiting_intent() {
    let f = fx().await;
    f.hold_claude().await;
    let made = f.routine_intent(true).await;
    let sent = f.svc.send_routine_intent(made.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Queued));
    let seq = f.bus.latest_seq();
    match f.svc.withdraw_and_resolve_owned(made.id).await {
        Ok(Withdrawn::Ended(ended)) => assert_eq!(ended.state, IntentState::Resolved),
        other => panic!("expected Ended, got {other:?}"),
    }
    assert_eq!(f.get(made.id).await.state, IntentState::Resolved);
    assert_eq!(f.events_since(seq, made.id), (0, 1), "one IntentUpdated");

    f.programs
        .lift_hold(CLAUDE)
        .await
        .unwrap_or_else(|e| panic!("lifts the hold: {e}"));
    let running = f.routine_intent(true).await;
    let sent = f.svc.send_routine_intent(running.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Sent));
    match f.svc.withdraw_and_resolve_owned(running.id).await {
        Ok(Withdrawn::NotWaiting(left)) => assert_eq!(left.state, IntentState::Sent),
        other => panic!("expected NotWaiting, got {other:?}"),
    }
    assert_eq!(f.get(running.id).await.state, IntentState::Sent);
    assert!(matches!(
        f.svc.withdraw_and_resolve_owned(IntentId::new()).await,
        Ok(Withdrawn::Gone)
    ));
    let own = f.person_intent("own").await;
    assert!(matches!(
        f.svc.withdraw_and_resolve_owned(own.id).await,
        Err(IntentError::InvalidState { .. })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdraw_and_resolve_waits_for_the_start_lock() {
    let f = fx().await;
    f.hold_claude().await;
    let made = f.routine_intent(true).await;
    let sent = f.svc.send_routine_intent(made.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Queued));
    let starts = f.svc.hold_starts_for_test().await;
    let svc = f.svc.clone();
    let call = tokio::spawn(async move { svc.withdraw_and_resolve_owned(made.id).await });
    // The store answers from its own thread: yields alone would not give the call time to
    // write, so it is given half a second.
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!call.is_finished(), "it answered with the start lock held");
    assert_eq!(f.get(made.id).await.state, IntentState::Queued);
    drop(starts);
    let answer = tokio::time::timeout(WAIT, call)
        .await
        .unwrap_or_else(|_| panic!("it answered once the lock was free"))
        .unwrap_or_else(|e| panic!("the call ran: {e}"));
    assert!(matches!(answer, Ok(Withdrawn::Ended(_))), "{answer:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raced_queued_routine_intent_is_never_the_probe() {
    let f = fx().await;
    f.h.hold();
    // The program is probing before the routine's Send: its intent waits.
    f.claude_probing().await;
    let routine = f.routine_intent(true).await;
    let queued = f.svc.send_routine_intent(routine.id).await;
    assert_eq!(queued.map(|i| i.state).ok(), Some(IntentState::Queued));
    f.sched.run_pass().await;
    assert_eq!(f.get(routine.id).await.state, IntentState::Queued);
    // A person's intent of the same program is the probe.
    let person = f.person_intent("person").await;
    let sent = f.svc.send(person.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Sent));
    f.sched.run_pass().await;
    assert_eq!(f.get(routine.id).await.state, IntentState::Queued);
    assert_eq!(f.agents_for(routine.id).await, 0);
    f.h.release(1);
    f.h.wait_turns(1).await;

    // The program turns probing after the decision to start and before the program is
    // asked: the routine's Send answers Queued, and leaves no probe claim taken.
    let f = fx().await;
    f.h.hold();
    let armed = Arc::new(AtomicBool::new(true));
    let (programs, clock, hook_armed) = (f.programs.clone(), f.clock.clone(), armed.clone());
    f.svc.set_start_hook(Some(Arc::new(move |_id| {
        if hook_armed.swap(false, Ordering::SeqCst) {
            let probing = async {
                let until = Some(clock.now() + TimeDelta::minutes(15));
                programs
                    .set_hold(CLAUDE, HoldReason::Failing, until, None)
                    .await
                    .unwrap_or_else(|e| panic!("sets the hold: {e}"));
                clock.advance(TimeDelta::minutes(15));
                programs.expire_due().await;
            };
            tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(probing));
        }
    })));
    let routine = f.routine_intent(true).await;
    let answer = f.svc.send_routine_intent(routine.id).await;
    assert_eq!(answer.map(|i| i.state).ok(), Some(IntentState::Queued));
    assert_eq!(f.agents_for(routine.id).await, 0, "nothing was made");
    assert_eq!(f.programs.held_programs().probing, [CLAUDE].into());
    // No probe claim was left taken: a person's intent is the next probe.
    let person = f.person_intent("person").await;
    let sent = f.svc.send(person.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Sent));
    assert_eq!(f.get(routine.id).await.state, IntentState::Queued);
    f.h.release(1);
    f.h.wait_turns(1).await;
}

#[tokio::test]
async fn a_routine_run_s_model_and_effort_reach_its_agent() {
    let f = fx().await;
    let mut new = f.new_routine(true);
    new.origin.model = Some("opus".into());
    new.origin.effort = Some(Effort::High);
    let made = f
        .svc
        .make_routine_intent(new)
        .await
        .unwrap_or_else(|e| panic!("makes it: {e}"));
    let sent = f
        .svc
        .send_routine_intent(made.id)
        .await
        .unwrap_or_else(|e| panic!("sends it: {e}"));
    assert_eq!(sent.state, IntentState::Sent);
    f.h.wait_turns(1).await;
    let first =
        f.h.requests()
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("a turn ran"));
    assert_eq!(
        (first.model.as_deref(), first.effort),
        (Some("opus"), Some(Effort::High)),
        "the first message's turn already has them"
    );
    assert!(
        first.prompt.contains("## Request\n\nPlan my day"),
        "{}",
        first.prompt
    );
}

// ---------------------------------------------------------------------------
// The queue's read-only start check

#[tokio::test]
async fn the_read_only_check_answers_as_send_would() {
    let f = fx().await;
    let seq = f.bus.latest_seq();
    let before = f.store.queued_intents().await.unwrap_or_default().len();
    let candidate = f.candidate(&f.repo, vec![]);
    assert_eq!(f.check(&candidate, None).await, StartCheck::Now);

    // One agent working, and "Agents working at once" 1.
    f.h.hold();
    let working = f.person_intent("working").await;
    let sent = f.svc.send(working.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Sent));
    f.h.wait_turns(1).await;
    f.set_defaults(Some(1), Limits::default()).await;
    assert_eq!(
        f.check(&candidate, None).await,
        StartCheck::Waits { folder: false }
    );

    // A hold on every start: a memory floor over a starved machine.
    f.set_defaults(
        None,
        Limits {
            memory_min_free_gb: Some(4),
            ..Limits::default()
        },
    )
    .await;
    f.limits.sample_now().await;
    assert_eq!(
        f.check(&candidate, None).await,
        StartCheck::Waits { folder: false }
    );

    // A set whose second repository's disk is low; the minute of spacing after the last
    // start is up.
    let other = f.git_repo("shop-api").await;
    f.clock.advance(TimeDelta::seconds(60));
    f.plenty().await;
    f.probe.set_disk(&other.path, Some(disk_gib(5)));
    f.limits.sample_now().await;
    f.set_defaults(
        None,
        Limits {
            disk_min_free_gb: Some(10),
            ..Limits::default()
        },
    )
    .await;
    assert_eq!(
        f.check(&f.candidate(&f.repo, vec![]), None).await,
        StartCheck::Now
    );
    let set = f.candidate(&f.repo, vec![other.id]);
    assert!(
        matches!(f.check(&set, None).await, StartCheck::Waits { .. }),
        "a set with a low disk waits"
    );

    // Nothing was written or published by the checks.
    assert_eq!(
        f.store.queued_intents().await.unwrap_or_default().len(),
        before
    );
    assert!(f.get_opt(candidate.id).await.is_none());
    assert_eq!(f.events_since(seq, candidate.id), (0, 0));
    assert_eq!(f.events_since(seq, set.id), (0, 0));
    f.h.release(1);
}

#[tokio::test]
async fn a_folder_freed_by_the_last_run_is_not_held() {
    let f = fx().await;
    let folder = f.plain_repo("shop-docs").await;
    let mut new = f.new_routine(true);
    new.repo = folder.id;
    let last = f
        .svc
        .make_routine_intent(new)
        .await
        .unwrap_or_else(|e| panic!("makes the last run's intent: {e}"));
    let sent = f.svc.send_routine_intent(last.id).await;
    assert_eq!(sent.map(|i| i.state).ok(), Some(IntentState::Sent));
    f.h.wait_turns(1).await;
    let agent = f
        .get(last.id)
        .await
        .agent_id
        .unwrap_or_else(|| panic!("an agent"));
    let deadline = tokio::time::Instant::now() + WAIT;
    while f.agents.turn_in_flight(agent) {
        assert!(tokio::time::Instant::now() < deadline, "the turn ended");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let candidate = f.candidate(&folder, vec![]);
    assert_eq!(
        f.check(&candidate, None).await,
        StartCheck::Waits { folder: true }
    );
    assert_eq!(f.check(&candidate, Some(last.id)).await, StartCheck::Now);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_read_only_check_takes_no_lock() {
    let f = fx().await;
    let candidate = f.candidate(&f.repo, vec![]);
    let _starts = f.svc.hold_starts_for_test().await;
    let checked = tokio::time::timeout(WAIT, f.svc.would_start_now(&candidate, None)).await;
    match checked {
        Ok(Ok(StartCheck::Now)) => {}
        other => panic!("it answers with the start lock held: {other:?}"),
    }
}
