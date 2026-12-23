//! A daemon's routines over its real intents, agents and operations, as
//! `main.rs` wires them: the shared gate (`AutomaticGate`, the routines
//! counted in it), the Solo runs (`RuntimeSoloRuns`), and the routine clock
//! ticked by hand on a fake tick clock at Monday 2027-01-11, 08:00 in New
//! York. A harness whose turns the test holds and releases stands in for
//! every program: no real program and no model turn runs. The Solo runs
//! carry one fault a test may arm. Each test binary uses a part of it.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, Utc};
use futures::stream::{self, BoxStream, StreamExt};
use helmsmith_contracts::agent::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use helmsmith_plugin_host::StaticSecrets;
use helmsmith_protocol::agent::{AddSourceControl, Isolation, Repo};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId, RoutineId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::{DiskReading, Limits, MemoryReading, GIB};
use helmsmith_protocol::routine::{ChangedBy, RoutineRun, RunState, SaveRoutine};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig, PolishRunner};
use helmsmith_runtime::intents::{NewRoutineIntent, Withdrawn};
use helmsmith_runtime::limits::{FixedClock, LimitsMonitor, ScriptedProbe};
use helmsmith_runtime::operations::GateRefusal;
use helmsmith_runtime::operations::{AutomaticGate, OperationService};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{ManagerConfig, PluginManager};
use helmsmith_runtime::queue::{Scheduler, SchedulerHandle};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::repo_folders;
use helmsmith_runtime::routine_runs::RuntimeSoloRuns;
use helmsmith_runtime::routines::clock::FakeTickClock;
use helmsmith_runtime::routines::rows::RoutineRows;
use helmsmith_runtime::routines::rows::StoredRoutine;
use helmsmith_runtime::routines::run::{
    FolderHolder, RoutineRuns, RunIntent, RunParts, SoloRuns, SoloStart,
};
use helmsmith_runtime::routines::tick::{ClockParts, RoutineClock};
use helmsmith_runtime::routines::{RoutineService, RoutinesConfig};
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::store::StoreError;
use helmsmith_runtime::tasks::TaskScope;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Semaphore;

/// Upper bound for anything the tests wait on; only guards against a hang.
pub const WAIT: Duration = Duration::from_secs(10);
/// Monday 2027-01-11, 08:00 in New York.
pub const START: &str = "2027-01-11T13:00:00Z";

pub fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

/// Turns under the test's control: a turn is one `TurnCompleted`; while
/// [`Turns::hold`] is on, a turn started from then waits for a release.
pub struct Turns {
    held: AtomicBool,
    gate: Arc<Semaphore>,
    pub asked: AtomicUsize,
    pub prompts: std::sync::Mutex<Vec<String>>,
}

impl Turns {
    pub fn hold(&self) {
        self.held.store(true, Ordering::SeqCst);
    }

    pub fn unhold(&self) {
        self.held.store(false, Ordering::SeqCst);
    }

    pub fn release(&self, n: usize) {
        self.gate.add_permits(n);
    }
}

#[async_trait]
impl Harness for Turns {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let gate = self.held.load(Ordering::SeqCst).then(|| self.gate.clone());
        self.prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(req.prompt);
        self.asked.fetch_add(1, Ordering::SeqCst);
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

/// The daemon's Solo runs, with a fault the test arms: while
/// `panic_make` is set, a make-and-send panics.
pub struct FaultySolo {
    inner: RuntimeSoloRuns,
    pub panic_make: AtomicBool,
}

#[async_trait]
impl SoloRuns for FaultySolo {
    async fn intent_of(&self, id: IntentId) -> Result<Option<RunIntent>, StoreError> {
        self.inner.intent_of(id).await
    }

    fn turn_in_flight(&self, agent: AgentId) -> bool {
        self.inner.turn_in_flight(agent)
    }

    fn waits_for_person(&self, agent: AgentId) -> bool {
        self.inner.waits_for_person(agent)
    }

