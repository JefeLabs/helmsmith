//! What the tests of prompt-based operations share: a daemon's state over a
//! real plugin manager (two in-process ticket plugins, synced), the agent,
//! intent, monitor and operation services built as the daemon builds them, a
//! git repository added to the daemon, and a few helpers. Declared in a test
//! file with `#[path = "common/operations.rs"] mod operations_support;` beside
//! `mod common;`, never in `common/mod.rs`.
//!
//! The tests run on real time, so a test's own `tokio::time::sleep` ends, and
//! every helper that waits sleeps 10 ms between looks and gives up after 10
//! seconds by `std::time::Instant`. No helper unwraps: each fails with a
//! message.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{FixedOffset, TimeDelta, Utc};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_contracts::agent::{HarnessEvent, TurnRequest};
use helmsmith_plugin_host::{
    CommandFinder, CommandOverride, LinkedRuntime, OverrideTo, PluginRuntime, Secret, StaticSecrets,
};
use helmsmith_plugin_protocol::{
    HostApi, Item, Manifest, Plugin, PluginError, SyncPage, SyncRequest,
};
use helmsmith_programs_service::{ProgramService, ProgramServiceHandle};
use helmsmith_protocol::agent::{Agent, AgentProgram, Isolation, Repo, SourceControl};
use helmsmith_protocol::event::Event;
use helmsmith_protocol::hosts::remote_identity;
use helmsmith_protocol::ids::{AlertId, IntentId, OperationCallId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, IntentFilter, IntentState, IsolationSettings};
use helmsmith_protocol::monitor::{AlertLevel, MonitorKind, MonitorTarget, NewMonitor};
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, CallTarget, CapSetting, NewPromptOperation, OperationAppliesTo,
    OperationCall, OperationCallRequest, OperationCallsQuery, OperationOutcome, OperationScope,
    OperationTarget, PromptOperation,
};
use helmsmith_protocol::sandbox::{SandboxKind, SandboxSettings};
use helmsmith_runtime::agents::rows::agents::isolation_agents;
use helmsmith_runtime::api::{router, AppState};
use helmsmith_runtime::engine::check::BUILT_IMAGE;
use helmsmith_runtime::engine::lookup::EngineLookup;
use helmsmith_runtime::engine::ContainerEngine;
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::limits::{
    FixedClock, LimitsMonitor, ScriptedProbe, SystemClock, WallClock as _,
};
use helmsmith_runtime::monitors::rows::monitors::{AlertsQuery, MonitorRows, StoredMonitor};
use helmsmith_runtime::monitors::MonitorService;
use helmsmith_runtime::operations::rows::operations::OperationRows;
use helmsmith_runtime::operations::{
    gather, AutomaticGate, AutomaticRuns, Gather, Gathered, OperationError, OperationService,
};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::rows::plugins::PluginRows;
use helmsmith_runtime::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
    DOCKER_SANDBOXES_PLUGIN_ID, STRANDS_BOX_PLUGIN_ID,
};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::{repo_folders, RepoRows};
use helmsmith_runtime::sandbox::fake::FakeSandbox;
use helmsmith_runtime::sandbox::machine::Machine;
use helmsmith_runtime::sandbox::service::{SandboxConfig, SandboxService};
use helmsmith_runtime::sandbox::SandboxAdapters;
use helmsmith_runtime::secrets::{AgentEnv, AgentEnvSource, GitCredential, SecretsService};
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use helmsmith_test_support::FakeDocker;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

pub const TOKEN: &str = "test-token-123";
/// How long a waiting helper looks before it gives up.
pub const WAIT: Duration = Duration::from_secs(10);
/// The made-up `origin` of the fixture's repository; nothing is fetched from it.
pub const ORIGIN: &str = "https://example.com/octo/alpha.git";

const TICKETS: &str = r#"
id = "tickets"
name = "Tickets"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 3600
shape = "ticket"

[[resources.fields]]
key = "reference"
label = "Reference"
type = "text"
role = "reference"

[[resources.fields]]
key = "state"
label = "State"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", category = "todo" },
  { value = "closed", label = "Closed", category = "done" },
]

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"
role = "repository"

[[resources.fields]]
key = "body"
label = "Body"
type = "text"

[[prompt_operations]]
id = "summarize"
label = "Summarize tickets"
applies_to = { resource = "ticket", scope = "dataset" }
prompt = "Summarize these {count} tickets."

[[prompt_operations]]
id = "sweep_all"
label = "Sweep all tickets"
applies_to = { shape = "ticket", scope = "dataset" }
prompt = "Sort these {count} tickets."
"#;

const DESK: &str = r#"
id = "desk"
name = "Desk"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "case"
label = "Cases"
interval_secs = 3600
shape = "ticket"

[[resources.fields]]
key = "state"
label = "State"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", category = "todo" },
  { value = "closed", label = "Closed", category = "done" },
]
"#;

fn time(text: &str) -> chrono::DateTime<Utc> {
    text.parse()
        .unwrap_or_else(|e| panic!("a test time {text:?} does not parse: {e}"))
}

/// A plugin whose sync answers the same items every time, as one whole page.
struct Fixed(Vec<Item>);

impl Plugin for Fixed {
    fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
        let mut page = SyncPage::new(self.0.clone());
        page.done = true;
        page.snapshot_complete = true;
        Ok(page)
    }
}

