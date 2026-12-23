//! Intents for coordinated work: the design and plan kinds, whose result is one document
//! filed from a worktree agent on this computer with no sandbox. Git runs only in the test's
//! own repositories, through `common::sets::daemon_git` (`SetFx::new`).

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flows.rs"]
mod flows_support;

use axum::http::Method;
use flow_runs::*;
use flows_support::{call, isolate_git_config, Must};
use helmsmith_kernel::store::AGENT_DEFAULTS_KEY;
use helmsmith_protocol::agent::{AddSourceControl, Isolation, Repo};
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::{CreateIntentRequest, IntentKind, IntentState, Phase, SeedInput};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::intents::IntentError;
use serde_json::{json, Value};

use common::scratch_git;
use common::sets::{daemon_git, SetFx};
use helmsmith_runtime::paths::UnitKey;

/// D4's sentence: where a document intent's start is refused.
const DOCUMENT_PLACE: &str = "This intent's result is a document, which is kept only from a worktree on this computer with no sandbox. Choose a repository with source control, or run this runtime's agents with no sandbox.";

/// An intent of `kind` on `repo`, made as a person makes one, then moved to `state` (phase
/// `Review`) as polish and review would, with the slug `write-the-<kind>`.
async fn intent_of(fx: &SetFx, repo: &Repo, kind: IntentKind, state: IntentState) -> IntentId {
    let made = fx
        .intents
        .create(CreateIntentRequest {
            kind: Some(kind),
            repo_id: Some(repo.id),
            seed: SeedInput::Text("design the applicants' page".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        })
        .await
        .unwrap_or_else(|e| panic!("the intent was not made: {e:?}"));
    let mut intent = fx
        .store
        .get_intent(made.id)
        .await
        .must()
        .unwrap_or_else(|| panic!("no intent"));
    intent.slug = format!("write-the-{}", kind.wire_name());
    intent.phase = Phase::Review;
    intent.state = state;
    if state == IntentState::Queued {
        intent.queued_at = Some(chrono::Utc::now());
    }
    fx.store.save_intent(&intent).await.must();
    intent.id
}

/// The runtime's agent defaults changed by `change`, written as the setting is stored.
async fn defaults(fx: &SetFx, change: impl FnOnce(&mut helmsmith_protocol::intent::AgentDefaults)) {
    let mut defaults = fx.store.agent_defaults().await.must();
    change(&mut defaults);
    fx.store
        .set_setting(AGENT_DEFAULTS_KEY, &defaults)
        .await
        .must();
}

/// `id`'s start is refused with D4's sentence; the intent stays `Queued` with that sentence
/// as its start error, and no agent is made.
async fn refused_for_its_place(fx: &SetFx, id: IntentId) {
    let Err(err) = fx.intents.start(id).await else {
        panic!("the intent started");
    };
    assert!(matches!(err, IntentError::DocumentPlace), "{err:?}");
    let (status, code) = err.status_and_code();
    assert_eq!((status.as_u16(), code), (409, "document_place"));
    assert_eq!(err.to_string(), DOCUMENT_PLACE);
    let now = fx.intents.get(id).await.must();
    assert_eq!(now.state, IntentState::Queued);
    assert_eq!(now.last_start_error.as_deref(), Some(DOCUMENT_PLACE));
    assert!(fx.store.list_agents(true).await.must().is_empty());
}

#[tokio::test]
async fn a_design_intent_under_a_container_default_is_refused() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    defaults(&fx, |d| d.isolation.default = Isolation::Container).await;
    let id = intent_of(&fx, &web, IntentKind::Design, IntentState::Queued).await;

    refused_for_its_place(&fx, id).await;

    // Nothing was made: no unit folder, no branch.
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert!(!scratch_git(&web.path, &["branch", "--list"]).contains("intent/"));
}

#[tokio::test]
async fn a_design_intent_with_no_isolation_default_starts_as_a_worktree_agent() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let id = intent_of(&fx, &web, IntentKind::Design, IntentState::Complete).await;

    let agent = fx.start(id).await;

    assert_eq!(agent.isolation, Isolation::Worktree);
    assert!(agent.has_set);
    assert_eq!(agent.sandbox, None);
}

