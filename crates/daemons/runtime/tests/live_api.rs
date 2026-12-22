//! The daemon's live socket over real TCP on the loopback, on the real clock:
//! its sources in the catalog, its token, and its figures held against the
//! routes that already serve them.

mod common;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use futures::{SinkExt, StreamExt};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_protocol::agent::{AddSourceControl, AgentProgram, AgentState};
use helmsmith_protocol::intent::{AgentDefaults, IntentState};
use helmsmith_protocol::limits::Limits;
use helmsmith_protocol::live::{
    LiveClientFrame, LiveData, LiveServerFrame, LiveSubscription, LiveWindow, LIVE_PATH,
};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::api::{router, AppState};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intents::rows::intents::{repository_users, IntentRows};
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::limits::{LimitsMonitor, ScriptedProbe, SystemClock};
use helmsmith_runtime::live::own::own_sources;
use helmsmith_runtime::live::{LiveService, Registry};
use helmsmith_runtime::live_inputs::DaemonLiveInputs;
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{ManagerConfig, PluginManager};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::repo_folders;
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::fixtures;
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tower::ServiceExt;

use common::state::{app_state, Services};

const TOKEN: &str = "live-test-token";
/// The most a frame is waited for: an upper bound for a busy machine.
const PATIENCE: Duration = Duration::from_secs(15);

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Fx {
    tmp: TempDir,
    state: AppState,
    addr: SocketAddr,
}

/// A daemon's parts over an empty store in `tmp`, its machine starved.
struct Daemon {
    state: AppState,
    limits: LimitsMonitor,
    probe: ScriptedProbe,
    service: AgentService,
    intents: IntentService,
}

async fn daemon(tmp: &TempDir) -> Daemon {
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("the home folder: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("a store: {e}"));
    let bus = EventBus::new(256);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
    let probe = ScriptedProbe::starved();
    let limits = LimitsMonitor::new(
        store.clone(),
        repo_folders(&store),
        bus.clone(),
        paths.home.clone(),
        Arc::new(probe.clone()),
        Arc::new(SystemClock),
        None,
    );
    let harness = FakeHarness::scripted(vec![]);
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: Some(limits.clone()),
        programs: None,
        agent_env: None,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks: tasks.clone(),
    });
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("a plugin manager: {e}"));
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
    let mut state = app_state(Services {
        service: service.clone(),
        intents: intents.clone(),
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        tasks,
        token: TOKEN,
    });
    state.limits = Some(limits.clone());
    Daemon {
        state,
        limits,
        probe,
        service,
        intents,
    }
}