fn loaded(manifest: &str, items: Vec<Item>) -> LoadedPlugin {
    let runtime: Arc<dyn PluginRuntime> = Arc::new(LinkedRuntime::new(
        Arc::new(Fixed(items)),
        Duration::from_secs(60),
    ));
    LoadedPlugin {
        manifest: Manifest::parse(manifest)
            .unwrap_or_else(|e| panic!("a test manifest does not parse: {e}")),
        origin: Origin::Installed,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// `T1` to `T5`, titled `First ticket` to `Fifth ticket`, newest `T5`; `T2`
/// and `T4` closed; `T3` names `repository`.
fn tickets(repository: &str) -> Vec<Item> {
    let titles = ["First", "Second", "Third", "Fourth", "Fifth"];
    titles
        .iter()
        .enumerate()
        .map(|(i, title)| {
            let n = i + 1;
            let state = if n % 2 == 0 { "closed" } else { "open" };
            let repository = if n == 3 { repository } else { "" };
            Item::new(format!("T{n}"), format!("{title} ticket"))
                .with_fields(json!({
                    "reference": format!("REF-{n}"),
                    "state": state,
                    "repository": repository,
                    "body": format!("Body of T{n}"),
                }))
                .with_updated_at(Some(time(&format!("2026-12-0{n}T10:00:00Z"))))
        })
        .collect()
}

fn cases() -> Vec<Item> {
    ["C1", "C2"]
        .iter()
        .enumerate()
        .map(|(i, id)| {
            Item::new(*id, format!("Case {}", i + 1))
                .with_fields(json!({ "state": "open" }))
                .with_updated_at(Some(time(&format!("2026-12-0{}T10:00:00Z", i + 1))))
        })
        .collect()
}

/// The fixture: a daemon's state and the handles a test reads it through.
pub struct OpsFx {
    pub tmp: TempDir,
    pub state: AppState,
    pub harness: FakeHarness,
    pub events: Mutex<broadcast::Receiver<Event>>,
    /// The git repository the fixture made, whose `origin` is [`ORIGIN`]:
    /// added to the daemon but by [`ops_fixture_without_repos`].
    pub repo: Repo,
    ops: OperationService,
    seen: Mutex<Vec<Event>>,
    _programs: Option<ProgramServiceHandle>,
    /// The engine of [`ops_fixture_with_containers`].
    fake: Option<FakeDocker>,
    /// How many times the agent service asked for an agent's environment.
    env_reads: Arc<AtomicUsize>,
    /// Whether [`OpsFx::operations`] keeps automatic intents as
    /// `OperationService::new` makes them: `true` in every fixture of this
    /// file but [`ops_fixture_with_follow_ups_no_intents`], whose services
    /// switch them off by name.
    pub automatic_intents: bool,
    /// The machine's readings the limits monitor takes.
    pub probe: ScriptedProbe,
    /// The limits monitor: connected to the agent service in a follow-ups
    /// fixture only.
    pub limits: LimitsMonitor,
    /// The monitors' own clock, of a follow-ups fixture.
    pub clock: MonitorsClock,
    /// The monitor service in use: the one `state` holds, until
    /// [`OpsFx::restart_monitors`] makes another.
    monitors: Mutex<MonitorService>,
    /// What a follow-ups fixture's monitors are followed by.
    followed: Option<FollowedBy>,
    /// How many numbered tickets a follow-ups fixture's plugin gives.
    tickets: usize,
    /// Whether a monitor is stored without its first evaluation, so its
    /// alerts open at a test's `evaluate_one`, once its operation is set.
    stored_monitors: bool,
}

/// The sign-in's refusal of [`ops_fixture_with_env`]'s tests.
pub const REFUSED_ENV: &str =
    "the agent's environment could not be put together: TOKEN (no such secret). See Settings, Secrets.";

/// What a fixture is built with besides its store.
#[derive(Default)]
struct Setup {
    /// A program service whose holds are kept.
    programs: bool,
    /// Big tickets in place of the synced plugins.
    big: Option<usize>,
    /// The repository made but not added.
    no_repos: bool,
    /// The agent service's environments, else none connected.
    env: Option<Result<AgentEnv, String>>,
    /// An engine on a copy of fake-docker, and a container the default
    /// place of a new agent.
    containers: bool,
    /// What a follow-ups fixture adds.
    follow_ups: Option<FollowUps>,
}

/// What a follow-ups fixture adds to the standard one.
#[derive(Clone, Copy)]
struct FollowUps {
    /// How many numbered tickets the plugin gives.
    tickets: usize,
    /// Whether its automatic runs may make intents.
    automatic_intents: bool,
    /// Whether a new agent's default place is a worktree in Strands Box.
    sandboxed: bool,
}

/// A made-up sign-in of the sandboxed fixtures, a key a leak would show.
const SANDBOX_KEY: &str = "sa-key-0001aaaa";
const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";

/// The fixture of a monitor's operation run when one of its alerts opens.
/// The `tickets` plugin holds `T1` to `Tn`, titled `Ticket 1` to `Ticket n`,
/// the odd ones open, each naming [`ORIGIN`]'s identity in `repository`. Its
/// monitor service runs on a clock of its own 25 hours behind the real time
/// and asks its follow-ups when an alert opens; it is never started, so a
/// test evaluates. The agent service has a limits monitor over a starved
/// probe and a fixed clock of its own, holding nothing while no limit is
/// set. New agents are worktree agents with no sandbox (the defaults), and
/// each turn of the harness waits 30 seconds before it ends.
pub async fn ops_fixture_with_follow_ups(n: usize) -> OpsFx {
    follow_ups_fixture(n, true, false, false).await
}

/// The same over a store the test opened (one on a file, for a test that
/// writes a row of its own through a second pool).
pub async fn ops_fixture_with_follow_ups_on(store: Store, n: usize) -> OpsFx {
    build(follow_ups_setup(n, true, false, false), store).await
}

/// The same, with automatic intents switched off.
pub async fn ops_fixture_with_follow_ups_no_intents(n: usize) -> OpsFx {
    follow_ups_fixture(n, false, false, false).await
}

/// The same with automatic intents on, a new agent's default place a
/// worktree in Strands Box, and a sign-in Strands Box carries. The sandbox
/// is a `FakeSandbox` (its tool a canary found only through its flag, so no
/// real `box` runs), reached through a program service whose finder reads a
/// folder of the test's own holding a `claude` stand-in, and nothing else.
pub async fn ops_fixture_with_follow_ups_sandboxed(n: usize) -> OpsFx {
    follow_ups_fixture(n, true, true, false).await
}

/// The sandboxed one, whose program service also keeps its holds and is
/// started, as [`ops_fixture_with_programs`]'s is.
pub async fn ops_fixture_with_follow_ups_and_programs(n: usize) -> OpsFx {
    follow_ups_fixture(n, true, true, true).await
}

/// The sandboxed one, whose agent environments are refused with
/// [`REFUSED_ENV`], as a sign-in that cannot be resolved is.
pub async fn ops_fixture_with_follow_ups_sandboxed_refused(n: usize) -> OpsFx {
    let setup = Setup {
        env: Some(Err(REFUSED_ENV.to_owned())),
        ..follow_ups_setup(n, true, true, false)
    };
    build(setup, memory().await).await
}

async fn follow_ups_fixture(
    tickets: usize,
    automatic_intents: bool,
    sandboxed: bool,
    programs: bool,
) -> OpsFx {
    let setup = follow_ups_setup(tickets, automatic_intents, sandboxed, programs);
    build(setup, memory().await).await
}

fn follow_ups_setup(
    tickets: usize,
    automatic_intents: bool,
    sandboxed: bool,
    programs: bool,
) -> Setup {
    let env = sandboxed.then(|| {
        Ok(AgentEnv::new(vec![(
            "ANTHROPIC_API_KEY".to_owned(),
            Secret::new(SANDBOX_KEY),
        )]))
    });
    Setup {
        programs,
        env,
        follow_ups: Some(FollowUps {
            tickets,
            automatic_intents,
            sandboxed,
        }),
        ..Setup::default()
    }
}

/// The fixture over a program service with no holds kept and none to find.
pub async fn ops_fixture() -> OpsFx {
    build(Setup::default(), memory().await).await
}

/// The same over a store the test opened (one on a file, for a test that
/// writes a row of its own through a second pool).
pub async fn ops_fixture_on(store: Store) -> OpsFx {
    build(Setup::default(), store).await
}

/// The same, but no plugin is on, and the store holds only `count` tickets `B00`,
/// `B01`, … of `tickets`, each with a `body` of 1 MiB, newest last. A plugin's
/// sync never gives a record's fields more than 64 KiB, so these are written to
/// the store as a page the runtime already validated.
pub async fn ops_fixture_with_big_items(count: usize) -> OpsFx {
    let setup = Setup {
        big: Some(count),
        ..Setup::default()
    };
    build(setup, memory().await).await
}

/// The same with no repository added to the daemon.
pub async fn ops_fixture_without_repos() -> OpsFx {
    let setup = Setup {
        no_repos: true,
        ..Setup::default()
    };
    build(setup, memory().await).await
}

/// The same with the agent service's environments answered by `env`, as the
/// daemon connects its secrets service.
pub async fn ops_fixture_with_env(env: Result<AgentEnv, String>) -> OpsFx {
    let setup = Setup {
        env: Some(env),
        ..Setup::default()
    };
    build(setup, memory().await).await
}

/// A source of agent environments that answers one fixed answer and counts
/// how many times it was asked.
struct FixedEnv {
    answer: Result<AgentEnv, String>,
    reads: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl AgentEnvSource for FixedEnv {
    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.answer.clone()
    }
}

/// A [`FixedEnv`] answering `answer`, counting its reads in `reads`; none
/// without an answer.
fn env_source(
    answer: Option<Result<AgentEnv, String>>,
    reads: &Arc<AtomicUsize>,
) -> Option<Arc<dyn AgentEnvSource>> {
    let reads = reads.clone();
    answer.map(|answer| Arc::new(FixedEnv { answer, reads }) as Arc<dyn AgentEnvSource>)
}

async fn memory() -> Store {
    Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"))
}

/// The same with a program service whose holds are kept: a stand-in `claude`
/// that answers `--version` only (its guard line in its second line, warmed
/// through `helmsmith_test_support`), found by a `CommandFinder` of the
/// test's own folder.
pub async fn ops_fixture_with_programs() -> OpsFx {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    build(setup, memory().await).await
}

/// The same over an engine on a copy of fake-docker (its image present,
/// [`ORIGIN`] reached as a bare repository of the test's own folder through
/// its `remotes`), a new agent's default place a container, and an
/// environment that holds a made-up Claude Code sign-in. No real `docker`
/// runs, and the fake runs no program in a container: turns are the fake
/// harness's.
pub async fn ops_fixture_with_containers() -> OpsFx {
    let env = AgentEnv::new(vec![(
        "CLAUDE_CODE_OAUTH_TOKEN".to_owned(),
        Secret::new("sa-oauth-4e1d"),
    )]);
    let setup = Setup {
        programs: true,
        env: Some(Ok(env)),
        containers: true,
        ..Setup::default()
    };
    build(setup, memory().await).await
}

/// When `wanted`, a fake engine under `<tmp>/engine` whose image is present
/// and whose `remotes` reach [`ORIGIN`] as `<tmp>/remote.git`, holding
/// `repo`'s `main`, with a container the default place of a new agent.
async fn fake_engine(
    wanted: bool,
    store: &Store,
    tmp: &TempDir,
    repo: &Repo,
) -> Option<FakeDocker> {
    if !wanted {
        return None;
    }
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("the defaults were not saved: {e}"));
    let fake = FakeDocker::new(&tmp.path().join("engine"));
    fake.set("images", &format!("{BUILT_IMAGE}\n"));
    let bare = tmp.path().join("remote.git");
    std::fs::create_dir_all(&bare).unwrap_or_else(|e| panic!("no remote folder: {e}"));
    crate::common::git(&bare, &["init", "--bare", "-b", "main"]);
    fake.set("remotes", &format!("{ORIGIN} {}\n", bare.display()));
    let bare = bare.to_string_lossy();
    crate::common::git(&repo.path, &["push", "--force", bare.as_ref(), "main"]);
    Some(fake)
}

/// `count` tickets with a 1 MiB `body` each, `B00` the oldest.
fn big_tickets(count: usize) -> Vec<Item> {
    (0..count)
        .map(|n| {
            Item::new(format!("B{n:02}"), format!("Big ticket {n}"))
                .with_fields(json!({
                    "reference": format!("BIG-{n}"),
                    "state": "open",
                    "repository": "",
                    "body": "x".repeat(1024 * 1024),
                }))
                .with_updated_at(Some(
                    time("2026-12-01T10:00:00Z")
                        + chrono::TimeDelta::minutes(i64::try_from(n).unwrap_or_default()),
                ))
        })
        .collect()
}

/// A git repository at `<tmp>/<name>` with one commit and `origin` at
/// `origin`, added to `store` when `added`.
async fn make_repo(store: &Store, tmp: &TempDir, name: &str, origin: &str, added: bool) -> Repo {
    let dir = tmp.path().join(name);
    crate::common::init_repo(&dir);
    crate::common::git(&dir, &["remote", "add", "origin", origin]);
    let repo = Repo {
        id: RepoId::new(),
        path: dir,
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    if added {
        store
            .insert_repo(&repo)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e}"));
    }
    repo
}

/// `<tmp>/program-bin`, holding a stand-in `claude` that answers `--version`
/// only (its guard line in its second line, warmed through
/// `helmsmith_test_support`).
fn stand_in_claude(tmp: &TempDir) -> PathBuf {
    let bin = tmp.path().join("program-bin");
    std::fs::create_dir(&bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
    let claude = bin.join("claude");
    helmsmith_test_support::shell_script(
        &claude,
        "if [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi",
    );
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("claude is not executable: {e}"));
    bin
}

/// The program service `setup` asks for, and its handle when it is started:
/// the sandboxed one for a sandboxed follow-ups fixture (holds kept when
/// `setup.programs`), else the one of [`program_service`] when
/// `setup.programs`, else none.
async fn programs_of(
    setup: &Setup,
    store: &Store,
    bus: &EventBus,
    tmp: &TempDir,
    fake: Option<&FakeDocker>,
) -> (Option<ProgramService>, Option<ProgramServiceHandle>) {
    if setup.follow_ups.is_some_and(|f| f.sandboxed) {
        let (service, handle) = sandboxed_program_service(store, bus, tmp, setup.programs).await;
        return (Some(service), handle);
    }
    if !setup.programs {
        return (None, None);
    }
    let (service, handle) = program_service(store, bus, tmp, fake).await;
    (Some(service), Some(handle))
}

/// A program service over a stand-in `claude` in `<tmp>/program-bin`, its
/// holds kept in `store`, over an engine on `fake` when one is given.
async fn program_service(
    store: &Store,
    bus: &EventBus,
    tmp: &TempDir,
    fake: Option<&FakeDocker>,
) -> (ProgramService, ProgramServiceHandle) {
    let bin = stand_in_claude(tmp);
    let manager = PluginManager::start(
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
    .unwrap_or_else(|e| panic!("the programs' manager did not start: {e}"));
    let service = match fake {
        Some(fake) => ProgramService::new(manager).with_engine(ContainerEngine::new(
            EngineLookup::flagged(fake.file()),
            store.clone(),
            isolation_agents(store),
        )),
        None => ProgramService::new(manager),
    };
    let service = service
        .with_holds(store.clone(), Arc::new(SystemClock))
        .await
        .unwrap_or_else(|e| panic!("the holds did not open: {e}"));
    let handle = service.start(bus.clone(), CancellationToken::new());
    (service, handle)
}

/// A program service that reaches Strands Box through a `FakeSandbox`: the
/// tool a canary in `<tmp>/tools`, found only through its flag, so no real
/// `box` runs; the plugins' finder reads `<tmp>/program-bin` only, which
/// holds the `claude` stand-in. With `holds`, its holds are kept in `store`
/// and it is started (its handle returned).
async fn sandboxed_program_service(
    store: &Store,
    bus: &EventBus,
    tmp: &TempDir,
    holds: bool,
) -> (ProgramService, Option<ProgramServiceHandle>) {
    let bin = stand_in_claude(tmp);
    let tools = tmp.path().join("tools");
    std::fs::create_dir(&tools).unwrap_or_else(|e| panic!("no tools folder: {e}"));
    let tool = crate::common::sandbox::canary(&tools, "box");
    let fake = Arc::new(FakeSandbox::new());
    // Before the manager reads the adapters' words.
    fake.wrapping(vec![AgentProgram::ClaudeCode]);
    let adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, fake);
    let manager = sandbox_plugins(store, bus, bin, &adapters).await;
    let flag = CommandOverride {
        flag: "--box-bin".to_owned(),
        to: OverrideTo::Path(tool),
    };
    let sandboxes = SandboxService::new(
        SandboxConfig {
            adapters,
            dirs: vec![tools],
            flags: BTreeMap::from([(SandboxKind::StrandsBox, flag)]),
            guarded: true,
            machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true),
            home: Some("/path/to/home".into()),
        },
        manager.clone(),
        store.clone(),
        isolation_agents(store),
    );
    let service = ProgramService::new(manager).with_sandboxes(sandboxes);
    if !holds {
        return (service, None);
    }
    let service = service
        .with_holds(store.clone(), Arc::new(SystemClock))
        .await
        .unwrap_or_else(|e| panic!("the holds did not open: {e}"));
    let handle = service.start(bus.clone(), CancellationToken::new());
    (service, Some(handle))
}