    async fn folder_holder(&self, repo: RepoId) -> Result<Option<FolderHolder>, StoreError> {
        self.inner.folder_holder(repo).await
    }

    async fn queue_refusal(
        &self,
        routine: &StoredRoutine,
        freeing: Option<IntentId>,
    ) -> Result<Option<GateRefusal>, StoreError> {
        self.inner.queue_refusal(routine, freeing).await
    }

    async fn make_and_send(&self, new: NewRoutineIntent) -> SoloStart {
        assert!(
            !self.panic_make.load(Ordering::SeqCst),
            "a made-up panic in a make-and-send"
        );
        self.inner.make_and_send(new).await
    }

    async fn withdraw_and_resolve(&self, id: IntentId) -> Result<Withdrawn, StoreError> {
        self.inner.withdraw_and_resolve(id).await
    }

    async fn resolve_made(&self, id: IntentId) -> Result<(), StoreError> {
        self.inner.resolve_made(id).await
    }

    async fn resolve_and_close(
        &self,
        id: IntentId,
        agent: Option<AgentId>,
    ) -> Result<(), &'static str> {
        self.inner.resolve_and_close(id, agent).await
    }

    async fn place_of(&self, routine: &StoredRoutine) -> Result<Isolation, StoreError> {
        self.inner.place_of(routine).await
    }
}

struct NoPolish;

impl PolishRunner for NoPolish {
    fn start(&self, _id: IntentId, _pass: u8) {}
}

pub struct RunWorld {
    pub tmp: TempDir,
    pub store: Store,
    pub bus: EventBus,
    pub turns: Arc<Turns>,
    pub agents: AgentService,
    pub intents: IntentService,
    pub routines: RoutineService,
    pub gate: AutomaticGate,
    pub ticks: Arc<FakeTickClock>,
    pub rc: Option<RoutineClock>,
    pub web: Repo,
    pub probe: ScriptedProbe,
    pub limits: LimitsMonitor,
    pub tasks: TaskScope,
    pub solo: Arc<FaultySolo>,
    _sched: SchedulerHandle,
    _plugins: PluginManager,
}

/// The routines over `ticks`, their runs wired through the shared gate as
/// `main.rs` wires them.
async fn wired(
    store: &Store,
    bus: &EventBus,
    plugins: &PluginManager,
    agents: &AgentService,
    intents: &IntentService,
    tasks: &TaskScope,
    ticks: &Arc<FakeTickClock>,
) -> (RoutineService, AutomaticGate, Arc<FaultySolo>) {
    let operations = OperationService::new(
        store.clone(),
        bus.clone(),
        plugins.clone(),
        agents.clone(),
        intents.clone(),
        None,
    );
    let gate = AutomaticGate::new(operations);
    let routines = RoutineService::open(RoutinesConfig {
        store: store.clone(),
        bus: bus.clone(),
        clock: ticks.clone(),
    })
    .await
    .unwrap_or_else(|e| panic!("opens the routines: {e}"));
    let solo = Arc::new(FaultySolo {
        inner: RuntimeSoloRuns {
            intents: intents.clone(),
            agents: agents.clone(),
            store: store.clone(),
        },
        panic_make: AtomicBool::new(false),
    });
    routines.set_runs(RunParts {
        gate: Arc::new(gate.clone()),
        solo: solo.clone(),
        work: Arc::new(helmsmith_runtime::routine_runs::RuntimeWorkReads {
            store: store.clone(),
            intents: helmsmith_runtime::intents::rows::intents::agent_intents(store),
        }),
        tasks: tasks.clone(),
    });
    gate.set_other(Arc::new(routines.clone()));
    (routines, gate, solo)
}

