//! The artifacts' routes through the daemon's router: the list, a file with
//! its safety headers, an upload and each refusal's code and sentence, the
//! caps, the event every added artifact publishes, and an intent's agent's
//! `design.md` filed after its turn. No real program runs here.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use common::sets::SetFx;
use common::state::{app_state, Services};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_protocol::artifacts::ArtifactsQuery;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{GroupId, IntentId};
use helmsmith_protocol::intent::{CreateIntentRequest, IntentState, Phase, SeedInput};
use helmsmith_runtime::api::{router, AppState};
use helmsmith_runtime::artifacts::{
    ArtifactsConfig, ArtifactsService, IntentGroup, IntentGroups, StorageLimits,
};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intent_groups::RuntimeIntentGroups;
use helmsmith_runtime::intents::rows::intents::{repository_users, IntentRows};
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::paths::{Paths, UnitKey};
use helmsmith_runtime::plugins::{ManagerConfig, PluginManager};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::{fixtures, Store, StoreError};
use helmsmith_runtime::tasks::TaskScope;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::watch;
use tower::ServiceExt;

const TOKEN: &str = "test-token-123";

/// How long any wait of these tests lasts at most.
const WAIT: Duration = Duration::from_secs(10);

const MIB: usize = 1024 * 1024;

/// The runtime's groups, counting each ask and holding every ask while held.
struct Held {
    inner: RuntimeIntentGroups,
    calls: AtomicUsize,
    held: watch::Sender<bool>,
}