/// The embedded plugins with the test's Strands Box manifest in place of the
/// embedded sandboxes, its adapters' words from `adapters`, its finder
/// reading `bin` only.
async fn sandbox_plugins(
    store: &Store,
    bus: &EventBus,
    bin: PathBuf,
    adapters: &SandboxAdapters,
) -> PluginManager {
    let mut plugins: Vec<LoadedPlugin> = embedded_plugins()
        .into_iter()
        .filter(|p| {
            ![STRANDS_BOX_PLUGIN_ID, DOCKER_SANDBOXES_PLUGIN_ID].contains(&p.manifest.id().as_ref())
        })
        .collect();
    plugins.push(LoadedPlugin {
        manifest: Manifest::parse(crate::common::sandbox::STRANDS_BOX_MANIFEST)
            .unwrap_or_else(|e| panic!("the manifest is not valid: {e}")),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::ManifestOnly),
        icons: Vec::new(),
        notes: Vec::new(),
    });
    let config = ManagerConfig {
        isolation_adapters: adapters.words(),
        commands: CommandFinder::new(vec![bin]),
        ..ManagerConfig::default()
    };
    PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        config,
    )
    .await
    .unwrap_or_else(|e| panic!("the sandboxes' manager did not start: {e}"))
}

/// A new agent's default place a worktree in Strands Box.
async fn sandbox_defaults(store: &Store) {
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            sandbox: SandboxSettings {
                default: Some(SandboxKind::StrandsBox),
                ..SandboxSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("the defaults were not saved: {e}"));
}