#[tokio::test]
async fn a_design_intent_under_a_sandbox_default_is_refused_with_its_sentence() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    defaults(&fx, |d| {
        d.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
    })
    .await;
    let id = intent_of(&fx, &web, IntentKind::Design, IntentState::Queued).await;

    refused_for_its_place(&fx, id).await;
}

#[tokio::test]
async fn a_design_intent_on_a_plain_repository_is_refused() {
    let fx = SetFx::new().await;
    let folder = fx.plain("shop-docs").await;
    for kind in [IntentKind::Design, IntentKind::Plan] {
        let id = intent_of(&fx, &folder, kind, IntentState::Queued).await;

        refused_for_its_place(&fx, id).await;
    }
}

#[tokio::test]
async fn a_design_intent_cannot_be_sent_with_a_flow() {
    isolate_git_config();
    daemon_git();
    let s = StartWorld::new().await;
    let intent = s.complete_intent(&[]).await;
    let mut row = s.fx.store.get_intent(intent).await.must().must();
    row.content.kind = IntentKind::Design;
    s.fx.store.save_intent(&row).await.must();
    s.keep_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;

    let refused = s.runs.start(intent, s.request("demo")).await.unwrap_err();

    assert_eq!(refused.code(), "flow_document_kind");
    assert_eq!(refused.status().as_u16(), 409);
    assert_eq!(
        refused.to_string(),
        "A design or a plan is written by one agent: send it without a flow."
    );
    let after = s.fx.intents.get(intent).await.must();
    assert_eq!(
        (after.state, after.flow_run_id),
        (IntentState::Complete, None)
    );
    assert!(s.fx.store.list_agents(true).await.must().is_empty());
}

// ---- References ----

/// A Reference to `path` of `repo`, of kind design, as the wire has it.
fn reference_to(repo: &Repo, path: &str) -> Value {
    json!({"kind": "design", "at": {"repo": {"repo_id": repo.id, "path": path}}})
}

/// The world of the References' route tests: the flows' world with its router.
async fn routed() -> (StartWorld, axum::Router) {
    isolate_git_config();
    daemon_git();
    let s = StartWorld::new().await;
    let app = app_with_runs(&s).await;
    (s, app)
}

/// `POST /v1/intents` on shop-web with `references`.
async fn post_intent(s: &StartWorld, app: &axum::Router, references: Value) -> (u16, Value) {
    call(
        app,
        Method::POST,
        "/v1/intents",
        Some(json!({"repo_id": s.web.id, "seed": {"text": "write the page"}, "references": references})),
    )
    .await
}

/// Intent `id` moved to `Complete` (phase `Review`), as polish and review would.
async fn completed(s: &StartWorld, id: IntentId) {
    let mut row = s.fx.store.get_intent(id).await.must().must();
    row.phase = Phase::Review;
    row.state = IntentState::Complete;
    s.fx.store.save_intent(&row).await.must();
}

/// The intents the store holds.
async fn stored(s: &StartWorld) -> usize {
    s.fx.store
        .list_intents(helmsmith_protocol::intent::IntentFilter::default())
        .await
        .must()
        .len()
}

/// `body` is a 400 `invalid` refusal naming Reference `n` and `why`, and never `never`.
fn refused(status: u16, body: &Value, n: usize, why: &str, never: &str) {
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("invalid")),
        "{body}"
    );
    let message = body["message"].as_str().unwrap_or_default();
    assert_eq!(message, format!("Reference {n}: {why}"), "{body}");
    assert!(!message.contains(never), "{body}");
}