impl Held {
    fn new(store: &Store) -> Arc<Held> {
        Arc::new(Held {
            inner: RuntimeIntentGroups {
                store: store.clone(),
            },
            calls: AtomicUsize::new(0),
            held: watch::channel(false).0,
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    async fn until_calls(&self, n: usize) {
        tokio::time::timeout(WAIT, async {
            while self.calls() < n {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the group was not asked {n} times; {} times", self.calls()));
    }
}

/// Releases a held stand-in when dropped, so a failing assertion never
/// leaves an ask waiting.
struct Release(Arc<Held>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.held.send_replace(false);
    }
}

#[async_trait]
impl IntentGroups for Held {
    async fn group_of(&self, intent: IntentId) -> Result<IntentGroup, StoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut held = self.held.subscribe();
        let _ = held.wait_for(|h| !*h).await;
        self.inner.group_of(intent).await
    }
}

struct Fx {
    _tmp: TempDir,
    state: AppState,
    store: Store,
    bus: EventBus,
    groups: Arc<Held>,
}

/// The artifacts over the daemon's store, paths, bus and tasks.
async fn open(
    store: &Store,
    paths: &Paths,
    bus: &EventBus,
    tasks: &TaskScope,
    groups: Arc<Held>,
    limits: StorageLimits,
) -> ArtifactsService {
    ArtifactsService::open(ArtifactsConfig {
        store: store.clone(),
        paths: paths.clone(),
        bus: bus.clone(),
        tasks: tasks.clone(),
        intents: groups,
        limits,
        changes: Arc::new(NoReviewer),
    })
    .await
    .unwrap_or_else(|e| panic!("the artifacts: {e}"))
}

/// These tests file no reviewer's findings: never asked.
struct NoReviewer;

#[async_trait::async_trait]
impl helmsmith_runtime::artifacts::ReviewChanges for NoReviewer {
    async fn copies_changed(
        &self,
        _agent: helmsmith_protocol::ids::AgentId,
    ) -> helmsmith_runtime::agents::CopiesChanged {
        helmsmith_runtime::agents::CopiesChanged::Unread
    }

    async fn check_skipped(&self, _agent: helmsmith_protocol::ids::AgentId) {}
}

impl Fx {
    async fn new(limits: StorageLimits) -> Fx {
        Fx::build(Some(limits)).await
    }

    async fn without_service() -> Fx {
        Fx::build(None).await
    }

    async fn build(limits: Option<StorageLimits>) -> Fx {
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
        let bus = EventBus::new(64);
        let deltas = DeltaHub::new();
        let tasks = TaskScope::new();
        let harness = FakeHarness::scripted(vec![]);
        let repo_coord =
            RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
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
            paths.clone(),
            tasks.clone(),
        );
        let groups = Held::new(&store);
        let artifacts = match limits {
            Some(limits) => Some(open(&store, &paths, &bus, &tasks, groups.clone(), limits).await),
            None => None,
        };
        let mut state = app_state(Services {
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
        });
        state.artifacts = artifacts;
        Fx {
            _tmp: tmp,
            state,
            store,
            bus,
            groups,
        }
    }

    /// An intent's row on a repository's row, with its first version, so no
    /// polish pass runs.
    async fn intent(&self) -> IntentId {
        let repo = fixtures::repo(&format!("/repos/shop-web-{}", uuid::Uuid::new_v4()));
        self.store
            .insert_repo(&repo)
            .await
            .unwrap_or_else(|e| panic!("the repository row: {e}"));
        let intent = fixtures::intent(repo.id, "add-flows");
        self.store
            .insert_intent(&intent, &fixtures::version(&intent, 1))
            .await
            .unwrap_or_else(|e| panic!("the intent row: {e}"));
        intent.id
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .unwrap_or_else(|e| panic!("an answer: {e}"));
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response
            .into_body()
            .collect()
            .await
            .unwrap_or_else(|e| panic!("a body: {e}"))
            .to_bytes();
        (status, headers, bytes)
    }

    async fn get(&self, uri: &str) -> (StatusCode, HeaderMap, Bytes) {
        let request = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap_or_else(|e| panic!("a request: {e}"));
        self.send(request).await
    }

    async fn get_json(&self, uri: &str) -> (StatusCode, Value) {
        let (status, _, bytes) = self.get(uri).await;
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Posts `parts`, each a part's name and bytes, as `multipart/form-data`.
    async fn post(&self, parts: &[(&str, &[u8])]) -> (StatusCode, Value) {
        let boundary = "artifacts-test-boundary";
        let mut body = Vec::new();
        for (name, bytes) in parts {
            body.extend(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                    .as_bytes(),
            );
            body.extend(*bytes);
            body.extend(b"\r\n");
        }
        body.extend(format!("--{boundary}--\r\n").as_bytes());
        let request = Request::builder()
            .method(Method::POST)
            .uri("/v1/artifacts")
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap_or_else(|e| panic!("a request: {e}"));
        let (status, _, bytes) = self.send(request).await;
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn listed(&self, intent: IntentId) -> Vec<Value> {
        let (status, body) = self
            .get_json(&format!("/v1/artifacts?intent={intent}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["artifacts"].as_array().cloned().unwrap_or_default()
    }
}

/// A manifest part for `intent`.
fn manifest(kind: &str, files: &[&str], intent: Option<IntentId>) -> Vec<u8> {
    let files: Vec<Value> = files.iter().map(|name| json!({ "name": name })).collect();
    json!({ "kind": kind, "title": "Flow list", "files": files, "intent": intent })
        .to_string()
        .into_bytes()
}

/// A WebM video of `n` bytes.
fn webm(n: usize) -> Vec<u8> {
    let mut video = vec![0x1a, 0x45, 0xdf, 0xa3];
    video.resize(n, 0);
    video
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0123456789abcdef";

fn code(body: &Value) -> &str {
    body["error"].as_str().unwrap_or_default()
}

fn message(body: &Value) -> &str {
    body["message"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn list_needs_exactly_one_of_intent_and_group() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    for uri in [
        "/v1/artifacts".to_owned(),
        format!("/v1/artifacts?intent={intent}&group={}", GroupId::new()),
    ] {
        let (status, body) = fx.get_json(&uri).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert_eq!(code(&body), "invalid");
        assert_eq!(message(&body), "Give one of intent or group.");
    }
    assert!(fx.listed(intent).await.is_empty());
}

#[tokio::test]
async fn a_served_file_carries_the_safety_headers() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let html = b"<html><script>alert(1)</script></html>";
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest(
                    "performance_report",
                    &["report.html", "shot.png"],
                    Some(intent),
                ),
            ),
            ("report.html", html),
            ("shot.png", PNG),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap_or_default().to_owned();
    for (name, bytes, mime) in [
        ("report.html", &html[..], "text/html; charset=utf-8"),
        ("shot.png", PNG, "image/png"),
    ] {
        let (status, headers, served) = fx.get(&format!("/v1/artifacts/{id}/files/{name}")).await;
        assert_eq!(status, StatusCode::OK, "{name}");
        assert_eq!(served.as_ref(), bytes, "{name}");
        let h = |name: header::HeaderName| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        assert_eq!(h(header::CONTENT_TYPE).as_deref(), Some(mime));
        assert_eq!(
            h(header::X_CONTENT_TYPE_OPTIONS).as_deref(),
            Some("nosniff")
        );
        assert_eq!(
            h(header::CONTENT_SECURITY_POLICY).as_deref(),
            Some("sandbox; default-src 'none'")
        );
        assert_eq!(h(header::CACHE_CONTROL).as_deref(), Some("no-store"));
        assert_eq!(
            h(header::CONTENT_LENGTH),
            Some(bytes.len().to_string()),
            "{name}"
        );
        let disposition = h(header::CONTENT_DISPOSITION);
        if name.ends_with(".html") {
            assert_eq!(
                disposition.as_deref(),
                Some("attachment; filename=\"report.html\"")
            );
        } else {
            assert_eq!(disposition, None);
        }
    }
}

#[tokio::test]
async fn a_file_not_listed_is_404_file_not_found_and_a_traversal_name_too() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
            ("design.md", b"# Flow list\n"),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap_or_default().to_owned();
    for name in ["x.md", "manifest.json", "..%2Fmanifest.json", "%2E%2E"] {
        let (status, body) = fx
            .get_json(&format!("/v1/artifacts/{id}/files/{name}"))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
        assert_eq!(code(&body), "file_not_found", "{name}");
    }
    let (status, body) = fx
        .get_json(&format!(
            "/v1/artifacts/{}/files/design.md",
            uuid::Uuid::new_v4()
        ))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "artifact_not_found");
}

#[tokio::test]
async fn post_files_a_walkthrough_and_answers_201() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("walkthrough", &["run.webm", "steps.json"], Some(intent)),
            ),
            ("run.webm", &webm(1000)),
            ("steps.json", br#"{"steps":[]}"#),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let listed = fx.listed(intent).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["kind"], "walkthrough");
    assert_eq!(listed[0]["made_by"]["agent"], Value::Null);
    assert_eq!(listed[0]["made_from"], "route");
    assert_eq!(listed[0]["files"][0]["bytes"], 1000);
}

/// A refused upload: its manifest part, its file parts, and the sentence.
type Refused = (Vec<u8>, Vec<(&'static str, Vec<u8>)>, &'static str);

#[tokio::test]
async fn post_refuses_a_daemon_only_kind_a_bad_name_and_a_mismatched_type_whole() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let cases: [Refused; 6] = [
        (
            manifest("spending", &["spending.json"], Some(intent)),
            vec![("spending.json", b"{}".to_vec())],
            "This kind of artifact is not made here.",
        ),
        (
            manifest("design", &["design.md", "../x.md"], Some(intent)),
            vec![("design.md", b"# Flow".to_vec())],
            "../x.md: not a file name",
        ),
        (
            manifest("visual_comparison", &["shot.png"], Some(intent)),
            vec![("shot.png", b"<html><script>".to_vec())],
            "shot.png: not an image, a video, text or HTML",
        ),
        (
            manifest("design", &["design.md"], Some(intent)),
            vec![
                ("design.md", b"# Flow".to_vec()),
                ("notes.md", b"x".to_vec()),
            ],
            "notes.md: not listed",
        ),
        (
            manifest("design", &["design.md"], Some(intent)),
            vec![
                ("design.md", b"# Flow".to_vec()),
                ("design.md", b"# Flow".to_vec()),
            ],
            "design.md: sent twice",
        ),
        (
            manifest("design", &["design.md", "notes.md"], Some(intent)),
            vec![("design.md", b"# Flow".to_vec())],
            "notes.md: listed but not there",
        ),
    ];
    for (manifest_part, files, sentence) in cases {
        let mut parts: Vec<(&str, &[u8])> = vec![("manifest", &manifest_part)];
        parts.extend(files.iter().map(|(n, b)| (*n, b.as_slice())));
        let (status, body) = fx.post(&parts).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{sentence}: {body}"
        );
        assert_eq!(code(&body), "bad_manifest", "{sentence}");
        assert_eq!(message(&body), sentence);
    }
    // The manifest part must come first.
    let (status, body) = fx
        .post(&[
            ("design.md", b"# Flow"),
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
        ])
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(message(&body), "The manifest part must come first.");
    assert!(fx.listed(intent).await.is_empty());
}

#[tokio::test]
async fn post_past_a_limit_is_413_too_large() {
    let fx = Fx::new(StorageLimits {
        file_bytes: 64,
        ..StorageLimits::default()
    })
    .await;
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
            ("design.md", &[b'a'; 65]),
        ])
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(code(&body), "too_large");
    assert_eq!(message(&body), "design.md: larger than 64 MiB");

    let fx = Fx::new(StorageLimits {
        artifact_bytes: 128,
        ..StorageLimits::default()
    })
    .await;
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
            ("design.md", &vec![b'a'; 2 * MIB]),
        ])
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(code(&body), "too_large");
    assert!(fx.listed(intent).await.is_empty());
}