fn agent_service(
    store: &Store,
    bus: &EventBus,
    paths: &Paths,
    tasks: &TaskScope,
    turns: &Arc<Turns>,
    limits: &LimitsMonitor,
) -> AgentService {
    AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: turns.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: RepoCoordinator::new(store.clone(), paths.clone(), repository_users(store)),
        limits: Some(limits.clone()),
        programs: None,
        agent_env: None,
    })
}

pub async fn world() -> RunWorld {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let store = Store::open(&tmp.path().join("helmsmith.db"))
        .await
        .unwrap_or_else(|e| panic!("opens the store: {e}"));
    let bus = EventBus::new(8192);
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("makes the home: {e}"));
    let turns = Arc::new(Turns {
        held: AtomicBool::new(false),
        gate: Arc::new(Semaphore::new(0)),
        asked: AtomicUsize::new(0),
        prompts: std::sync::Mutex::new(Vec::new()),
    });
    let (kicker, sched_rx) = Scheduler::channel();
    let probe = ScriptedProbe::starved();
    let limits = LimitsMonitor::new(
        store.clone(),
        repo_folders(&store),
        bus.clone(),
        paths.home.clone(),
        Arc::new(probe.clone()),
        Arc::new(FixedClock::new(
            t(START),
            FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("an offset")),
        )),
        Some(kicker.as_kick()),
    );
    let agents = agent_service(&store, &bus, &paths, &tasks, &turns, &limits);
    let repo_dir = tmp.path().join("shop-web");
    crate::common::init_repo(&repo_dir);
    let web = agents
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("adds shop-web: {e}"));
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: turns.clone(),
        agents: agents.clone(),
        paths: paths.clone(),
        kicker: Some(kicker),
        tasks: tasks.clone(),
    })
    .with_polish_runner(Arc::new(NoPolish));
    let sched = Scheduler::spawn(
        sched_rx,
        intents.clone(),
        agents.clone(),
        store.clone(),
        bus.clone(),
    );
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("starts the plugins: {e}"));
    let ticks = FakeTickClock::new(t(START));
    let (routines, gate, solo) =
        wired(&store, &bus, &plugins, &agents, &intents, &tasks, &ticks).await;
    let mut rc = RoutineClock::new(
        routines.clone(),
        ClockParts {
            due_runs: Arc::new(RoutineRuns::new(routines.clone())),
            starts: Some(gate.starts().mutex()),
        },
    );
    rc.tick().await;
    RunWorld {
        tmp,
        store,
        bus,
        turns,
        agents,
        intents,
        routines,
        gate,
        ticks,
        rc: Some(rc),
        web,
        probe,
        limits,
        tasks,
        solo,
        _sched: sched,
        _plugins: plugins,
    }
}

impl RunWorld {
    /// A folder with no source control, added.
    /// A git for the daemon that keeps git from the system's and the
    /// user's configuration (scratch `HOME`, `GIT_CONFIG_GLOBAL=/dev/null`),
    /// and notes each call in `<scratch>/scratch-git/calls`: what a work read
    /// runs under ([`helmsmith_runtime::git::with_git_program`]).
    pub fn scratch_git(&self) -> std::path::PathBuf {
        let dir = self.tmp.path().join("scratch-git");
        std::fs::create_dir_all(dir.join("home/.config"))
            .unwrap_or_else(|e| panic!("no folder: {e}"));
        let real = helmsmith_runtime::git::programs_to_test()
            .into_iter()
            .next()
            .map(|(program, _)| program)
            .unwrap_or_else(|| panic!("no git to test with"));
        let body = format!(
            "echo called >> '{dir}/calls'\n\
             export HOME='{dir}/home' XDG_CONFIG_HOME='{dir}/home/.config' \
             GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null\n\
             exec '{real}' \"$@\"",
            dir = dir.display(),
            real = real.display()
        );
        helmsmith_test_support::shell_script(&dir.join("git"), &body)
    }

    /// How many times [`RunWorld::scratch_git`] ran.
    pub fn scratch_git_calls(&self) -> usize {
        std::fs::read_to_string(self.tmp.path().join("scratch-git/calls"))
            .map(|calls| calls.lines().count())
            .unwrap_or(0)
    }