/// `T1` to `Tn`, titled `Ticket 1` to `Ticket n`, the odd ones open, each
/// naming `repository`; `Tn` the newest.
fn numbered_tickets(n: usize, repository: &str) -> Vec<Item> {
    (1..=n)
        .map(|i| {
            let state = if i % 2 == 1 { "open" } else { "closed" };
            Item::new(format!("T{i}"), format!("Ticket {i}"))
                .with_fields(json!({
                    "reference": format!("REF-{i}"),
                    "state": state,
                    "repository": repository,
                    "body": format!("Body of T{i}"),
                }))
                .with_updated_at(Some(
                    time("2026-12-01T10:00:00Z")
                        + TimeDelta::minutes(i64::try_from(i).unwrap_or_default()),
                ))
        })
        .collect()
}

/// The fake harness: no turn scripted, or for a follow-ups fixture 64 turns
/// that each wait 30 seconds before they end, so an agent started keeps its
/// turn in flight through a test.
fn fake_harness(follow_ups: bool) -> FakeHarness {
    if !follow_ups {
        return FakeHarness::scripted(vec![]);
    }
    let turn = vec![HarnessEvent::TurnCompleted {
        session_id: "s-follow-up".to_owned(),
        is_error: false,
        result_text: None,
    }];
    FakeHarness::scripted(vec![turn; 64]).with_delay(Duration::from_secs(30))
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap_or_else(|| panic!("no UTC offset"))
}

/// A limits monitor over `probe` and a clock of its own, fixed at the real
/// time; no sample taken yet.
fn limits_monitor(
    store: &Store,
    bus: &EventBus,
    paths: &Paths,
    probe: &ScriptedProbe,
) -> LimitsMonitor {
    LimitsMonitor::new(
        store.clone(),
        repo_folders(store),
        bus.clone(),
        paths.home.clone(),
        Arc::new(probe.clone()),
        Arc::new(FixedClock::new(Utc::now(), utc())),
        None,
    )
}

/// What a follow-ups fixture's monitor service is made with: what runs a
/// monitor's operation, and the monitors' own clock.
#[derive(Clone)]
struct FollowedBy {
    runs: AutomaticRuns,
    /// The runs' gate: a test sets another feature's counts on it, or holds its lock.
    gate: AutomaticGate,
    clock: Arc<FixedClock>,
}

/// The monitor service over `plugins`; with `followed`, on its clock, asking
/// its runs when an alert opens.
fn monitor_service(
    store: &Store,
    bus: &EventBus,
    plugins: &PluginManager,
    followed: Option<FollowedBy>,
) -> MonitorService {
    let Some(FollowedBy { runs, clock, .. }) = followed else {
        return MonitorService::new(store.clone(), bus.clone(), Arc::new(plugins.clone()));
    };
    MonitorService::with_clock(
        store.clone(),
        bus.clone(),
        Arc::new(plugins.clone()),
        Arc::new(move || clock.now()),
    )
    .with_follow_ups(Arc::new(runs))
}

/// The monitors' clock of a fixture: a follow-ups fixture's own, else none
/// (they read the real time).
pub struct MonitorsClock(Option<Arc<FixedClock>>);

impl MonitorsClock {
    /// The monitors' time now.
    pub fn now(&self) -> chrono::DateTime<Utc> {
        self.0.as_ref().map_or_else(Utc::now, |clock| clock.now())
    }

    /// Moves a follow-ups fixture's monitors' clock on by `by`.
    pub fn advance(&self, by: TimeDelta) {
        self.0
            .as_ref()
            .unwrap_or_else(|| panic!("this fixture's monitors read the real time"))
            .advance(by);
    }
}

/// The manager over the two ticket plugins, neither on yet, `tickets` the
/// items of the `tickets` plugin.
async fn ticket_plugins(store: &Store, bus: &EventBus, tickets: Vec<Item>) -> PluginManager {
    PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![loaded(TICKETS, tickets), loaded(DESK, cases())],
        ManagerConfig::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

/// The program service, the environments' source and the limits monitor an
/// agent service is connected to, each if any.
type Connected = (
    Option<ProgramService>,
    Option<Arc<dyn AgentEnvSource>>,
    Option<LimitsMonitor>,
);

/// The agent and intent services over `harness`, and the coordinator of the
/// repositories they share, `connected` as it says.
fn agent_services(
    store: &Store,
    bus: &EventBus,
    deltas: &DeltaHub,
    tasks: &TaskScope,
    paths: &Paths,
    harness: &FakeHarness,
    connected: Connected,
) -> (AgentService, IntentService, RepoCoordinator) {
    let (programs, agent_env, limits) = connected;
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(store));
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits,
        programs,
        agent_env,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness.clone()),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks: tasks.clone(),
    });
    (service, intents, repo_coord)
}

/// The folders, the bus and its first subscription every fixture starts
/// from.
struct Base {
    tmp: TempDir,
    bus: EventBus,
    events: broadcast::Receiver<Event>,
    paths: Paths,
}

fn base() -> Base {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let bus = EventBus::new(1024);
    let events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("the bus did not subscribe: {e:?}"))
        .live;
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no home: {e}"));
    Base {
        tmp,
        bus,
        events,
        paths,
    }
}

/// The monitor service and the operation service over it; for a follow-ups
/// fixture what the monitors are followed by too: their follow-ups, run by
/// an operation service of no monitors on `tasks`, as the daemon's are
/// (automatic intents as `OperationService::new` makes them, or switched off
/// by name), and their own clock, 25 hours behind the real time.
fn operation_services(
    store: &Store,
    bus: &EventBus,
    agents: &AgentService,
    intents: &IntentService,
    plugins: &PluginManager,
    follow_ups: Option<FollowUps>,
    tasks: &TaskScope,
) -> (MonitorService, Option<FollowedBy>, OperationService) {
    let made = |monitors| {
        OperationService::new(
            store.clone(),
            bus.clone(),
            plugins.clone(),
            agents.clone(),
            intents.clone(),
            monitors,
        )
    };
    let followed = follow_ups.map(|f| {
        let gate = AutomaticGate::new(switched(made(None), f.automatic_intents));
        FollowedBy {
            runs: AutomaticRuns::new(gate.clone(), tasks.clone()),
            gate,
            clock: Arc::new(FixedClock::new(Utc::now() - TimeDelta::hours(25), utc())),
        }
    });
    let monitors = monitor_service(store, bus, plugins, followed.clone());
    let ops = made(Some(monitors.clone()));
    (monitors, followed, ops)
}