/// A body past the route's own limit (an artifact's limit and 1 MiB) is
/// refused by that limit, whatever the files would say: the artifact's
/// limit here is high enough for every file.
#[tokio::test]
async fn post_past_the_request_s_body_limit_is_413_by_that_limit() {
    let fx = Fx::new(StorageLimits {
        file_bytes: 16 * MIB as u64,
        artifact_bytes: 4 * MIB as u64,
        ..StorageLimits::default()
    })
    .await;
    let intent = fx.intent().await;
    let notes = vec![b'a'; 3 * MIB];
    let more = vec![b'b'; 3 * MIB];
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest(
                    "design",
                    &["design.md", "notes.md", "more.md"],
                    Some(intent),
                ),
            ),
            ("design.md", b"# Flow"),
            ("notes.md", &notes),
            ("more.md", &more),
        ])
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(code(&body), "too_large");
    assert_eq!(
        message(&body),
        "The request is larger than an artifact may be."
    );
    assert!(fx.listed(intent).await.is_empty());
}

#[tokio::test]
async fn post_past_the_runtime_s_total_is_413() {
    let fx = Fx::new(StorageLimits {
        total_bytes: 200,
        ..StorageLimits::default()
    })
    .await;
    let (first, second) = (fx.intent().await, fx.intent().await);
    let design = [b'a'; 150];
    let (status, body) = fx
        .post(&[
            ("manifest", &manifest("design", &["design.md"], Some(first))),
            ("design.md", &design),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(second)),
            ),
            ("design.md", &design),
        ])
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(code(&body), "too_large");
    assert_eq!(
        message(&body),
        "This runtime's artifacts are at their 32 GiB limit."
    );
}