    pub async fn plain(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("makes the folder: {e}"));
        self.agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("adds the folder: {e}"))
    }

    /// A routine `label` on weekdays at 08:50 New York time on `repo`, with
    /// `extra` keys.
    pub async fn make(&self, label: &str, repo: &Repo, extra: Value) -> RoutineId {
        let mut spec = json!({
            "label": label, "prompt": "Plan my day",
            "schedule": {"zone": "America/New_York", "times": ["50 8 * * 1-5"]},
            "repository": repo.id
        });
        if let (Some(spec), Some(extra)) = (spec.as_object_mut(), extra.as_object()) {
            for (k, v) in extra {
                spec.insert(k.clone(), v.clone());
            }
        }
        let save = SaveRoutine {
            routine: serde_json::from_value(spec).unwrap_or_else(|e| panic!("a routine: {e}")),
            by: ChangedBy::App,
        };
        self.routines
            .create(save)
            .await
            .unwrap_or_else(|e| panic!("makes the routine: {e:?}"))
            .id
    }

    /// Time passes while awake, and the clock ticks.
    pub async fn pass_and_tick(&mut self, d: Duration) {
        self.ticks.pass(d);
        let rc = self.rc.as_mut().unwrap_or_else(|| panic!("the clock"));
        rc.tick().await;
    }

    /// To Monday 08:50:20 New York time, and a tick.
    pub async fn pass_to_due(&mut self) {
        self.pass_and_tick(Duration::from_secs(50 * 60 + 20)).await;
    }

    /// To Tuesday 08:50:20 New York time, and a tick.
    pub async fn pass_to_next_day(&mut self) {
        use helmsmith_runtime::routines::TickClock;
        let target = t("2027-01-12T13:50:20Z");
        let d = (target - self.ticks.wall()).to_std().unwrap_or_default();
        self.pass_and_tick(d).await;
    }

    pub async fn rows(&self, id: RoutineId) -> Vec<RoutineRun> {
        self.store
            .runs_of(id, None, 200)
            .await
            .unwrap_or_else(|e| panic!("reads the runs: {e}"))
            .map(|page| page.runs)
            .unwrap_or_default()
    }

    /// Waits until `id`'s newest row is neither `starting` nor missing (its
    /// carrier wrote it; a tidy after it may still run).
    pub async fn settled(&self, id: RoutineId) -> RoutineRun {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let newest = self
                .rows(id)
                .await
                .into_iter()
                .find(|r| r.state != RunState::Missed);
            if let Some(row) = newest {
                if row.state != RunState::Starting {
                    return row;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the run did not settle"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Waits until `agent`'s turn has ended.
    pub async fn idle(&self, agent: helmsmith_protocol::ids::AgentId) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.agents.turn_in_flight(agent) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the turn did not end"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The machine with plenty free, and a memory floor: starts are spaced.
    pub async fn space_starts(&self) {
        self.probe.set_cpu(Some(10.0));
        self.probe.set_memory(Some(MemoryReading {
            available_bytes: 16 * GIB,
            total_bytes: 32 * GIB,
        }));
        self.probe.set_disks(Some(DiskReading {
            available_bytes: 500 * GIB,
            total_bytes: 1000 * GIB,
        }));
        self.limits.sample_now().await;
        self.intents
            .set_agent_defaults(AgentDefaults {
                limits: Limits {
                    memory_min_free_gb: Some(4),
                    ..Limits::default()
                },
                ..AgentDefaults::default()
            })
            .await
            .unwrap_or_else(|e| panic!("sets the limits: {e}"));
    }

    /// The routines' now, on the fake tick clock.
    pub fn routines_now(&self) -> DateTime<Utc> {
        use helmsmith_runtime::routines::TickClock;
        self.ticks.wall()
    }
}
