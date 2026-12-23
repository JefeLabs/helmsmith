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
        Fx::build(true).await
    }

    async fn without_service() -> Fx {
        Fx::build(false).await
    }

    async fn build(with_routines: bool) -> Fx {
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
        let mut state = app_state(services(&store, &bus, &paths).await);
        state.routines = routines;
        Fx {
            _tmp: tmp,
            state,
            store,
            bus,
            web: web.id,
        }
    }

    /// The answer to a request: the status and the body as JSON.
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
            "updated_at": START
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