/// `ops` as `OperationService::new` made it when `automatic_intents`, else
/// with automatic intents switched off by name.
fn switched(ops: OperationService, automatic_intents: bool) -> OperationService {
    if automatic_intents {
        ops
    } else {
        ops.with_automatic_intents(false)
    }
}

/// A secrets service that finds no command and holds no secret.
fn no_secrets(paths: &Paths, bus: &EventBus) -> SecretsService {
    SecretsService::new(
        paths,
        &[],
        CommandFinder::new(Vec::new()),
        bus.clone(),
        None,
    )
}

async fn build(setup: Setup, store: Store) -> OpsFx {
    let Base {
        tmp,
        bus,
        events,
        paths,
    } = base();
    let (deltas, tasks) = (DeltaHub::new(), TaskScope::new());
    let repo = make_repo(&store, &tmp, "repo", ORIGIN, !setup.no_repos).await;
    let fake = fake_engine(setup.containers, &store, &tmp, &repo).await;
    let follow_ups = setup.follow_ups;
    if follow_ups.is_some_and(|f| f.sandboxed) {
        sandbox_defaults(&store).await;
    }
    let (programs, handle) = programs_of(&setup, &store, &bus, &tmp, fake.as_ref()).await;
    let harness = fake_harness(follow_ups.is_some());
    let env_reads = Arc::new(AtomicUsize::new(0));
    let agent_env = env_source(setup.env, &env_reads);
    let probe = ScriptedProbe::starved();
    let limits = limits_monitor(&store, &bus, &paths, &probe);
    let connected = follow_ups.map(|_| limits.clone());
    let (service, intents, repo_coord) = agent_services(
        &store,
        &bus,
        &deltas,
        &tasks,
        &paths,
        &harness,
        (programs.clone(), agent_env, connected.clone()),
    );
    let identity = remote_identity(ORIGIN).unwrap_or_else(|| panic!("the origin names no host"));
    let items = follow_ups.map_or_else(
        || tickets(&identity),
        |f| numbered_tickets(f.tickets, &identity),
    );
    let plugins = ticket_plugins(&store, &bus, items).await;
    let secrets = no_secrets(&paths, &bus);
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths,
        tasks.clone(),
    );
    let (monitors, followed, ops) = operation_services(
        &store, &bus, &service, &intents, &plugins, follow_ups, &tasks,
    );
    ops.start_housekeeping(&tasks).await;
    let state = AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: connected,
        programs,
        sign_ins: None,
        monitors: Some(monitors.clone()),
        flows: None,
        flow_runs: None,
        terminals: None,
        live: None,
        skill_packs: None,
        artifacts: None,
        routines: None,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from("test-instance"),
        ws_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        started_at: std::time::Instant::now(),
    };
    let fx = OpsFx {
        tmp,
        state,
        harness,
        events: Mutex::new(events),
        repo,
        ops,
        seen: Mutex::new(Vec::new()),
        _programs: handle,
        fake,
        env_reads,
        automatic_intents: follow_ups.is_none_or(|f| f.automatic_intents),
        probe,
        limits,
        clock: MonitorsClock(followed.as_ref().map(|f| f.clock.clone())),
        monitors: Mutex::new(monitors),
        followed,
        tickets: follow_ups.map_or(0, |f| f.tickets),
        stored_monitors: follow_ups.is_some(),
    };
    match setup.big {
        Some(count) => fx.seed_big_tickets(count).await,
        None => fx.synced().await,
    }
    fx
}

impl OpsFx {
    /// The operation service the fixture built, shared by every call, with
    /// automatic intents as `OperationService::new` makes them, or switched
    /// off by name when [`OpsFx::automatic_intents`] is false.
    pub fn operations(&self) -> OperationService {
        switched(self.ops.clone(), self.automatic_intents)
    }

