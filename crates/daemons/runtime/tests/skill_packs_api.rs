//! The skill packs' routes through the daemon's router: the list, a new
//! list, each refusal's code and sentence, the event a change publishes, and
//! what each pack holds, masked with the agents' environment. Git runs only
//! in the test's own repositories, and a pack is fetched only from one of
//! them.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use common::agent_files::FixedEnv;
use common::state::{app_state, Services};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::skill_packs::{AddressRule, SkillPackChoice, SkillPackPin};
use helmsmith_runtime::api::{router, AppState};
use helmsmith_runtime::events::{DeltaHub, EventBus, Subscription};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::git::FETCH_WITHIN;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{ManagerConfig, PluginManager};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::secrets::{AgentEnvSource, SecretsService};
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::skill_packs::{SkillPacksConfig, SkillPacksService, MAX_PACK_BYTES};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

const TOKEN: &str = "test-token-123";

fn choice(pack: &str, address: &str) -> SkillPackChoice {
    SkillPackChoice {
        pin: SkillPackPin {
            pack: pack.to_owned(),
            address: address.to_owned(),
            version: "1.0.0".to_owned(),
            commit: "a".repeat(40),
        },
        on: true,
    }
}

struct Fx {
    _tmp: TempDir,
    state: AppState,
    paths: Paths,
}

impl Fx {
    /// A daemon's state whose skill packs take `rule`'s addresses and offer
    /// `shop-pack` until a list is sent.
    async fn new(rule: AddressRule) -> Fx {
        Self::with_env(rule, None).await
    }

    /// [`Fx::new`], with `env` as the agents' environment.
    async fn with_env(rule: AddressRule, env: Option<Arc<dyn AgentEnvSource>>) -> Fx {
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
            agent_env: env,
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
        let skill_packs = SkillPacksService::open(SkillPacksConfig {
            store: store.clone(),
            paths: paths.clone(),
            bus: bus.clone(),
            tasks: tasks.clone(),
            catalogue: vec![choice(
                "shop-pack",
                "https://git.example/shop/shop-pack.git",
            )],
            rule,
            fetch_within: FETCH_WITHIN,
            max_bytes: MAX_PACK_BYTES,
        })
        .await
        .unwrap_or_else(|e| panic!("the skill packs: {e}"));
        let mut state = app_state(Services {
            service,
            intents,
            feedback,
            bus,
            deltas,
            store,
            plugins,
            secrets,
            tasks,
            token: TOKEN,
        });
        state.skill_packs = Some(skill_packs);
        Fx {
            _tmp: tmp,
            state,
            paths,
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
}

fn list_body(packs: &[SkillPackChoice]) -> Value {
    json!({ "packs": packs })
}

#[tokio::test]
async fn get_answers_the_catalogue_and_put_answers_the_new_list() {
    let fx = Fx::new(AddressRule::AlsoFile).await;
    let (status, body) = fx.call(Method::GET, "/v1/skill-packs", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["packs"][0]["pack"], "shop-pack");
    assert_eq!(body["packs"][0]["state"], "not_asked");
    assert_eq!(body["packs"].as_array().map(Vec::len), Some(1));

    let list = [
        choice("shop-skills", "file:///path/to/shop-skills"),
        choice("shop-pack", "https://git.example/shop/shop-pack.git"),
    ];
    let (status, body) = fx
        .call(Method::PUT, "/v1/skill-packs", Some(list_body(&list)))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let packs: Vec<&str> = body["packs"]
        .as_array()
        .unwrap_or_else(|| panic!("a list: {body}"))
        .iter()
        .filter_map(|p| p["pack"].as_str())
        .collect();
    assert_eq!(packs, ["shop-skills", "shop-pack"]);
    let (_, again) = fx.call(Method::GET, "/v1/skill-packs", None).await;
    assert_eq!(again, body);
}

#[tokio::test]
async fn put_with_a_bad_address_is_422_invalid_and_names_no_path() {
    let fx = Fx::new(AddressRule::AlsoFile).await;
    let address = "https://user@git.example/shop/secret-repo.git";
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/skill-packs",
            Some(list_body(&[choice("shop-pack", address)])),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], "invalid");
    let message = body["message"].as_str().unwrap_or_default();
    assert_eq!(
        message,
        "Use an https:// address with no user name, query or fragment."
    );
    assert!(!body.to_string().contains("secret-repo"));
    let home = fx.paths.home.to_string_lossy().into_owned();
    assert!(!body.to_string().contains(&home));
}

