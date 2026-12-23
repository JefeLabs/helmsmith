//! The routines' routes through the daemon's router: make, list, change,
//! pause, delete, the history, runs-seen and seen, a schedule's check, each
//! refusal's code and field, a newer build's routine as listed, and every
//! route without the service. No program runs and nothing is fired here.

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{DateTime, Utc};
use common::state::{app_state, Services};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_protocol::agent::{Repo, SourceControl};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RepoId, RoutineId, RoutineRunId};
use helmsmith_runtime::api::{router, AppState};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{ManagerConfig, PluginManager};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::routines::clock::FakeTickClock;
use helmsmith_runtime::routines::run::fakes::{refusal, FakeGate, FakeSolo, SendAnswer};
use helmsmith_runtime::routines::run::RunParts;
use helmsmith_runtime::routines::{RoutineService, RoutinesConfig};
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::{ts, Store};
use helmsmith_runtime::tasks::TaskScope;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

const TOKEN: &str = "test-token-123";
const START: &str = "2027-01-10T12:00:00Z";

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

struct Fx {
    _tmp: TempDir,
    state: AppState,
    store: Store,
    bus: EventBus,
    web: RepoId,
    /// The runs' fake ports, when runs are wired.
    runs: Option<(Arc<FakeGate>, Arc<FakeSolo>)>,
}

/// Every service an `AppState` holds, over `store`, `bus` and `paths`, with
/// a stand-in program that is never run.
async fn services(store: &Store, bus: &EventBus, paths: &Paths) -> Services {
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let harness = FakeHarness::scripted(vec![]);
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
        limits: None,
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
        paths,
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
        paths.clone(),
        tasks.clone(),
    );
    Services {
        service,
        intents,
        feedback,
        bus: bus.clone(),
        deltas,
        store: store.clone(),
        plugins,
        secrets,
        tasks,
        token: TOKEN,
    }
}

impl Fx {
    /// A daemon's state with its routines over a fake clock at `START`, and
    /// the repository shop-web.
    async fn new() -> Fx {
        Fx::build(true, false).await
    }

    async fn without_service() -> Fx {
        Fx::build(false, false).await
    }

    /// [`Fx::new`], its runs wired with the fake gate and the fake Solo runs.
    async fn with_runs() -> Fx {
        Fx::build(true, true).await
    }

    async fn build(with_routines: bool, with_runs: bool) -> Fx {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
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
        let web = Repo {
            id: RepoId::new(),
            path: PathBuf::from("/repos/shop-web"),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: t(START),
        };
        store
            .insert_repo(&web)
            .await
            .unwrap_or_else(|e| panic!("shop-web: {e}"));
        let routines = if with_routines {
            Some(
                RoutineService::open(RoutinesConfig {
                    store: store.clone(),
                    bus: bus.clone(),
                    clock: FakeTickClock::new(t(START)),
                })
                .await
                .unwrap_or_else(|e| panic!("the routines: {e}")),
            )
        } else {
            None
        };
        let runs = match (&routines, with_runs) {
            (Some(service), true) => {
                let (gate, solo) = (FakeGate::new(), FakeSolo::new());
                gate.count_from(store.clone(), Arc::clone(&solo));
                service.set_runs(RunParts {
                    gate: gate.clone(),
                    solo: solo.clone(),
                    work: helmsmith_runtime::routines::run::fakes::FakeWork::new(),
                    tasks: TaskScope::new(),
                });
                Some((gate, solo))
            }
            _ => None,
        };
        let mut state = app_state(services(&store, &bus, &paths).await);
        state.routines = routines;
        Fx {
            _tmp: tmp,
            state,
            store,
            bus,
            web: web.id,
            runs,
        }
    }