/// The two posts are held at the owner's lookup and let go together, so
/// whether their commits overlap is left to timing: the service's
/// `two_commits_at_once_never_both_pass` is the deterministic pin of the
/// one transaction. This one shows the route keeps the rule end to end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_posts_at_once_never_both_pass_the_owner_s_room() {
    let fx = Arc::new(
        Fx::new(StorageLimits {
            owner_bytes: 256,
            ..StorageLimits::default()
        })
        .await,
    );
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
            ("design.md", &[b'a'; 100]),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let asked = fx.groups.calls();
    fx.groups.held.send_replace(true);
    let release = Release(Arc::clone(&fx.groups));
    let post = |fx: Arc<Fx>| async move {
        fx.post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
            ("design.md", &[b'b'; 120]),
        ])
        .await
    };
    let first = tokio::spawn(post(Arc::clone(&fx)));
    let second = tokio::spawn(post(Arc::clone(&fx)));
    fx.groups.until_calls(asked + 2).await;
    drop(release);
    let answers = [first.await.unwrap(), second.await.unwrap()];
    let mut statuses: Vec<StatusCode> = answers.iter().map(|(s, _)| *s).collect();
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::CREATED, StatusCode::PAYLOAD_TOO_LARGE],
        "{answers:?}"
    );
}

#[tokio::test]
async fn post_past_the_router_s_1_mib_is_taken_up_to_the_route_s_limit() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("walkthrough", &["run.webm"], Some(intent)),
            ),
            ("run.webm", &webm(2 * MIB)),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn post_for_a_missing_intent_or_with_no_owner_is_422_invalid() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let group_alone = {
        let mut m: Value =
            serde_json::from_slice(&manifest("design", &["design.md"], None)).unwrap();
        m["group"] = json!(GroupId::new());
        m.to_string().into_bytes()
    };
    let other_group = {
        let mut m: Value =
            serde_json::from_slice(&manifest("design", &["design.md"], Some(intent))).unwrap();
        m["group"] = json!(GroupId::new());
        m.to_string().into_bytes()
    };
    for (manifest_part, sentence) in [
        (manifest("design", &["design.md"], None), "Give an intent."),
        (group_alone, "Give an intent."),
        (
            manifest("design", &["design.md"], Some(IntentId::new())),
            "No such intent.",
        ),
        (other_group, "That group is not the intent's."),
    ] {
        let (status, body) = fx
            .post(&[("manifest", &manifest_part), ("design.md", b"# Flow")])
            .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{sentence}: {body}"
        );
        assert_eq!(code(&body), "invalid", "{sentence}");
        assert_eq!(message(&body), sentence);
    }
    assert!(fx.listed(intent).await.is_empty());
}