#[tokio::test]
async fn put_publishes_skill_packs_updated() {
    let fx = Fx::new(AddressRule::AlsoFile).await;
    let mut events = fx
        .state
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("a subscription: {e:?}"));
    let (status, _) = fx
        .call(
            Method::PUT,
            "/v1/skill-packs",
            Some(list_body(&[choice(
                "shop-pack",
                "https://git.example/shop/shop-pack.git",
            )])),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let event = events
        .live
        .try_recv()
        .unwrap_or_else(|e| panic!("an event: {e}"));
    assert_eq!(event.kind, EventKind::SkillPacksUpdated {});
}

#[tokio::test]
async fn a_file_address_is_refused_by_the_daemon_s_rule() {
    let fx = Fx::new(AddressRule::HttpsOnly).await;
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/skill-packs",
            Some(list_body(&[choice(
                "shop-pack",
                "file:///path/to/shop-pack",
            )])),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], "invalid");
}

#[tokio::test]
async fn without_the_service_the_routes_answer_503() {
    let mut fx = Fx::new(AddressRule::AlsoFile).await;
    fx.state.skill_packs = None;
    for (method, body) in [(Method::GET, None), (Method::PUT, Some(list_body(&[])))] {
        let (status, answer) = fx.call(method, "/v1/skill-packs", body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(answer["error"], "skill_packs_unavailable");
    }
}

#[tokio::test]
async fn a_body_that_is_not_a_list_is_a_bad_request() {
    let fx = Fx::new(AddressRule::AlsoFile).await;
    let (status, body) = fx
        .call(Method::PUT, "/v1/skill-packs", Some(json!({ "packs": 3 })))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_request");
}

#[tokio::test]
async fn fetch_with_a_pin_not_in_the_list_is_409_not_approved() {
    let fx = Fx::new(AddressRule::AlsoFile).await;
    let body = json!({
        "answer": "fetch",
        "packs": [{
            "pack": "shop-pack",
            "address": "https://git.example/shop/shop-pack.git",
            "commit": "b".repeat(40),
        }],
    });
    let (status, answer) = fx
        .call(Method::POST, "/v1/skill-packs/fetch", Some(body))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(answer["error"], "not_approved");
    assert_eq!(
        answer["message"],
        "The skill packs changed. Look at them again."
    );
}

#[tokio::test]
async fn tags_of_a_refused_address_is_422_invalid() {
    let fx = Fx::new(AddressRule::HttpsOnly).await;
    for address in ["file:///path/to/shop-pack", "https://u@git.example/a"] {
        let (status, answer) = fx
            .call(
                Method::POST,
                "/v1/skill-packs/tags",
                Some(json!({ "address": address })),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{address}");
        assert_eq!(answer["error"], "invalid");
    }
}

/// git for the test's own setup, with none of the runner's configuration.
fn setup_git(cwd: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap_or_else(|e| panic!("git: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// `shop-pack` made in a repository of the test's own with `extra`'s files
/// beside its manifest, put as the list from that repository's `file://`
/// address, then fetched: the repositories' folder, the pin's commit, and
/// the events since the list was put, once the list says Ready.
async fn ready_pack(fx: &Fx, extra: &[(&str, &[u8])]) -> (TempDir, String, Subscription) {
    let repos = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
    let work = repos.path().join("work");
    std::fs::create_dir_all(work.join(".claude-plugin"))
        .unwrap_or_else(|e| panic!("a folder: {e}"));
    std::fs::write(
        work.join(".claude-plugin/plugin.json"),
        r#"{"name":"shop-pack"}"#,
    )
    .unwrap_or_else(|e| panic!("a manifest: {e}"));
    for (file, bytes) in extra {
        let path = work.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("a folder: {e}"));
        }
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("a file: {e}"));
    }
    setup_git(&work, &["init", "-q"]);
    setup_git(&work, &["add", "-A"]);
    setup_git(&work, &["commit", "-q", "-m", "first"]);
    let commit = setup_git(&work, &["rev-parse", "HEAD"]);
    let bare = repos.path().join("shop-pack.git");
    let (work_text, bare_text) = (work.to_string_lossy(), bare.to_string_lossy());
    setup_git(
        repos.path(),
        &["clone", "-q", "--bare", &work_text, &bare_text],
    );
    setup_git(&bare, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let mut pack = choice("shop-pack", &format!("file://{bare_text}"));
    pack.pin.commit = commit.clone();
    let (status, _) = fx
        .call(Method::PUT, "/v1/skill-packs", Some(list_body(&[pack])))
        .await;
    assert_eq!(status, StatusCode::OK);

    let events = fx
        .state
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("a subscription: {e:?}"));
    let body = json!({
        "answer": "fetch",
        "packs": [{ "pack": "shop-pack", "address": format!("file://{bare_text}"), "commit": commit }],
    });
    let (status, answer) = fx
        .call(Method::POST, "/v1/skill-packs/fetch", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["packs"][0]["state"], "fetching");
    let start = std::time::Instant::now();
    loop {
        let (_, list) = fx.call(Method::GET, "/v1/skill-packs", None).await;
        if list["packs"][0]["state"] == "ready" {
            break;
        }
        assert_ne!(list["packs"][0]["state"], "failed", "{list}");
        assert!(start.elapsed() < Duration::from_secs(30), "{list}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (repos, commit, events)
}

#[tokio::test]
async fn a_fetch_publishes_fetching_then_ready() {
    let fx = Fx::new(AddressRule::AlsoFile).await;
    let (_repos, commit, mut events) = ready_pack(&fx, &[]).await;
    let mut updates = 0;
    while let Ok(event) = events.live.try_recv() {
        if event.kind == (EventKind::SkillPacksUpdated {}) {
            updates += 1;
        }
    }
    assert!(updates >= 2, "{updates} updates");
    assert!(fx
        .paths
        .skill_packs_dir()
        .join("shop-pack")
        .join(&commit)
        .is_dir());
}

/// A made-up value of the agents' environment, 64 bytes, whose first four
/// bytes appear in no other test file.
const V: &str = "Pw3$made-up-value-for-the-skill-pack-route-tests-0123456789abcde";

/// `checkout`'s `SKILL.md`: its front matter, with `V` in its description,
/// then `body`.
fn checkout_skill(body: &str) -> Vec<u8> {
    format!("---\nname: checkout\ndescription: Use when taking a payment. {V}\n---\n{body}")
        .into_bytes()
}

#[test]
fn the_value_is_64_bytes() {
    assert_eq!(V.len(), 64);
}

#[tokio::test]
async fn the_catalogue_route_answers_the_list_s_packs() {
    let env: Arc<dyn AgentEnvSource> = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let fx = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let skill = checkout_skill("# Checkout\n");
    let (_repos, commit, _) = ready_pack(&fx, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, body) = fx.call(Method::GET, "/v1/skill-packs/skills", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let pack = &body["packs"][0];
    assert_eq!(pack["pack"], "shop-pack");
    assert_eq!(pack["read"], true);
    assert_eq!(pack["commit"], commit.as_str());
    assert_eq!(pack["skills"][0]["name"], "checkout");
    assert_eq!(
        pack["skills"][0]["description"],
        "Use when taking a payment. [TOKEN]"
    );
    assert!(!body.to_string().contains(&V[..4]), "{body}");
}

#[tokio::test]
async fn a_catalogue_whose_environment_does_not_resolve_answers_no_descriptions() {
    let env: Arc<dyn AgentEnvSource> = FixedEnv::failing();
    let fx = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let skill = checkout_skill("# Checkout\n");
    let (_repos, _, _) = ready_pack(&fx, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, body) = fx.call(Method::GET, "/v1/skill-packs/skills", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let checkout = &body["packs"][0]["skills"][0];
    assert_eq!(checkout["name"], "checkout");
    assert!(checkout["description"].is_null(), "{body}");
    assert!(!body.to_string().contains(&V[..4]), "{body}");
    assert!(!body.to_string().contains("payment"), "{body}");
}

#[tokio::test]
async fn without_the_service_the_catalogue_is_503() {
    let mut fx = Fx::new(AddressRule::AlsoFile).await;
    fx.state.skill_packs = None;
    let (status, answer) = fx.call(Method::GET, "/v1/skill-packs/skills", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(answer["error"], "skill_packs_unavailable");
}

/// `GET` of `checkout`'s text in `shop-pack`.
const CHECKOUT_TEXT: &str = "/v1/skill-packs/skill-text?pack=shop-pack&skill=checkout";

#[tokio::test]
async fn a_skill_s_text_is_answered_masked() {
    let env: Arc<dyn AgentEnvSource> = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let fx = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let skill = checkout_skill(&format!("# Checkout\n\nkey = {V}\n"));
    let (_repos, _, _) = ready_pack(&fx, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, body) = fx.call(Method::GET, CHECKOUT_TEXT, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["kind"], "text");
    assert_eq!(body["truncated"], false);
    let text = body["text"].as_str().unwrap_or_default();
    assert!(text.ends_with("# Checkout\n\nkey = [TOKEN]\n"), "{text}");
    assert!(!text.contains(&V[..4]), "{text}");
}

#[tokio::test]
async fn a_long_skill_s_text_is_cut_and_says_so() {
    let env: Arc<dyn AgentEnvSource> = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let fx = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let skill = checkout_skill(&"line of a long skill\n".repeat(15_000));
    let (_repos, _, _) = ready_pack(&fx, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, body) = fx.call(Method::GET, CHECKOUT_TEXT, None).await;
    assert_eq!(status, StatusCode::OK, "{body:.200}");
    assert_eq!(body["truncated"], true);
    let len = body["text"].as_str().map(str::len).unwrap_or_default();
    assert!((200 * 1024..=256 * 1024).contains(&len), "{len}");
}

#[tokio::test]
async fn an_unknown_skill_is_404_skill_not_found_and_a_missing_key_400() {
    let env: Arc<dyn AgentEnvSource> = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let fx = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let skill = checkout_skill("# Checkout\n");
    let (_repos, _, _) = ready_pack(&fx, &[("skills/checkout/SKILL.md", &skill)]).await;
    for uri in [
        "/v1/skill-packs/skill-text?pack=shop-pack&skill=refunds",
        "/v1/skill-packs/skill-text?pack=other&skill=checkout",
        "/v1/skill-packs/skill-text?pack=..&skill=checkout",
        "/v1/skill-packs/skill-text?pack=shop-pack&skill=..%2Fcheckout",
    ] {
        let (status, body) = fx.call(Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(body["error"], "skill_not_found", "{uri}");
    }
    let long = format!(
        "/v1/skill-packs/skill-text?pack=shop-pack&skill={}",
        "a".repeat(5 * 1024)
    );
    for uri in [
        "/v1/skill-packs/skill-text?pack=shop-pack",
        "/v1/skill-packs/skill-text?skill=checkout",
        "/v1/skill-packs/skill-text?pack=shop-pack&skill=checkout&skill=checkout",
        long.as_str(),
    ] {
        let (status, body) = fx.call(Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri:.80}");
        assert_eq!(body["error"], "bad_request", "{uri:.80}");
    }
}

#[tokio::test]
async fn a_skill_s_text_is_refused_when_the_environment_does_not_resolve() {
    let env: Arc<dyn AgentEnvSource> = FixedEnv::failing();
    let fx = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let skill = checkout_skill(&format!("# Checkout\n\nkey = {V}\n"));
    let (_repos, _, _) = ready_pack(&fx, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, body) = fx.call(Method::GET, CHECKOUT_TEXT, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "agent_env_unresolved");
    let answered = body.to_string();
    for line in ["# Checkout", "key = ", &V[..4], "payment"] {
        assert!(!answered.contains(line), "{line}: {answered}");
    }
}

/// A made-up line of a skill's text, for the log test alone.
const LOG_MARK: &str = "Lq5 a line of the skill text that no log line may hold";

#[tokio::test]
async fn the_skill_routes_log_no_text_name_or_path() {
    let logs = common::logs::logs();
    let refusing: Arc<dyn AgentEnvSource> = FixedEnv::failing_with(
        "the agent's environment could not be put together: shop-pack checkout (made up).",
    );
    let refused = Fx::with_env(AddressRule::AlsoFile, Some(refusing)).await;
    let skill = checkout_skill(&format!("# Checkout\n\n{LOG_MARK}\n"));
    let (refused_repos, _, _) = ready_pack(&refused, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, _) = refused
        .call(Method::GET, "/v1/skill-packs/skills", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = refused.call(Method::GET, CHECKOUT_TEXT, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let env: Arc<dyn AgentEnvSource> = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let read = Fx::with_env(AddressRule::AlsoFile, Some(env)).await;
    let (read_repos, _, _) = ready_pack(&read, &[("skills/checkout/SKILL.md", &skill)]).await;
    let (status, body) = read.call(Method::GET, CHECKOUT_TEXT, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.to_string().contains(LOG_MARK));

    assert!(
        !logs
            .lines_with(&["skill catalogue read", "packs=1"])
            .is_empty(),
        "the catalogue's read was not logged"
    );
    assert!(
        !logs
            .lines_with(&["skill text refused", "agent_env_unresolved"])
            .is_empty(),
        "the refused read was not logged with its code"
    );
    let paths = [
        refused.paths.home.to_string_lossy().into_owned(),
        read.paths.home.to_string_lossy().into_owned(),
        refused_repos.path().to_string_lossy().into_owned(),
        read_repos.path().to_string_lossy().into_owned(),
    ];
    for held in [LOG_MARK, "shop-pack", "checkout", "made up"]
        .into_iter()
        .chain(paths.iter().map(String::as_str))
    {
        assert!(
            logs.lines_with(&[held]).is_empty(),
            "a line of the log holds {held}"
        );
    }
}