    /// The answer to a request: the status and the body as JSON.
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let text = body.map(|v| v.to_string()).unwrap_or_default();
        self.call_text(method, uri, text).await
    }

    /// [`Fx::call`] with a body of any text.
    async fn call_text(&self, method: Method, uri: &str, text: String) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(text))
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

    fn routine(&self, label: &str) -> Value {
        json!({"routine": {
            "label": label, "prompt": "Plan the day",
            "schedule": {"zone": "America/New_York", "times": ["50 8 * * 1-5"]},
            "repository": self.web
        }, "by": "app"})
    }

    fn kinds(&self) -> Vec<String> {
        self.bus
            .subscribe(Some(0))
            .unwrap_or_else(|e| panic!("{e:?}"))
            .backlog
            .into_iter()
            .map(|e| e.kind.type_name().to_owned())
            .collect()
    }

    async fn insert_raw(&self, spec_json: &str) -> RoutineId {
        let id = RoutineId::new();
        sqlx::query(
            "INSERT INTO routines (id, spec_json, enabled, changed_by, created_at, updated_at) \
             VALUES (?, ?, 1, 'api', ?, ?)",
        )
        .bind(id.to_string())
        .bind(spec_json)
        .bind(ts(t(START)))
        .bind(ts(t(START)))
        .execute(self.store.writer())
        .await
        .unwrap_or_else(|e| panic!("a raw row: {e}"));
        id
    }

    async fn insert_run(&self, routine: RoutineId) -> RoutineRunId {
        let id = RoutineRunId::new();
        sqlx::query(
            "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
             state, created_at, updated_at) VALUES (?, ?, 'Triage', 'solo', 'person', 0, \
             'failed', ?, ?)",
        )
        .bind(id.to_string())
        .bind(routine.to_string())
        .bind(ts(t(START)))
        .bind(ts(t(START)))
        .execute(self.store.writer())
        .await
        .unwrap_or_else(|e| panic!("a raw run: {e}"));
        id
    }
}