/// A daemon's state with a CPU hold on (the machine starved, the CPU limit
/// at 80 %), a turn's usage counted, one queued intent and two agents, one
/// idle and one blocked; its live service over the real store and limits,
/// served on the loopback.
async fn seeded() -> Fx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("a folder: {e}"));
    let Daemon {
        state,
        limits,
        probe,
        service,
        intents,
    } = daemon(&tmp).await;
    let store = state.store.clone();
    let bus = state.bus.clone();
    let tasks = state.tasks.clone();
    intents
        .set_agent_defaults(AgentDefaults {
            limits: Limits {
                cpu_max_percent: Some(80),
                ..Limits::default()
            },
            ..AgentDefaults::default()
        })
        .await
        .unwrap_or_else(|e| panic!("the agent defaults: {e}"));
    limits.sample_now().await;

    let repo_dir = tmp.path().join("shop-web");
    std::fs::create_dir_all(&repo_dir).unwrap_or_else(|e| panic!("a repository: {e}"));
    let repo = service
        .add_repo(&repo_dir, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("a repository: {e}"));
    let mut queued = fixtures::intent(repo.id, "show-hometowns");
    queued.state = IntentState::Queued;
    queued.queued_at = Some(queued.created_at);
    queued.last_start_error = None;
    store
        .insert_intent(&queued, &fixtures::version(&queued, 1))
        .await
        .unwrap_or_else(|e| panic!("an intent: {e}"));

    let mut fx = Fx {
        tmp,
        state,
        addr: "127.0.0.1:1".parse().unwrap_or_else(|e| panic!("{e}")),
    };
    let mut made = Vec::new();
    for _ in 0..2 {
        let (status, agent) = fx
            .call(
                Method::POST,
                "/v1/agents",
                Some(json!({"repo_id": repo.id, "isolation": "folder"})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{agent}");
        made.push(agent);
    }
    let second = made[1]["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("an agent's id: {}", made[1]));
    store
        .update_agent_state(second, AgentState::Blocked)
        .await
        .unwrap_or_else(|e| panic!("an agent's state: {e}"));
    let first = made[0]["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("an agent's id: {}", made[0]));
    limits
        .record_turn(
            AgentProgram::ClaudeCode,
            first,
            None,
            &fixtures::usage(1200, 300, 0, 0, None),
        )
        .await
        .unwrap_or_else(|e| panic!("a turn's usage: {e}"));

    let inputs = DaemonLiveInputs {
        store,
        limits: fx.state.limits.clone(),
    };
    fx.state.live = Some(LiveService::new(
        Registry::new(own_sources(Arc::new(inputs), bus, Arc::new(probe))),
        tasks,
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("a port: {e}"));
    fx.addr = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("an address: {e}"));
    let app = router(fx.state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    fx
}

impl Fx {
    /// The answer to a request with the token: its status and its JSON body.
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
            .unwrap_or_else(|e| panic!("a request: {e}"));
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .unwrap_or_else(|e| panic!("an answer: {e}"));
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .unwrap_or_else(|e| panic!("a body: {e}"))
            .to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, body) = self.call(Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    }

    /// The live socket's upgrade, with `authorization` and at `path`.
    async fn open(
        &self,
        path: &str,
        authorization: Option<&str>,
    ) -> Result<Client, tungstenite::Error> {
        let mut request = format!("ws://{}{path}", self.addr)
            .into_client_request()
            .unwrap_or_else(|e| panic!("a request: {e}"));
        if let Some(value) = authorization {
            request.headers_mut().insert(
                header::AUTHORIZATION,
                value.parse().unwrap_or_else(|e| panic!("a header: {e}")),
            );
        }
        tokio_tungstenite::connect_async(request)
            .await
            .map(|(client, _)| client)
    }

    async fn live(&self) -> Client {
        self.open(LIVE_PATH, Some(&format!("Bearer {TOKEN}")))
            .await
            .unwrap_or_else(|e| panic!("the live socket: {e}"))
    }
}

fn subscription(source: &str, fields: &[&str], window: LiveWindow) -> String {
    serde_json::to_string(&LiveClientFrame::Subscribe {
        subs: vec![LiveSubscription {
            sub: 1,
            source: source.into(),
            fields: fields.iter().map(|f| (*f).to_string()).collect(),
            sort: None,
            filter: None,
            window,
        }],
    })
    .unwrap_or_else(|e| panic!("a frame: {e}"))
}

/// The next live frame, within [`PATIENCE`].
async fn next_frame(client: &mut Client) -> LiveServerFrame {
    loop {
        let message = tokio::time::timeout(PATIENCE, client.next())
            .await
            .unwrap_or_else(|_| panic!("no frame within {PATIENCE:?}"))
            .unwrap_or_else(|| panic!("the socket ended"))
            .unwrap_or_else(|e| panic!("the socket failed: {e}"));
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap_or_else(|e| panic!("a frame: {e}"));
        }
    }
}

fn status_of(result: Result<Client, tungstenite::Error>) -> u16 {
    match result {
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(other) => panic!("another error: {other}"),
        Ok(_) => panic!("the upgrade was taken"),
    }
}

#[tokio::test]
async fn the_catalog_lists_the_three_live_sources() {
    let fx = seeded().await;
    let catalog = fx.get("/v1/catalog").await;
    let ids: Vec<&str> = catalog["live_sources"]
        .as_array()
        .unwrap_or_else(|| panic!("no live sources: {catalog}"))
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["own:runtime", "own:agent", "own:activity"]);
}

#[tokio::test]
async fn the_live_socket_needs_the_token_in_its_header() {
    let fx = seeded().await;
    assert!(fx
        .open(LIVE_PATH, Some(&format!("Bearer {TOKEN}")))
        .await
        .is_ok());
    let in_address = format!("{LIVE_PATH}?token={TOKEN}");
    assert_eq!(status_of(fx.open(&in_address, None).await), 401);
    assert_eq!(
        status_of(fx.open(LIVE_PATH, Some("Bearer not-the-token")).await),
        401
    );
}

#[tokio::test]
async fn own_agent_s_fields_are_what_the_agents_route_serves() {
    let fx = seeded().await;
    let mut client = fx.live().await;
    let fields = [
        "name",
        "state",
        "program",
        "isolation",
        "repository",
        "branch",
        "created_at",
    ];
    let text = subscription("own:agent", &fields, LiveWindow::Rows(50));
    client
        .send(Message::Text(text.into()))
        .await
        .unwrap_or_else(|e| panic!("a subscribe: {e}"));
    let LiveServerFrame::Reset(reset) = next_frame(&mut client).await else {
        panic!("no reset");
    };
    let LiveData::Rows(mut rows) = reset.data else {
        panic!("not rows");
    };
    assert_eq!(rows.len(), 2);
    // A row the bus brings is held against the route too.
    let repo = fx.get("/v1/repos").await[0]["id"].clone();
    let (status, third) = fx
        .call(
            Method::POST,
            "/v1/agents",
            Some(json!({"repo_id": repo, "isolation": "folder"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{third}");
    loop {
        if let LiveServerFrame::Batch(batch) = next_frame(&mut client).await {
            if let Some(row) = batch.rows.iter().find(|r| r[0] == third["id"]) {
                rows.push(row.clone());
                break;
            }
        }
    }
    let listed = fx.get("/v1/agents").await;
    let listed: BTreeMap<String, Value> = listed
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {listed}"))
        .iter()
        .map(|a| (a["id"].as_str().unwrap_or_default().to_string(), a.clone()))
        .collect();
    assert_eq!(rows.len(), 3);
    let home = fx.tmp.path().to_string_lossy().into_owned();
    for row in &rows {
        let agent = &listed[row[0].as_str().unwrap_or_default()];
        for (at, key) in [
            (1, "name"),
            (2, "state"),
            (3, "program"),
            (4, "isolation"),
            (6, "branch"),
            (7, "created_at"),
        ] {
            assert_eq!(row[at], agent[key], "{key}");
        }
        let copies: Vec<&Value> = agent["working_copies"]
            .as_array()
            .unwrap_or_else(|| panic!("no working copies: {agent}"))
            .iter()
            .map(|c| &c["name"])
            .collect();
        assert!(copies.contains(&&row[5]), "{} not in {copies:?}", row[5]);
        for value in row {
            if let Some(text) = value.as_str() {
                assert!(
                    !text.starts_with('/') && !text.contains(&home),
                    "a path: {text}"
                );
            }
        }
    }
}

#[tokio::test]
async fn own_runtime_s_figures_are_what_the_routes_serve() {
    let fx = seeded().await;
    let mut client = fx.live().await;
    let fields = [
        "agents_idle",
        "agents_blocked",
        "queued",
        "holds",
        "tokens_day",
        "disk_free",
        "cpu",
        "memory_used",
    ];
    let text = subscription("own:runtime", &fields, LiveWindow::Seconds(60));
    client
        .send(Message::Text(text.into()))
        .await
        .unwrap_or_else(|e| panic!("a subscribe: {e}"));
    let point = loop {
        let values: Option<Vec<Option<f64>>> = match next_frame(&mut client).await {
            LiveServerFrame::Reset(reset) => match reset.data {
                LiveData::Points(points) if !points.t.is_empty() => {
                    Some(points.series.iter().map(|s| s.hi[s.hi.len() - 1]).collect())
                }
                _ => None,
            },
            LiveServerFrame::Batch(batch) => batch
                .points
                .filter(|p| !p.t.is_empty())
                .map(|p| p.series.iter().map(|s| s.hi[s.hi.len() - 1]).collect()),
            LiveServerFrame::State { .. } => None,
        };
        if let Some(values) = values {
            break values;
        }
    };
    let figure = |key: &str| point[fields.iter().position(|f| *f == key).unwrap_or_default()];
    let agents = fx.get("/v1/agents").await;
    let agents = agents.as_array().cloned().unwrap_or_default();
    let count = |state: &str| agents.iter().filter(|a| a["state"] == json!(state)).count() as f64;
    assert_eq!(figure("agents_idle"), Some(count("idle")));
    assert_eq!(figure("agents_idle"), Some(1.0));
    assert_eq!(figure("agents_blocked"), Some(count("blocked")));
    assert_eq!(figure("agents_blocked"), Some(1.0));
    let queued = fx.get("/v1/intents?state=queued").await;
    assert_eq!(figure("queued"), Some(1.0));
    assert_eq!(queued.as_array().map(Vec::len), Some(1), "{queued}");
    let limits = fx.get("/v1/limits").await;
    let holds = limits["holds"].as_array().map_or(0, Vec::len) as f64;
    assert_eq!(figure("holds"), Some(holds));
    // The CPU hold, and for the monitor's first minute the spacing hold
    // a CPU limit keeps.
    assert!(
        limits["holds"]
            .as_array()
            .is_some_and(|holds| holds.iter().any(|h| h["kind"] == json!("cpu"))),
        "{}",
        limits["holds"]
    );
    let tokens = limits["usage"]["day"]["counted_tokens"].as_f64();
    assert_eq!(figure("tokens_day"), tokens);
    assert_ne!(tokens, Some(0.0));
    let home_disk = limits["machine"]["disks"]
        .as_array()
        .and_then(|d| d.iter().find(|d| d["repo_id"].is_null()))
        .and_then(|d| d["available_bytes"].as_f64());
    assert_eq!(figure("disk_free"), home_disk);
    assert!(figure("cpu").is_some());
    assert!(figure("memory_used").is_some());
    assert!(limits["machine"]["cpu_percent"].is_number());
    assert!(limits["machine"]["memory"].is_object());
}