#[tokio::test]
async fn every_added_artifact_publishes_artifact_added() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let mut live = fx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("a subscription: {e}"))
        .live;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("check_result", &["result.json"], Some(intent)),
            ),
            (
                "result.json",
                br#"{"command":"cargo test","exit":0,"summary":"412 passed"}"#,
            ),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["body"]["data"]["exit"], 0);
    let added = tokio::time::timeout(WAIT, async {
        loop {
            if let Ok(event) = live.recv().await {
                if let EventKind::ArtifactAdded(artifact) = event.kind {
                    return artifact;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no artifact_added came"));
    assert_eq!(
        added.id.to_string(),
        body["id"].as_str().unwrap_or_default()
    );
    assert_eq!(added.body, None);
    assert_eq!(fx.listed(intent).await[0]["body"], Value::Null);
    let (_, one) = fx
        .get_json(&format!(
            "/v1/artifacts/{}",
            body["id"].as_str().unwrap_or_default()
        ))
        .await;
    assert_eq!(one["body"]["type"], "check");
}

#[tokio::test]
async fn a_review_posted_with_findings_md_carries_its_findings() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("review", &["findings.md"], Some(intent)),
            ),
            (
                "findings.md",
                b"- [blocking] src/a.rs:7: unchecked input\n- [minor] a nit\n- [bad] x\n",
            ),
        ])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["body"]["type"], "review");
    let review = &body["body"]["data"];
    assert_eq!(review["findings"].as_array().map(Vec::len), Some(2));
    assert_eq!(review["findings"][0]["severity"], "blocking");
    assert_eq!(review["findings"][0]["path"], "src/a.rs");
    assert_eq!(review["findings"][0]["line"], 7);
    assert_eq!(review["unread_lines"], 1);
    let (_, one) = fx
        .get_json(&format!(
            "/v1/artifacts/{}",
            body["id"].as_str().unwrap_or_default()
        ))
        .await;
    assert_eq!(one["body"], body["body"]);
}

/// A list answers headers only: 40 reviews of 500 long findings each list
/// in a few KiB, and each body comes from the artifact's own route.
#[tokio::test]
async fn a_list_of_large_reviews_stays_far_below_the_answer_cap() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let findings: String = (0..500)
        .map(|i| format!("- [note] src/a.rs:{}: {}\n", i + 1, "x".repeat(990)))
        .collect();
    let mut ids = Vec::new();
    for _ in 0..40 {
        let (status, body) = fx
            .post(&[
                (
                    "manifest",
                    &manifest("review", &["findings.md"], Some(intent)),
                ),
                ("findings.md", findings.as_bytes()),
            ])
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        ids.push(body["id"].as_str().unwrap_or_default().to_owned());
    }
    let (status, _, bytes) = fx.get(&format!("/v1/artifacts?intent={intent}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        bytes.len() < 256 * 1024,
        "the list is {} bytes",
        bytes.len()
    );
    let listed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert_eq!(listed["artifacts"].as_array().map(Vec::len), Some(40));
    assert!(listed["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|a| a["body"].is_null()));
    let (status, one) = fx.get_json(&format!("/v1/artifacts/{}", ids[0])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        one["body"]["data"]["findings"].as_array().map(Vec::len),
        Some(500)
    );
    let (status, missing) = fx
        .get_json(&format!("/v1/artifacts/{}", uuid::Uuid::new_v4()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&missing), "artifact_not_found");
}

#[tokio::test]
async fn without_the_service_the_routes_answer_503() {
    let fx = Fx::without_service().await;
    let intent = fx.intent().await;
    let (status, body) = fx.get_json(&format!("/v1/artifacts?intent={intent}")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code(&body), "artifacts_unavailable");
    let (status, body) = fx
        .get_json(&format!(
            "/v1/artifacts/{}/files/design.md",
            uuid::Uuid::new_v4()
        ))
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code(&body), "artifacts_unavailable");
    let (status, body) = fx
        .post(&[
            (
                "manifest",
                &manifest("design", &["design.md"], Some(intent)),
            ),
            ("design.md", b"# Flow"),
        ])
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code(&body), "artifacts_unavailable");
}