    /// The monitor service in use: the one the fixture built, or the one
    /// [`OpsFx::restart_monitors`] made last.
    pub fn monitors(&self) -> MonitorService {
        self.monitors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The follow-ups' gate: only a follow-ups fixture has one.
    pub fn gate(&self) -> AutomaticGate {
        self.followed
            .as_ref()
            .map(|f| f.gate.clone())
            .unwrap_or_else(|| panic!("only a follow-ups fixture has a gate"))
    }

    /// A new monitor service over the same store, clock and follow-ups, as
    /// the next start of a daemon makes one; [`OpsFx::monitors`] gives it
    /// from now on (the routes keep the first).
    pub async fn restart_monitors(&self) {
        let followed = self
            .followed
            .clone()
            .unwrap_or_else(|| panic!("only a follow-ups fixture restarts its monitors"));
        let state = &self.state;
        let restarted = monitor_service(&state.store, &state.bus, &state.plugins, Some(followed));
        *self.monitors.lock().unwrap_or_else(PoisonError::into_inner) = restarted;
    }

    /// The id of monitor `monitor`'s alert about ticket `record`, the newest.
    pub async fn alert_of(&self, monitor: &str, record: &str) -> AlertId {
        let q = AlertsQuery {
            state: None,
            monitor: Some(monitor),
            monitors: None,
            before: None,
            limit: 500,
        };
        self.state
            .store
            .list_alerts(&q)
            .await
            .unwrap_or_else(|e| panic!("the alerts did not read: {e}"))
            .into_iter()
            .find(|a| a.record.as_ref().is_some_and(|r| r.id == record))
            .unwrap_or_else(|| panic!("no alert about {record}"))
            .id
    }

    /// How many intents are queued.
    pub async fn queue_len(&self) -> usize {
        self.state
            .intents
            .list(IntentFilter::default())
            .await
            .unwrap_or_else(|e| panic!("the intents did not read: {e}"))
            .iter()
            .filter(|i| i.state == IntentState::Queued)
            .count()
    }

    /// A person's `each` monitor over the open tickets, made through the
    /// monitor service; its id.
    pub async fn each_monitor_on_open_tickets(&self) -> String {
        self.made_monitor(ticket_monitor(MonitorKind::Each)).await
    }

    /// A person's `count` monitor over the open tickets, alerting at 3; its
    /// id.
    pub async fn count_monitor_on_open_tickets(&self) -> String {
        self.made_monitor(ticket_monitor(MonitorKind::Count)).await
    }

    /// A person's `count` monitor over `desk`'s cases, alerting at 1; its
    /// id.
    pub async fn count_monitor_on_desk_cases(&self) -> String {
        self.made_monitor(NewMonitor {
            label: "Cases".into(),
            target: MonitorTarget::Resource {
                plugin_id: "desk".into(),
                resource: "case".into(),
            },
            filter: json!({}),
            alert_at: Some(1),
            ..ticket_monitor(MonitorKind::Count)
        })
        .await
    }

    /// A person's `each` monitor over every one of `desk`'s cases, of level
    /// `warn`; its id.
    pub async fn each_monitor_on_desk_cases(&self) -> String {
        self.made_monitor(NewMonitor {
            label: "Cases".into(),
            target: MonitorTarget::Resource {
                plugin_id: "desk".into(),
                resource: "case".into(),
            },
            filter: json!({}),
            ..ticket_monitor(MonitorKind::Each)
        })
        .await
    }

    /// Made through the monitor service, which evaluates it at once; in a
    /// follow-ups fixture stored as it is, so its alerts open at the test's
    /// first `evaluate_one`, after its operation is set.
    async fn made_monitor(&self, new: NewMonitor) -> String {
        if !self.stored_monitors {
            return self
                .monitors()
                .create(new)
                .await
                .unwrap_or_else(|e| panic!("the monitor was not made: {e}"))
                .id;
        }
        let now = self.monitors_now();
        let stored = StoredMonitor {
            id: uuid::Uuid::new_v4().to_string(),
            spec: new,
            created_at: now,
            updated_at: now,
        };
        self.state
            .store
            .insert_user_monitor(&stored)
            .await
            .unwrap_or_else(|e| panic!("the monitor was not stored: {e}"));
        stored.id
    }

    /// The monitors' time now: their own clock's in a follow-ups fixture,
    /// else the real time.
    pub fn monitors_now(&self) -> chrono::DateTime<Utc> {
        self.clock.now()
    }

    /// Every call of monitor `monitor`, newest first, up to 200.
    pub async fn calls_of(&self, monitor: &str) -> Vec<OperationCall> {
        let q = OperationCallsQuery {
            monitor: Some(monitor.to_owned()),
            limit: Some(200),
            ..OperationCallsQuery::default()
        };
        self.state
            .store
            .calls(&q)
            .await
            .unwrap_or_else(|e| panic!("the calls did not read: {e}"))
    }

    /// Writes tickets `ids` again, open, as a sync of a page would.
    pub async fn open_tickets(&self, ids: &[&str]) {
        self.resync(ids, "state", json!("open")).await;
    }

    /// Writes tickets `ids` again, closed, as a sync of a page would.
    pub async fn close_tickets(&self, ids: &[&str]) {
        self.resync(ids, "state", json!("closed")).await;
    }

    /// Writes tickets `ids` again, naming no repository, as a sync of a
    /// page would.
    pub async fn without_repository(&self, ids: &[&str]) {
        self.resync(ids, "repository", json!("")).await;
    }

    /// Writes the numbered tickets `ids` again, as the plugin gives them
    /// but with field `key` set to `value`.
    async fn resync(&self, ids: &[&str], key: &str, value: Value) {
        let items: Vec<Item> = numbered_tickets(self.tickets, &self.repo_identity())
            .into_iter()
            .filter(|item| ids.contains(&item.id.as_str()))
            .map(|item| {
                let mut fields = item.fields.clone();
                fields[key] = value.clone();
                item.with_fields(fields)
            })
            .collect();
        assert_eq!(items.len(), ids.len(), "no such tickets: {ids:?}");
        self.seed(TICKETS, "ticket", items).await;
    }

    /// The agent defaults read, changed by `change`, and stored.
    pub async fn set_defaults(&self, change: impl FnOnce(&mut AgentDefaults)) {
        let store = &self.state.store;
        let mut defaults = store
            .agent_defaults()
            .await
            .unwrap_or_else(|e| panic!("the defaults did not read: {e}"));
        change(&mut defaults);
        store
            .set_setting("agent_defaults", &defaults)
            .await
            .unwrap_or_else(|e| panic!("the defaults were not saved: {e}"));
    }

    /// `n` automatic calls of a made-up operation, monitor and alerts, with
    /// `outcome` and `state`, made `hours_ago` before the monitors' now, each
    /// with no record.
    pub async fn insert_automatic_calls(
        &self,
        n: usize,
        outcome: OperationOutcome,
        state: CallState,
        hours_ago: i64,
    ) {
        for _ in 0..n {
            let call = self.automatic_call("made-up:op", outcome, state, hours_ago);
            self.insert_automatic(&call, &[]).await;
        }
    }

    /// One automatic `chat` call of a made-up operation and alert, of
    /// monitor `monitor`, with `state`, made `hours_ago` before the monitors'
    /// now, with no record.
    pub async fn insert_automatic_call_of(&self, monitor: &str, state: CallState, hours_ago: i64) {
        let mut call = self.automatic_call("made-up:op", OperationOutcome::Chat, state, hours_ago);
        call.started_by = CallStarter::Alert {
            alert_id: AlertId::new(),
            monitor_id: monitor.to_owned(),
            automatic: true,
        };
        self.insert_automatic(&call, &[]).await;
    }

    /// One automatic `intent` call of a made-up operation, monitor and alert,
    /// `started` with intent `intent`, made at the monitors' now.
    pub async fn insert_automatic_call_with_intent(&self, intent: IntentId) {
        let mut call = self.automatic_call(
            "made-up:op",
            OperationOutcome::Intent,
            CallState::Started,
            0,
        );
        call.intent_id = Some(intent);
        self.insert_automatic(&call, &[]).await;
    }

    /// One automatic `chat` call of operation `operation_id`, of a made-up
    /// monitor and alert, given ticket `record_id` as its one record.
    pub async fn insert_automatic_call_on(
        &self,
        operation_id: &str,
        record_id: &str,
        state: CallState,
        hours_ago: i64,
    ) {
        let record = RecordRef {
            plugin_id: "tickets".into(),
            resource: "ticket".into(),
            id: record_id.into(),
        };
        let mut call = self.automatic_call(operation_id, OperationOutcome::Chat, state, hours_ago);
        call.records = vec![record.clone()];
        call.record_count = 1;
        self.insert_automatic(&call, &[record]).await;
    }

    fn automatic_call(
        &self,
        operation_id: &str,
        outcome: OperationOutcome,
        state: CallState,
        hours_ago: i64,
    ) -> OperationCall {
        let at = self.monitors_now() - TimeDelta::hours(hours_ago);
        OperationCall {
            id: OperationCallId::new(),
            operation_id: operation_id.to_owned(),
            label: "Made-up operation".to_owned(),
            started_by: CallStarter::Alert {
                alert_id: AlertId::new(),
                monitor_id: uuid::Uuid::new_v4().to_string(),
                automatic: true,
            },
            state,
            outcome,
            agent_id: None,
            intent_id: None,
            records: Vec::new(),
            record_count: 0,
            left_out: 0,
            reason: None,
            created_at: at,
            updated_at: at,
        }
    }

    async fn insert_automatic(&self, call: &OperationCall, records: &[RecordRef]) {
        let written = self
            .state
            .store
            .insert_call(call, records, true)
            .await
            .unwrap_or_else(|e| panic!("the call was not stored: {e}"));
        assert!(written, "an automatic call of its alert is stored already");
    }

    /// The body of `POST /v1/monitors` that makes an `each` monitor over the
    /// open tickets.
    pub fn each_monitor_body(&self) -> Value {
        serde_json::to_value(ticket_monitor(MonitorKind::Each))
            .unwrap_or_else(|e| panic!("a monitor is not JSON: {e}"))
    }

    /// The body of `PUT /v1/monitors/{id}` that leaves monitor `id` as it is:
    /// every member of a new monitor, as the app sends an edit.
    pub async fn monitor_body(&self, id: &str) -> Value {
        let m = self
            .monitors()
            .get(id)
            .await
            .unwrap_or_else(|e| panic!("the monitor did not read: {e}"));
        let new = NewMonitor {
            label: m.label,
            target: m.target,
            filter: m.filter,
            kind: m.kind,
            level: m.level,
            warn_at: m.warn_at,
            alert_at: m.alert_at,
            // An `each` monitor takes none.
            compare: (m.kind == MonitorKind::Count).then_some(m.compare),
            hold_secs: m.hold_secs,
            renotify_secs: m.renotify_secs,
            message: m.message,
        };
        serde_json::to_value(new).unwrap_or_else(|e| panic!("a monitor is not JSON: {e}"))
    }

    /// How many times the agent service has asked for an agent's environment
    /// (none without one connected).
    pub fn env_reads(&self) -> usize {
        self.env_reads.load(Ordering::SeqCst)
    }

    /// This daemon's home folder.
    pub fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    /// Takes the `claude` stand-in out of the folder the program service
    /// looks in, as Claude Code not installed; before anything asked whether
    /// it runs, so no answer of it is kept.
    pub fn uninstall_claude(&self) {
        let claude = self.tmp.path().join("program-bin").join("claude");
        std::fs::remove_file(claude).unwrap_or_else(|e| panic!("claude was not removed: {e}"));
    }

    /// The program service of [`ops_fixture_with_programs`].
    pub fn programs(&self) -> &ProgramService {
        self.state
            .programs
            .as_ref()
            .unwrap_or_else(|| panic!("this fixture has no program service"))
    }

    /// The engine of [`ops_fixture_with_containers`].
    pub fn fake(&self) -> &FakeDocker {
        self.fake
            .as_ref()
            .unwrap_or_else(|| panic!("this fixture has no engine"))
    }

    /// A second git repository, `<tmp>/<name>`, with the made-up `origin`
    /// `https://example.com/octo/<name>.git`, added to the daemon.
    pub async fn add_repo(&self, name: &str) -> Repo {
        let origin = format!("https://example.com/octo/{name}.git");
        make_repo(&self.state.store, &self.tmp, name, &origin, true).await
    }

    /// A repository with no source control, `<tmp>/<name>`, added to the
    /// daemon.
    pub async fn add_plain_repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("no repository folder: {e}"));
        let repo = Repo {
            id: RepoId::new(),
            path: dir,
            source_control: None,
            created_at: Utc::now(),
        };
        self.state
            .store
            .insert_repo(&repo)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e}"));
        repo
    }

    /// A new agent of `repo`: this daemon's newest.
    pub async fn agent_in(&self, repo: RepoId) -> Agent {
        self.state
            .service
            .create_agent(repo)
            .await
            .unwrap_or_else(|e| panic!("the agent was not made: {e}"))
    }

    /// The identity of [`ORIGIN`], as `T3`'s `repository` names it.
    pub fn repo_identity(&self) -> String {
        remote_identity(ORIGIN).unwrap_or_else(|| panic!("the origin names no host"))
    }

    /// Writes ticket `id` again, as the plugin gave it, with `title`.
    pub async fn retitle(&self, id: &str, title: &str) {
        let mut item = tickets(&self.repo_identity())
            .into_iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("no ticket {id}"));
        title.clone_into(&mut item.title);
        self.seed(TICKETS, "ticket", vec![item]).await;
    }

    /// Writes ticket `id` again, as the plugin gave it, with its field `key`
    /// set to `value` (a field an override declares, for instance).
    pub async fn set_ticket_field(&self, id: &str, key: &str, value: Value) {
        let item = tickets(&self.repo_identity())
            .into_iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("no ticket {id}"));
        let mut fields = item.fields.clone();
        fields[key] = value;
        self.seed(TICKETS, "ticket", vec![item.with_fields(fields)])
            .await;
    }

    /// This daemon's overrides of the `tickets` plugin: with `assignee`, the
    /// tickets' `body` field given the role `assignee`, so `{row.assignee}`
    /// names it; without, none.
    pub async fn assignee_override(&self, assignee: bool) {
        let overrides = if assignee {
            json!({"resources": [{"kind": "ticket", "fields": [{"key": "body", "role": "assignee"}]}]})
        } else {
            json!({"resources": []})
        };
        let overrides = serde_json::from_value(overrides)
            .unwrap_or_else(|e| panic!("the overrides do not read: {e}"));
        self.state
            .plugins
            .set_vocabulary("tickets", overrides)
            .await
            .unwrap_or_else(|e| panic!("the overrides were not set: {e}"));
    }

    /// This daemon's overrides of the `tickets` plugin: a new text field
    /// `summary`, which no ticket fills, given the role `body`, while the
    /// tickets' own field keyed `body` keeps no role.
    pub async fn summary_as_body_override(&self) {
        let overrides = json!({"resources": [{"kind": "ticket", "fields": [
            {"key": "summary", "label": "Summary", "type": "text", "role": "body"}
        ]}]});
        let overrides = serde_json::from_value(overrides)
            .unwrap_or_else(|e| panic!("the overrides do not read: {e}"));
        self.state
            .plugins
            .set_vocabulary("tickets", overrides)
            .await
            .unwrap_or_else(|e| panic!("the overrides were not set: {e}"));
    }

    /// The records `target` names for `op`, as the operations part reads them at
    /// this moment.
    pub async fn gather(
        &self,
        op: &PromptOperation,
        target: CallTarget,
        cap: Option<u32>,
    ) -> Result<Gathered, OperationError> {
        let g = Gather {
            store: &self.state.store,
            plugins: &self.state.plugins,
            monitors: self.state.monitors.as_ref(),
            now: Utc::now(),
        };
        gather(&g, op, &target, cap).await
    }

    /// One request with the token; the answer's status and body (`Null` for
    /// none, the text for an answer that is not JSON).
    pub async fn route(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.route_body(
            method,
            path,
            body.map_or_else(Body::empty, |b| Body::from(b.to_string())),
        )
        .await
    }

    /// The same with `body` sent as it is written, JSON or not.
    pub async fn route_text(&self, method: Method, path: &str, body: &str) -> (StatusCode, Value) {
        self.route_body(method, path, Body::from(body.to_owned()))
            .await
    }

    async fn route_body(&self, method: Method, path: &str, body: Body) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap_or_else(|e| panic!("a request did not build: {e}"));
        let resp = router(self.state.clone())
            .oneshot(req)
            .await
            .unwrap_or_else(|e| panic!("the router failed: {e}"));
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .unwrap_or_else(|e| panic!("no body: {e}"))
            .to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let json = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        (status, json)
    }

    /// Every event published since the fixture was made, oldest first.
    pub fn published(&self) -> Vec<Event> {
        self.drained(false)
    }

    /// The same, but failing when the bus dropped events before this
    /// fixture read them (more than its 1024 published between two reads):
    /// for a test that asserts an event was never published.
    pub fn published_all(&self) -> Vec<Event> {
        self.drained(true)
    }

    /// The events read so far and those waiting, a drop by the bus failing
    /// the test when `whole`.
    fn drained(&self, whole: bool) -> Vec<Event> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let mut live = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match live.try_recv() {
                Ok(event) => seen.push(event),
                Err(broadcast::error::TryRecvError::Lagged(n)) => {
                    assert!(
                        !whole,
                        "the event bus dropped {n} events before they were read"
                    );
                }
                Err(_) => break,
            }
        }
        seen.clone()
    }

    /// Writes the big tickets to the store, outside any sync.
    async fn seed_big_tickets(&self, count: usize) {
        self.seed(TICKETS, "ticket", big_tickets(count)).await;
    }

    /// Writes one open case `id` of `desk`, last updated on 2026-11-01, before
    /// every big ticket, outside any sync.
    pub async fn seed_old_case(&self, id: &str) {
        let case = Item::new(id, "Old case")
            .with_fields(json!({ "state": "open" }))
            .with_updated_at(Some(time("2026-11-01T10:00:00Z")));
        self.seed(DESK, "case", vec![case]).await;
    }

    /// Writes one open case `id` of `desk` with no time, outside any sync.
    pub async fn seed_case_without_time(&self, id: &str) {
        let case = Item::new(id, "Case with no time").with_fields(json!({ "state": "open" }));
        self.seed(DESK, "case", vec![case]).await;
    }

    /// Writes `items` to `resource` of the plugin `manifest` declares, as a page
    /// its runtime already validated.
    async fn seed(&self, manifest: &str, resource: &str, items: Vec<Item>) {
        let manifest = Manifest::parse(manifest)
            .unwrap_or_else(|e| panic!("a test manifest does not parse: {e}"));
        self.state
            .store
            .apply_page(
                manifest.id().as_ref(),
                resource,
                "seed",
                &SyncPage::new(items),
                Utc::now(),
                None,
                false,
                &manifest,
            )
            .await
            .unwrap_or_else(|e| panic!("the items were not stored: {e}"));
    }

    /// Turns each plugin on and waits, by looking every 10 ms for up to 10
    /// seconds, until each has had its first good sync.
    async fn synced(&self) {
        for id in ["tickets", "desk"] {
            let (status, body) = self
                .route(Method::POST, &format!("/v1/plugins/{id}/enable"), None)
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        let began = Instant::now();
        while began.elapsed() < WAIT {
            let (_, plugins) = self.route(Method::GET, "/v1/plugins", None).await;
            let all_synced = plugins.as_array().is_some_and(|all| {
                all.len() == 2
                    && all
                        .iter()
                        .all(|p| !p["resources"][0]["last_ok_at"].is_null())
            });
            if all_synced {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the plugins did not sync within {WAIT:?}");
    }
}

fn operation(label: &str, prompt: &str, scope: OperationScope) -> NewPromptOperation {
    NewPromptOperation {
        label: label.into(),
        applies_to: OperationAppliesTo {
            target: OperationTarget::Resource {
                plugin_id: "tickets".into(),
                resource: "ticket".into(),
            },
            scope,
        },
        prompt: prompt.into(),
        outcome: OperationOutcome::Chat,
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
    }
}

/// An operation on one `tickets:ticket`, with outcome `chat`.
pub fn row_op(label: &str, prompt: &str) -> NewPromptOperation {
    operation(label, prompt, OperationScope::Row)
}

/// An operation on the records of a view of `tickets:ticket`, with outcome
/// `chat`.
pub fn dataset_op(label: &str, prompt: &str) -> NewPromptOperation {
    operation(label, prompt, OperationScope::Dataset)
}

/// An operation on the selected records of `tickets:ticket`, with outcome
/// `chat`.
pub fn selection_op(label: &str, prompt: &str) -> NewPromptOperation {
    operation(label, prompt, OperationScope::Selection)
}

/// A person's operation on one of `desk`'s cases, with outcome `chat`.
pub fn desk_row_op() -> NewPromptOperation {
    let mut new = operation("Triage a case", "{row.title}", OperationScope::Row);
    new.applies_to.target = OperationTarget::Resource {
        plugin_id: "desk".into(),
        resource: "case".into(),
    };
    new
}

/// A person's monitor of `kind` over `tickets:ticket`, the open ones: an
/// `each` one of level `warn`, a `count` one alerting at 3.
pub fn ticket_monitor(kind: MonitorKind) -> NewMonitor {
    let each = kind == MonitorKind::Each;
    NewMonitor {
        label: "Open tickets".into(),
        target: MonitorTarget::Resource {
            plugin_id: "tickets".into(),
            resource: "ticket".into(),
        },
        filter: json!({"state": ["open"]}),
        kind,
        level: each.then_some(AlertLevel::Warn),
        warn_at: None,
        alert_at: (!each).then_some(3),
        compare: None,
        hold_secs: None,
        renotify_secs: None,
        message: None,
    }
}

/// An operation on the records of a view over the `ticket` shape, with outcome
/// `chat`.
pub fn shape_dataset_op(label: &str, prompt: &str) -> NewPromptOperation {
    let mut new = operation(label, prompt, OperationScope::Dataset);
    new.applies_to.target = OperationTarget::Shape {
        shape: "ticket".into(),
    };
    new
}

/// An operation on one record of the `ticket` shape, with outcome `chat`.
pub fn shape_row_op(label: &str, prompt: &str) -> NewPromptOperation {
    let mut new = operation(label, prompt, OperationScope::Row);
    new.applies_to.target = OperationTarget::Shape {
        shape: "ticket".into(),
    };
    new
}

/// The dataset operation of [`ops_fixture_with_big_items`]'s tickets.
pub fn big_dataset_op() -> NewPromptOperation {
    dataset_op("Sweep the big tickets", "Read these {count} tickets.")
}

/// Every ticket of [`ops_fixture_with_big_items`], newest first.
pub fn big_view() -> CallTarget {
    CallTarget::View {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
        q: None,
        sort: Some("updated_at:desc".into()),
        filter: None,
        parent: None,
    }
}

/// These `tickets:ticket` records, as a call on a row or a selection names them.
pub fn records_target(ids: &[&str]) -> CallTarget {
    CallTarget::Records {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
        ids: ids.iter().map(|id| (*id).to_owned()).collect(),
    }
}

/// The ids of the records a call was given, in order.
pub fn ids(got: &Gathered) -> Vec<&str> {
    got.records
        .iter()
        .map(|(_, item)| item.id.as_str())
        .collect()
}

/// A call on these `tickets:ticket` records, that starts what it makes.
pub fn records_call(ids: &[&str]) -> OperationCallRequest {
    OperationCallRequest {
        target: records_target(ids),
        repository: None,
        preview: false,
    }
}

/// The same, answered with its preview.
pub fn records_preview(ids: &[&str]) -> OperationCallRequest {
    OperationCallRequest {
        preview: true,
        ..records_call(ids)
    }
}

/// A call on the `ticket` view, with no filter, newest first.
pub fn view_call(preview: bool) -> OperationCallRequest {
    OperationCallRequest {
        target: CallTarget::View {
            plugin_id: "tickets".into(),
            resource: "ticket".into(),
            q: None,
            sort: Some("updated_at:desc".into()),
            filter: None,
            parent: None,
        },
        repository: None,
        preview,
    }
}

/// The first `n` requests `harness` was given, waiting for them by looking
/// every 10 ms for up to 10 seconds.
pub async fn wait_for_requests(harness: &FakeHarness, n: usize) -> Vec<TurnRequest> {
    let began = Instant::now();
    loop {
        let requests = harness.requests();
        if requests.len() >= n {
            return requests;
        }
        assert!(
            began.elapsed() < WAIT,
            "{} of {n} requests within {WAIT:?}",
            requests.len()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// At least `n` calls of monitor `monitor`, none of them `starting`, newest
/// first; looks every 10 ms for up to 10 seconds, then fails saying what it
/// saw.
pub async fn wait_until_settled(fx: &OpsFx, monitor: &str, n: usize) -> Vec<OperationCall> {
    let began = Instant::now();
    loop {
        let calls = fx.calls_of(monitor).await;
        let starting = calls
            .iter()
            .filter(|c| c.state == CallState::Starting)
            .count();
        if calls.len() >= n && starting == 0 {
            return calls;
        }
        assert!(
            began.elapsed() < WAIT,
            "{} calls of the monitor, {starting} of them starting, within {WAIT:?}; wanted {n} \
             settled",
            calls.len()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// At least `n` calls of monitor `monitor` in `state`, newest first: those
/// calls only. Looks every 10 ms for up to 10 seconds, then fails saying
/// what it saw.
pub async fn wait_until_calls(
    fx: &OpsFx,
    monitor: &str,
    n: usize,
    state: CallState,
) -> Vec<OperationCall> {
    let began = Instant::now();
    loop {
        let calls = fx.calls_of(monitor).await;
        let seen: Vec<CallState> = calls.iter().map(|c| c.state).collect();
        let found: Vec<OperationCall> = calls.into_iter().filter(|c| c.state == state).collect();
        if found.len() >= n {
            return found;
        }
        assert!(
            began.elapsed() < WAIT,
            "the calls of the monitor are {seen:?} within {WAIT:?}; wanted {n} {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Waits until `done` says so, looking every 10 ms for up to 10 seconds.
pub async fn wait_until(done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < WAIT, "not done within {WAIT:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Whether the folder `dir` holds nothing.
pub fn dir_is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("the folder cannot be read: {e}"))
        .next()
        .is_none()
}