/// The keys of a refusal's body: exactly `error`, `message` and, where
/// named, `field`.
fn keys(body: &Value) -> Vec<String> {
    let mut keys: Vec<String> = body
        .as_object()
        .unwrap_or_else(|| panic!("not an object: {body}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

#[tokio::test]
async fn make_list_change_pause_delete() {
    let fx = Fx::new().await;
    let (status, made) = fx
        .call(
            Method::POST,
            "/v1/routines",
            Some(fx.routine("Start of day")),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["next_due_at"], "2027-01-11T13:50:00Z");
    assert_eq!(made["changed_outside_app"], false);
    let id = made["id"].as_str().unwrap_or_default().to_owned();

    let (status, listed) = fx.call(Method::GET, "/v1/routines", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["flow_types"], json!(["solo"]));
    assert_eq!(listed["routines"][0], made);

    let (status, changed) = fx
        .call(
            Method::PUT,
            &format!("/v1/routines/{id}"),
            Some(fx.routine("Start of the day")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["spec"]["label"], "Start of the day");

    let (status, paused) = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{id}/enabled"),
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(paused["enabled"], false);
    assert_eq!(paused["next_due_at"], Value::Null);

    let (status, _) = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{id}/seen"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, page) = fx
        .call(
            Method::GET,
            &format!("/v1/routines/{id}/runs?limit=10"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page, json!({"runs": [], "more": false}));
    let (status, _) = fx
        .call(
            Method::POST,
            "/v1/routines/runs-seen",
            Some(json!({"until": START})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, check) = fx
        .call(
            Method::POST,
            "/v1/routines/check-schedule",
            Some(json!({"schedule": {"zone": "UTC", "times": ["0 9 * * *"]}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(check["problem"], Value::Null);
    assert_eq!(
        check["preset"],
        json!({"preset": "daily", "at": {"hour": 9, "minute": 0}})
    );

    let (status, _) = fx
        .call(Method::DELETE, &format!("/v1/routines/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = fx.call(Method::GET, "/v1/routines", None).await;
    assert_eq!(listed["routines"], json!([]));
    let changes = fx
        .kinds()
        .iter()
        .filter(|k| *k == EventKind::RoutinesChanged {}.type_name())
        .count();
    // Made, changed, paused, seen, runs-seen and deleted.
    assert_eq!(changes, 6);
}

#[tokio::test]
async fn the_errors_have_their_codes_and_fields() {
    let fx = Fx::new().await;
    let (status, body) = fx
        .call(Method::POST, "/v1/routines", Some(json!({"label": 1})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_routine");
    assert_eq!(keys(&body), ["error", "message"]);

    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/routines",
            Some(json!({"routine": {"label": "", "prompt": "x"}})),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], "bad_routine");
    assert_eq!(body["field"], "label");
    assert_eq!(keys(&body), ["error", "field", "message"]);

    let mut every_ten = fx.routine("Triage");
    every_ten["routine"]["schedule"]["times"] = json!(["*/10 * * * *"]);
    let (status, body) = fx.call(Method::POST, "/v1/routines", Some(every_ten)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], "bad_schedule");
    assert_eq!(body["field"], "times");
    assert_eq!(keys(&body), ["error", "field", "message"]);

    let (status, body) = fx
        .call(
            Method::PUT,
            &format!("/v1/routines/{}", RoutineId::new()),
            Some(fx.routine("Triage")),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "routine_not_found");
    assert_eq!(keys(&body), ["error", "message"]);

    let newer = fx
        .insert_raw(r#"{"label":"Night","prompt":"x","flow_type":{"type":"armada","ships":3}}"#)
        .await;
    let (status, body) = fx
        .call(
            Method::PUT,
            &format!("/v1/routines/{newer}"),
            Some(fx.routine("Night")),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "routine_newer");
    assert_eq!(
        body["message"],
        "This routine was made by a newer Helmsmith. Update this app to change it."
    );
    assert_eq!(keys(&body), ["error", "message"]);
}

#[tokio::test]
async fn check_schedule_answers_its_problem_in_the_body() {
    let fx = Fx::new().await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/routines/check-schedule",
            Some(json!({"schedule": {"zone": "UTC", "times": ["*/10 * * * *"]}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["problem"]["field"], "times");
    assert_eq!(body["next"], json!([]));
}

#[tokio::test]
async fn without_the_service_every_route_is_503() {
    let fx = Fx::without_service().await;
    let id = RoutineId::new();
    let calls = [
        (Method::GET, "/v1/routines".to_owned(), None),
        (
            Method::POST,
            "/v1/routines".to_owned(),
            Some(fx.routine("Triage")),
        ),
        (
            Method::PUT,
            format!("/v1/routines/{id}"),
            Some(fx.routine("Triage")),
        ),
        (Method::DELETE, format!("/v1/routines/{id}"), None),
        (
            Method::POST,
            format!("/v1/routines/{id}/enabled"),
            Some(json!({"enabled": true})),
        ),
        (
            Method::POST,
            format!("/v1/routines/{id}/seen"),
            Some(json!({})),
        ),
        (Method::GET, format!("/v1/routines/{id}/runs"), None),
        (
            Method::POST,
            "/v1/routines/runs-seen".to_owned(),
            Some(json!({"until": START})),
        ),
        (
            Method::POST,
            "/v1/routines/check-schedule".to_owned(),
            Some(json!({"schedule": {"zone": "UTC", "times": ["0 9 * * *"]}})),
        ),
        (
            Method::POST,
            format!("/v1/routines/{id}/run"),
            Some(json!({"preview": false})),
        ),
        (
            Method::POST,
            "/v1/routines/schedule".to_owned(),
            Some(json!({"starts": [START, "2027-01-11T12:00:00Z"]})),
        ),
        (
            Method::POST,
            "/v1/routines/schedule/days".to_owned(),
            Some(json!({"starts": [START, "2027-01-11T12:00:00Z"]})),
        ),
        (
            Method::POST,
            format!("/v1/routines/{id}/runs/{}/cancel", RoutineRunId::new()),
            Some(json!({})),
        ),
    ];
    for (method, uri, body) in calls {
        let (status, answer) = fx.call(method.clone(), &uri, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
        assert_eq!(answer["error"], "routines_unavailable", "{method} {uri}");
    }
}

#[tokio::test]
async fn a_newer_row_pauses_and_resumes_by_its_own_route() {
    let fx = Fx::new().await;
    let spec_json = r#"{"label":"Night","prompt":"x","flow_type":{"type":"armada","ships":3}}"#;
    let id = fx.insert_raw(spec_json).await;
    for enabled in [false, true] {
        let (status, body) = fx
            .call(
                Method::POST,
                &format!("/v1/routines/{id}/enabled"),
                Some(json!({ "enabled": enabled })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["enabled"], enabled);
        assert_eq!(body["newer"], true);
    }
    let kept: String = sqlx::query_scalar("SELECT spec_json FROM routines WHERE id = ?")
        .bind(id.to_string())
        .fetch_one(fx.store.reader())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(kept, spec_json);
    let (status, _) = fx
        .call(Method::DELETE, &format!("/v1/routines/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_newer_row_is_listed_as_it_is() {
    let fx = Fx::new().await;
    let id = fx
        .insert_raw(r#"{"label":"Night","prompt":"x","flow_type":{"type":"armada","ships":3}}"#)
        .await;
    let (status, listed) = fx.call(Method::GET, "/v1/routines", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        listed["routines"][0],
        json!({
            "id": id,
            "spec": {
                "label": "Night", "prompt": "x", "flow_type": {"type": "unknown"},
                "schedule": null, "repository": null, "more_repositories": [],
                "kind": "task", "program": null, "model": null, "effort": null,
                "role": null, "runs_a_day": "default", "keep_runs": 5
            },
            "enabled": true,
            "newer": true,
            "next_due_at": null,
            "changed_by": "api",
            "changed_outside_app": true,
            "last_run": null,
            "runs_need_you": 0,
            "created_at": START,
            "updated_at": START,
            "preset": null
        })
    );
}

#[tokio::test]
async fn a_page_before_a_stranger_run_is_404() {
    let fx = Fx::new().await;
    let (_, a) = fx
        .call(Method::POST, "/v1/routines", Some(fx.routine("A")))
        .await;
    let (_, b) = fx
        .call(Method::POST, "/v1/routines", Some(fx.routine("B")))
        .await;
    let a: RoutineId = a["id"]
        .as_str()
        .unwrap_or_default()
        .parse()
        .unwrap_or_else(|e| panic!("{e}"));
    let b: RoutineId = b["id"]
        .as_str()
        .unwrap_or_default()
        .parse()
        .unwrap_or_else(|e| panic!("{e}"));
    fx.insert_run(a).await;
    let of_b = fx.insert_run(b).await;
    let (status, body) = fx
        .call(
            Method::GET,
            &format!("/v1/routines/{a}/runs?before={of_b}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "run_not_found");
    let (status, page) = fx
        .call(Method::GET, &format!("/v1/routines/{a}/runs"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["runs"].as_array().map(Vec::len), Some(1));
}

impl Fx {
    fn gate(&self) -> &FakeGate {
        &self.runs.as_ref().unwrap_or_else(|| panic!("runs wired")).0
    }

    fn solo(&self) -> &FakeSolo {
        &self.runs.as_ref().unwrap_or_else(|| panic!("runs wired")).1
    }

    /// Makes a routine through the route; its id.
    async fn made(&self, body: Value) -> RoutineId {
        let (status, made) = self.call(Method::POST, "/v1/routines", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        serde_json::from_value(made["id"].clone()).unwrap_or_else(|e| panic!("an id: {e}"))
    }

    async fn run_now(&self, id: RoutineId, preview: bool) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            &format!("/v1/routines/{id}/run"),
            Some(json!({ "preview": preview })),
        )
        .await
    }

    /// A held run of `routine`, written directly.
    async fn held_run(&self, routine: RoutineId) -> RoutineRunId {
        let id = RoutineRunId::new();
        sqlx::query(
            "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
             state, due_at, reason_code, reason, created_at, updated_at) VALUES (?, ?, \
             'Start of day', 'solo', 'catch_up', 1, 'held', ?, 'catching_up', \
             'a missed run waits its turn to start', ?, ?)",
        )
        .bind(id.to_string())
        .bind(routine.to_string())
        .bind(ts(t(START)))
        .bind(ts(t(START)))
        .bind(ts(t(START)))
        .execute(self.store.writer())
        .await
        .unwrap_or_else(|e| panic!("a held run: {e}"));
        id
    }
}

fn refusal_of(answer: &(StatusCode, Value)) -> (StatusCode, String, Option<String>) {
    (
        answer.0,
        answer.1["error"].as_str().unwrap_or_default().to_owned(),
        answer.1["field"].as_str().map(str::to_owned),
    )
}

#[tokio::test]
async fn run_now_and_cancel_through_http() {
    let fx = Fx::with_runs().await;
    let mut body = fx.routine("Start of day");
    body["routine"]["runs_a_day"] = json!({"limit": 1});
    let id = fx.made(body).await;
    // The preview: set, and no run.
    let (status, answer) = fx.run_now(id, true).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["run"], Value::Null);
    assert_eq!(answer["preview"]["message"], "Plan the day");
    assert_eq!(answer["preview"]["records"], 0);
    // A run: the reverse.
    let (status, answer) = fx.run_now(id, false).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["preview"], Value::Null);
    assert_eq!(answer["run"]["state"], "started");
    assert_eq!(answer["run"]["started_by"], "person");
    let run: RoutineRunId = serde_json::from_value(answer["run"]["id"].clone())
        .unwrap_or_else(|e| panic!("a run id: {e}"));
    // Its own cap of 1.
    let answer = fx.run_now(id, false).await;
    assert_eq!(
        refusal_of(&answer),
        (
            StatusCode::CONFLICT,
            "routine_cap".into(),
            Some("runs_a_day".into())
        )
    );
    assert_eq!(
        answer.1["message"],
        "Start of day has run 1 times today, its cap."
    );
    // A run that works is not waiting to start.
    let answer = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{id}/runs/{run}/cancel"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        refusal_of(&answer),
        (StatusCode::CONFLICT, "run_not_held".into(), None)
    );
    assert_eq!(
        answer.1["message"],
        "Only a run waiting to start can be cancelled."
    );
}

#[tokio::test]
async fn run_now_s_refusals_and_cancel_of_a_held_run_through_http() {
    let fx = Fx::with_runs().await;
    // A held run: Run now is refused, and Cancel ends it.
    let other = fx.made(fx.routine("Nightly deps")).await;
    let held = fx.held_run(other).await;
    let answer = fx.run_now(other, false).await;
    assert_eq!(
        refusal_of(&answer),
        (StatusCode::CONFLICT, "routine_working".into(), None)
    );
    assert_eq!(
        answer.1["message"],
        "A run is waiting to start. Cancel it, or wait."
    );
    let (status, cancelled) = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{other}/runs/{held}/cancel"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(
        (cancelled["state"].clone(), cancelled["reason_code"].clone()),
        (json!("not_run"), json!("cancelled"))
    );
    // The day's 50: no field.
    fx.gate().set(
        &fx.gate().day,
        Some(refusal("automatic_ceiling", "operations' ceiling", true)),
    );
    let answer = fx.run_now(other, false).await;
    assert_eq!(
        refusal_of(&answer),
        (StatusCode::CONFLICT, "routine_cap".into(), None)
    );
    fx.gate().set(&fx.gate().day, None);
    // Its repository gone.
    sqlx::query("DELETE FROM repos")
        .execute(fx.store.writer())
        .await
        .unwrap_or_else(|e| panic!("removes the repository: {e}"));
    let answer = fx.run_now(other, false).await;
    assert_eq!(
        refusal_of(&answer),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "bad_routine".into(),
            Some("repository".into())
        )
    );
    assert_eq!(
        answer.1["message"],
        "This repository is not added to this runtime."
    );
    // No such routine, no such run, a newer routine.
    let answer = fx.run_now(RoutineId::new(), false).await;
    assert_eq!(
        refusal_of(&answer),
        (StatusCode::NOT_FOUND, "routine_not_found".into(), None)
    );
    let answer = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{other}/runs/{}/cancel", RoutineRunId::new()),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        refusal_of(&answer),
        (StatusCode::NOT_FOUND, "run_not_found".into(), None)
    );
    let newer = fx
        .insert_raw(r#"{"label":"Mars","prompt":"x","flow_type":{"type":"armada"}}"#)
        .await;
    let answer = fx.run_now(newer, false).await;
    assert_eq!(
        refusal_of(&answer),
        (StatusCode::CONFLICT, "routine_newer".into(), None)
    );
}

#[tokio::test]
async fn run_now_without_runs_wired_is_503() {
    let fx = Fx::new().await;
    let id = fx.made(fx.routine("Start of day")).await;
    for preview in [true, false] {
        let answer = fx.run_now(id, preview).await;
        assert_eq!(
            refusal_of(&answer),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "routines_unavailable".into(),
                None
            )
        );
    }
    let answer = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{id}/runs/{}/cancel", RoutineRunId::new()),
            Some(json!({})),
        )
        .await;
    assert_eq!(answer.0, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn cancel_a_queued_run_now_through_http() {
    let fx = Fx::with_runs().await;
    *fx.solo().answer.lock().unwrap_or_else(|e| e.into_inner()) = SendAnswer::Queued;
    let id = fx.made(fx.routine("Start of day")).await;
    let (status, answer) = fx.run_now(id, false).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["run"]["state"], "started");
    let run = answer["run"]["id"].as_str().unwrap_or_default().to_owned();
    let (status, cancelled) = fx
        .call(
            Method::POST,
            &format!("/v1/routines/{id}/runs/{run}/cancel"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(
        (cancelled["state"].clone(), cancelled["reason_code"].clone()),
        (json!("not_run"), json!("cancelled"))
    );
}

#[tokio::test]
async fn work_of_an_unknown_routine_is_404() {
    let fx = Fx::new().await;
    let (status, body) = fx
        .call(
            Method::GET,
            &format!("/v1/routines/{}/work", RoutineId::new()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "routine_not_found");
}

/// The empty answer, as the wire has it. That an answer with runs holds no
/// path is `routines_runs.rs`' `a_closed_run_s_committed_worktree_is_work_waiting`.
#[tokio::test]
async fn an_empty_work_answer_reads_as_the_wire_says() {
    let fx = Fx::with_runs().await;
    let (_, made) = fx
        .call(Method::POST, "/v1/routines", Some(fx.routine("A")))
        .await;
    let id = made["id"].as_str().unwrap_or_else(|| panic!("an id"));
    let (status, body) = fx
        .call(Method::GET, &format!("/v1/routines/{id}/work"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({"waiting": [], "unread": [], "looked_at": 0, "more": false})
    );
}

/// The review's M8: the routines' runs not wired is 503, never an empty
/// "nothing waiting".
#[tokio::test]
async fn work_without_runs_wired_is_503() {
    let fx = Fx::new().await;
    let (_, made) = fx
        .call(Method::POST, "/v1/routines", Some(fx.routine("A")))
        .await;
    let id = made["id"].as_str().unwrap_or_else(|| panic!("an id"));
    let (status, body) = fx
        .call(Method::GET, &format!("/v1/routines/{id}/work"), None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "routines_unavailable");
}

// ---------------------------------------------------------------------------
// A range's schedule

/// `days` day starts every 24 hours from `first`, and the end of the last.
fn day_starts(first: DateTime<Utc>, days: i64) -> Vec<String> {
    (0..=days)
        .map(|d| {
            (first + chrono::TimeDelta::days(d)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        })
        .collect()
}

#[tokio::test]
async fn the_schedule_route_reads_a_week() {
    let fx = Fx::new().await;
    let mut mondays = fx.routine("Start of day");
    mondays["routine"]["schedule"]["times"] = json!(["50 8 * * 1"]);
    let (status, made) = fx.call(Method::POST, "/v1/routines", Some(mondays)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id: RoutineId = made["id"]
        .as_str()
        .unwrap_or_default()
        .parse()
        .unwrap_or_else(|e| panic!("{e:?}"));
    let run = fx.insert_run(id).await;
    let starts = day_starts(t("2027-01-10T05:00:00Z"), 7);
    let (status, span) = fx
        .call(
            Method::POST,
            "/v1/routines/schedule",
            Some(json!({"starts": starts})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{span}");
    assert_eq!(span["due"][0]["at"], json!(["2027-01-11T13:50:00Z"]));
    assert_eq!(span["runs"][0]["id"], run.to_string());
    assert_eq!(span["runs"].as_array().map(Vec::len), Some(1));
    assert_eq!(span["days"].as_array().map(Vec::len), Some(7));
}

/// The days' counts of `starts`.
async fn due_by_day(fx: &Fx, starts: Vec<String>) -> Vec<u64> {
    let (status, days) = fx
        .call(
            Method::POST,
            "/v1/routines/schedule/days",
            Some(json!({"starts": starts})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{days}");
    days["days"]
        .as_array()
        .unwrap_or_else(|| panic!("no days: {days}"))
        .iter()
        .map(|d| d["counts"]["due"].as_u64().unwrap_or(u64::MAX))
        .collect()
}

#[tokio::test]
async fn the_days_route_counts_between_the_app_s_starts() {
    use chrono::{Datelike, Weekday};
    let fx = Fx::new().await;
    let mut mondays = fx.routine("Nightly deps");
    mondays["routine"]["schedule"] = json!({"zone": "UTC", "times": ["30 4 * * 1"]});
    let (status, made) = fx.call(Method::POST, "/v1/routines", Some(mondays)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    // The first Monday after the clock, which is where the routine's seam is.
    let mut monday = t(START).date_naive().succ_opt().unwrap_or_default();
    while monday.weekday() != Weekday::Mon {
        monday = monday.succ_opt().unwrap_or_default();
    }
    let midnight = monday.and_hms_opt(0, 0, 0).unwrap_or_default().and_utc();
    let at_five = day_starts(midnight + chrono::TimeDelta::hours(5), 7);
    assert_eq!(due_by_day(&fx, at_five).await, [0, 0, 0, 0, 0, 0, 1]);
    let at_four = day_starts(midnight + chrono::TimeDelta::hours(4), 7);
    assert_eq!(due_by_day(&fx, at_four).await, [1, 0, 0, 0, 0, 0, 0]);
}

#[tokio::test]
async fn the_schedule_routes_refuse_bad_starts() {
    let fx = Fx::new().await;
    let monday = t("2027-01-11T05:00:00Z");
    let week = "the week's times need 2 to 9 day starts";
    let month = "the month's counts need 2 to 43 day starts";
    let order = "day starts go up, at most 26 hours apart";
    let cases = [
        (
            "/v1/routines/schedule",
            json!({"starts": day_starts(monday, 0)}),
            week,
        ),
        (
            "/v1/routines/schedule",
            json!({"starts": day_starts(monday, 9)}),
            week,
        ),
        (
            "/v1/routines/schedule/days",
            json!({"starts": day_starts(monday, 43)}),
            month,
        ),
        (
            "/v1/routines/schedule",
            json!({"starts": ["2027-01-11T05:00:00Z", "2027-01-11T05:00:00Z"]}),
            order,
        ),
        (
            "/v1/routines/schedule/days",
            json!({"starts": ["2027-01-11T05:00:00Z", "2027-01-12T08:00:00Z"]}),
            order,
        ),
    ];
    for (uri, body, sentence) in cases {
        let (status, answer) = fx.call(Method::POST, uri, Some(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri} {body}");
        assert_eq!(answer["error"], "bad_request", "{uri} {body}");
        assert_eq!(answer["message"], sentence, "{uri} {body}");
    }
    let (status, answer) = fx
        .call_text(
            Method::POST,
            "/v1/routines/schedule",
            "not json {".to_owned(),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"], "bad_request");
}
