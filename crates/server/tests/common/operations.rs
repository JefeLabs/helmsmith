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

use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{Repo, SourceControl};
use smithagents_core::event::Event;
use smithagents_core::hosts::remote_identity;
use smithagents_core::ids::RepoId;
use smithagents_core::prompt_operation::{
    CallTarget, CapSetting, NewPromptOperation, OperationAppliesTo, OperationOutcome,
    OperationScope, OperationTarget, PromptOperation,
};
use smithagents_plugin_host::{CommandFinder, LinkedRuntime, PluginRuntime, StaticSecrets};
use smithagents_plugin_protocol::{
    HostApi, Item, Manifest, Plugin, PluginError, SyncPage, SyncRequest,
};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::limits::SystemClock;
use smithagents_server::monitors::MonitorService;
use smithagents_server::operations::{gather, Gather, Gathered, OperationError, OperationService};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::programs::{ProgramService, ProgramServiceHandle};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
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
    /// The git repository the fixture added, whose `origin` is [`ORIGIN`].
    pub repo: Repo,
    ops: OperationService,
    seen: Mutex<Vec<Event>>,
    _programs: Option<ProgramServiceHandle>,
}

/// The fixture over a program service with no holds kept and none to find.
pub async fn ops_fixture() -> OpsFx {
    build(false, memory().await, None).await
}

/// The same over a store the test opened (one on a file, for a test that
/// writes a row of its own through a second pool).
pub async fn ops_fixture_on(store: Store) -> OpsFx {
    build(false, store, None).await
}

/// The same, but no plugin is on, and the store holds only `count` tickets `B00`,
/// `B01`, … of `tickets`, each with a `body` of 1 MiB, newest last. A plugin's
/// sync never gives a record's fields more than 64 KiB, so these are written to
/// the store as a page the runtime already validated.
pub async fn ops_fixture_with_big_items(count: usize) -> OpsFx {
    build(false, memory().await, Some(count)).await
}

async fn memory() -> Store {
    Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"))
}

/// The same with a program service whose holds are kept: a stand-in `claude`
/// that answers `--version` only (its guard line in its second line, warmed
/// through `smithagents_test_support`), found by a `CommandFinder` of the
/// test's own folder.
pub async fn ops_fixture_with_programs() -> OpsFx {
    build(true, memory().await, None).await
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

/// A git repository at `<tmp>/repo` with one commit and `origin` at
/// [`ORIGIN`], added to `store`.
async fn add_repo(store: &Store, tmp: &TempDir) -> Repo {
    let dir = tmp.path().join("repo");
    crate::common::init_repo(&dir);
    crate::common::git(&dir, &["remote", "add", "origin", ORIGIN]);
    let repo = Repo {
        id: RepoId::new(),
        path: dir,
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("the repository was not added: {e}"));
    repo
}

/// A program service over a stand-in `claude` in `<tmp>/program-bin`, its
/// holds kept in `store`.
async fn program_service(
    store: &Store,
    bus: &EventBus,
    tmp: &TempDir,
) -> (ProgramService, ProgramServiceHandle) {
    let bin = tmp.path().join("program-bin");
    std::fs::create_dir(&bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
    let claude = bin.join("claude");
    smithagents_test_support::shell_script(
        &claude,
        "if [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi",
    );
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("claude is not executable: {e}"));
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
    let service = ProgramService::new(manager)
        .with_holds(store.clone(), Arc::new(SystemClock))
        .await
        .unwrap_or_else(|e| panic!("the holds did not open: {e}"));
    let handle = service.start(bus.clone(), CancellationToken::new());
    (service, handle)
}

/// The manager over the two ticket plugins, neither on yet.
async fn ticket_plugins(store: &Store, bus: &EventBus) -> PluginManager {
    let identity = remote_identity(ORIGIN).unwrap_or_else(|| panic!("the origin names no host"));
    PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![loaded(TICKETS, tickets(&identity)), loaded(DESK, cases())],
        ManagerConfig::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

/// The agent and intent services over `harness`, and the coordinator of the
/// repositories they share.
fn agent_services(
    store: &Store,
    bus: &EventBus,
    deltas: &DeltaHub,
    tasks: &TaskScope,
    paths: &Paths,
    harness: &FakeHarness,
    programs: Option<ProgramService>,
) -> (AgentService, IntentService, RepoCoordinator) {
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: None,
        programs,
        agent_env: None,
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

async fn build(with_programs: bool, store: Store, big: Option<usize>) -> OpsFx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let bus = EventBus::new(1024);
    let events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("the bus did not subscribe: {e:?}"))
        .live;
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no home: {e}"));
    let repo = add_repo(&store, &tmp).await;
    let (programs, handle) = if with_programs {
        let (service, handle) = program_service(&store, &bus, &tmp).await;
        (Some(service), Some(handle))
    } else {
        (None, None)
    };
    let harness = FakeHarness::scripted(vec![]);
    let (service, intents, repo_coord) = agent_services(
        &store,
        &bus,
        &deltas,
        &tasks,
        &paths,
        &harness,
        programs.clone(),
    );
    let plugins = ticket_plugins(&store, &bus).await;
    let secrets = SecretsService::new(
        &paths,
        &[],
        CommandFinder::new(Vec::new()),
        bus.clone(),
        None,
    );
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths,
        tasks.clone(),
    );
    let monitors = MonitorService::new(store.clone(), bus.clone(), Arc::new(plugins.clone()));
    let ops = OperationService::new(
        store.clone(),
        bus.clone(),
        plugins.clone(),
        service.clone(),
        intents.clone(),
        Some(monitors.clone()),
    );
    let state = AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: None,
        programs,
        sign_ins: None,
        monitors: Some(monitors),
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
    };
    match big {
        Some(count) => fx.seed_big_tickets(count).await,
        None => fx.synced().await,
    }
    fx
}

impl OpsFx {
    /// The operation service the fixture built, shared by every call.
    pub fn operations(&self) -> OperationService {
        self.ops.clone()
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
    /// none, the text for a body that is not JSON).
    pub async fn route(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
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
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let mut live = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match live.try_recv() {
                Ok(event) => seen.push(event),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {}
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

/// An operation on the records of a view over the `ticket` shape, with outcome
/// `chat`.
pub fn shape_dataset_op(label: &str, prompt: &str) -> NewPromptOperation {
    let mut new = operation(label, prompt, OperationScope::Dataset);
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