/// An intent on `primary`, its plan reviewed and complete, ready to start.
async fn complete_intent(fx: &SetFx, primary: &helmsmith_protocol::agent::Repo) -> IntentId {
    let made = fx
        .intents
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(primary.id),
            seed: SeedInput::Text("add the flows list".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        })
        .await
        .unwrap_or_else(|e| panic!("the intent was not made: {e:?}"));
    let mut intent = fx
        .store
        .get_intent(made.id)
        .await
        .unwrap_or_else(|e| panic!("the intent could not be read: {e:?}"))
        .unwrap_or_else(|| panic!("no intent"));
    intent.slug = "add-flows".into();
    intent.phase = Phase::Review;
    intent.state = IntentState::Complete;
    fx.store
        .save_intent(&intent)
        .await
        .unwrap_or_else(|e| panic!("the intent was not saved: {e:?}"));
    intent.id
}

#[tokio::test]
async fn an_intent_agent_s_design_md_is_filed_after_its_turn() {
    let fx = SetFx::new().await;
    let tasks = TaskScope::new();
    let groups = Held::new(&fx.store);
    let artifacts = open(
        &fx.store,
        &fx.paths,
        &fx.bus,
        &tasks,
        groups.clone(),
        StorageLimits::default(),
    )
    .await;
    artifacts.follow();
    let mut live = fx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("a subscription: {e}"))
        .live;
    let repo = fx.repo("shop-web").await;
    let id = complete_intent(&fx, &repo).await;
    fx.harness
        .push_turn(helmsmith_runtime::agents::fixtures::a_turn());
    let agent = fx.start(id).await;
    // The brief's turn ends with the folder empty: its filing runs, and
    // files nothing.
    groups.until_calls(1).await;
    // ...and waits until that filing has ended before anything is written.
    tokio::time::timeout(WAIT, async {
        while tasks.active_count() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the brief's filing did not end"));
    let folder = fx
        .paths
        .unit_worktree_dir(&UnitKey::Intent(id))
        .join(".artifacts");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("the folder: {e}"));
    std::fs::write(folder.join("design.md"), "# The flow list\n")
        .unwrap_or_else(|e| panic!("the document: {e}"));
    fx.harness
        .push_turn(helmsmith_runtime::agents::fixtures::a_turn());
    fx.agents
        .send_message(agent.id, "go on".into())
        .await
        .unwrap_or_else(|e| panic!("the message was not sent: {e:?}"));
    let added = tokio::time::timeout(WAIT, async {
        loop {
            if let Ok(event) = live.recv().await {
                if let EventKind::ArtifactAdded(artifact) = event.kind {
                    return artifact;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no artifact_added came after the turn"));
    assert_eq!(added.made_by.agent, Some(agent.id));
    let listed = artifacts
        .list(ArtifactsQuery {
            intent: Some(id),
            group: None,
        })
        .await
        .unwrap_or_else(|e| panic!("the list: {e}"))
        .artifacts;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "The flow list");
    let (_, mut file) = artifacts
        .open_file(listed[0].id, "design.md")
        .await
        .unwrap_or_else(|e| panic!("the file: {e}"));
    let mut text = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut file, &mut text)
        .await
        .unwrap_or_else(|e| panic!("the file's text: {e}"));
    assert_eq!(text, "# The flow list\n");
    // No second artifact comes for the same content.
    let again = tokio::time::timeout(Duration::from_millis(300), async {
        loop {
            if let Ok(event) = live.recv().await {
                if matches!(event.kind, EventKind::ArtifactAdded(_)) {
                    return;
                }
            }
        }
    })
    .await;
    assert!(again.is_err(), "a second artifact_added came");
    tasks.cancel();
}

#[tokio::test]
async fn an_artifact_s_group_is_its_intent_s() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = fx.intent().await;
    let group = GroupId::new();
    let mut row = fx
        .store
        .get_intent(intent)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("no intent"));
    row.group_id = Some(group);
    fx.store
        .save_intent(&row)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let with = |g: GroupId| {
        let mut m: Value =
            serde_json::from_slice(&manifest("design", &["design.md"], Some(intent))).unwrap();
        m["group"] = json!(g);
        m.to_string().into_bytes()
    };
    let (status, body) = fx
        .post(&[("manifest", &with(group)), ("design.md", b"# Flow")])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["group"], json!(group));
    let (status, body) = fx
        .post(&[
            ("manifest", &with(GroupId::new())),
            ("design.md", b"# Flow"),
        ])
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(message(&body), "That group is not the intent's.");
}