#[tokio::test]
async fn create_and_patch_keep_references() {
    let (s, app) = routed().await;
    let two = json!([
        reference_to(&s.web, "docs/design.md"),
        {"kind": "plan_task", "at": {"repo": {"repo_id": s.api.id, "path": "docs/plan.md",
          "commit": "a1".repeat(20)}}, "anchor": "Task 3", "label": "The plan"}
    ]);
    let (status, made) = post_intent(&s, &app, two.clone()).await;
    assert_eq!(status, 201, "{made}");
    let id = made["id"].as_str().must().to_owned();
    let (status, got) = call(&app, Method::GET, &format!("/v1/intents/{id}"), None).await;
    assert_eq!(status, 200);
    assert_eq!(got["references"], two);

    let id: IntentId = serde_json::from_value(json!(id)).must();
    completed(&s, id).await;
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/intents/{id}"),
        Some(json!({"references": []})),
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    assert!(
        patched.get("references").is_none(),
        "none is sent as absent: {patched}"
    );
    assert!(s.fx.intents.get(id).await.must().references.is_empty());

    let mut row = s.fx.store.get_intent(id).await.must().must();
    row.state = IntentState::Sent;
    s.fx.store.save_intent(&row).await.must();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/intents/{id}"),
        Some(json!({"references": two})),
    )
    .await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn a_reference_to_another_runtime_s_repository_is_refused() {
    let (s, app) = routed().await;
    let elsewhere = json!([{"kind": "doc", "at": {"repo": {
        "repo_id": helmsmith_protocol::ids::RepoId::new(), "path": "docs/x.md"}}}]);
    let (status, body) = post_intent(&s, &app, elsewhere).await;
    refused(
        status,
        &body,
        1,
        "no such repository on this runtime.",
        "docs/x.md",
    );
    assert_eq!(stored(&s).await, 0);
}

#[tokio::test]
async fn a_secret_file_or_git_s_own_file_is_refused_at_create() {
    let (s, app) = routed().await;
    let (status, body) = post_intent(&s, &app, json!([reference_to(&s.web, "config/.env")])).await;
    refused(
        status,
        &body,
        1,
        "a secret file cannot be referenced.",
        ".env",
    );
    assert_eq!(stored(&s).await, 0);

    let (status, made) = post_intent(&s, &app, json!([])).await;
    assert_eq!(status, 201, "{made}");
    let id: IntentId = serde_json::from_value(made["id"].clone()).must();
    completed(&s, id).await;
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/intents/{id}"),
        Some(json!({"references": [reference_to(&s.web, "docs/a.md"), reference_to(&s.web, ".git/config")]})),
    )
    .await;
    refused(
        status,
        &body,
        2,
        "git's own files cannot be referenced.",
        "config",
    );
    assert!(s.fx.intents.get(id).await.must().references.is_empty());

    // A plain folder that is the daemon's user's home: its keys are refused.
    let home = s.fx.tmp.path().join("home-of-the-user");
    std::fs::create_dir_all(home.join(".ssh")).must();
    let folder =
        s.fx.agents
            .add_repo(&home, AddSourceControl::None)
            .await
            .must();
    s.fx.intents.set_user_home(Some(home.clone()));
    let (status, body) = post_intent(&s, &app, json!([reference_to(&folder, ".ssh/config")])).await;
    refused(
        status,
        &body,
        1,
        "a secret file cannot be referenced.",
        ".ssh",
    );
    let (status, body) = post_intent(
        &s,
        &app,
        json!([
            reference_to(&folder, "notes/todo.md"),
            reference_to(&folder, ".aws/credentials")
        ]),
    )
    .await;
    refused(
        status,
        &body,
        2,
        "a secret file cannot be referenced.",
        ".aws",
    );
    assert_eq!(stored(&s).await, 1);
    // Another folder of the home is taken.
    let (status, body) =
        post_intent(&s, &app, json!([reference_to(&folder, "notes/todo.md")])).await;
    assert_eq!(status, 201, "{body}");
}

#[tokio::test]
async fn an_old_row_reads_with_no_references() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let old = intent_of(&fx, &web, IntentKind::Bug, IntentState::Complete).await;
    let bad = intent_of(&fx, &web, IntentKind::Task, IntentState::Complete).await;
    sqlx::query("UPDATE intents SET references_json = 'not json', skills_json = '{}' WHERE id = ?")
        .bind(bad.to_string())
        .execute(fx.store.writer())
        .await
        .must();
    for id in [old, bad] {
        let read = fx.intents.get(id).await.must();
        assert!(read.references.is_empty(), "{id}");
        assert!(read.skills.is_empty(), "{id}");
        assert_eq!((read.group_id, read.role), (None, None));
    }
}
