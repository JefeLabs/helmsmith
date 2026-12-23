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
use helmsmith_protocol::ids::GroupId;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::{CreateIntentRequest, IntentKind, IntentState, Phase, SeedInput};
use helmsmith_protocol::references::{Reference, ReferenceAt, ReferenceKind};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_protocol::skill_packs::RoleName;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::intents::{CreateExtras, IntentError, NewCompleteIntent};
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
    intent.slug = format!(
        "write-the-{}-{}",
        kind.wire_name(),
        &made.id.0.simple().to_string()[..6]
    );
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

// ---- roles and skills ----

/// A role's id that passes.
fn role(word: &str) -> RoleName {
    RoleName::new(word).unwrap_or_else(|| panic!("{word}"))
}

/// An intent of `kind` on `repo` made with `extras`, then moved to `state` as polish and
/// review would.
async fn made_with(
    fx: &SetFx,
    repo: &Repo,
    kind: IntentKind,
    extras: CreateExtras,
    state: IntentState,
) -> Result<IntentId, IntentError> {
    let made = fx
        .intents
        .create_with(
            CreateIntentRequest {
                kind: Some(kind),
                repo_id: Some(repo.id),
                seed: SeedInput::Text("review the login change".into()),
                more_repo_ids: Vec::new(),
                references: vec![],
            },
            extras,
        )
        .await?;
    let mut intent = fx.store.get_intent(made.id).await.must().must();
    intent.phase = Phase::Review;
    intent.state = state;
    if state == IntentState::Queued {
        intent.queued_at = Some(chrono::Utc::now());
    }
    fx.store.save_intent(&intent).await.must();
    Ok(made.id)
}

#[tokio::test]
async fn an_intent_s_role_reaches_its_agent_and_its_brief() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let extras = CreateExtras {
        role: Some(role("reviewer")),
        ..CreateExtras::default()
    };
    let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
        .await
        .must();
    assert_eq!(fx.intents.get(id).await.must().role, Some(role("reviewer")));

    let agent = fx.start(id).await;

    assert_eq!(agent.role, Some(role("reviewer")));
    let first = fx.first_request().await;
    assert!(
        first.prompt.contains("## Role and skills"),
        "{}",
        first.prompt
    );
    assert!(
        first.prompt.contains("You are this intent's reviewer."),
        "{}",
        first.prompt
    );
    assert!(
        first.prompt.contains("../.artifacts/findings.md"),
        "{}",
        first.prompt
    );
    let append = first.system_prompt_append.unwrap_or_default();
    assert!(append.contains("change nothing"), "{append}");
}

#[tokio::test]
async fn a_reviewer_under_a_sandbox_default_is_refused() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    defaults(&fx, |d| {
        d.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
    })
    .await;
    for word in ["reviewer", "checker"] {
        let extras = CreateExtras {
            role: Some(role(word)),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Queued)
            .await
            .must();
        refused_for_its_place(&fx, id).await;
        // Its slug is taken by the next; move this one out of the way.
        let mut row = fx.store.get_intent(id).await.must().must();
        row.slug = format!("done-{word}");
        fx.store.save_intent(&row).await.must();
    }
}

#[tokio::test]
async fn an_intent_cannot_be_the_chief_of_staff_s() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let extras = CreateExtras {
        role: Some(role("chief_of_staff")),
        ..CreateExtras::default()
    };
    let Err(err) = made_with(&fx, &web, IntentKind::Task, extras, IntentState::Complete).await
    else {
        panic!("made");
    };
    assert!(
        matches!(&err, IntentError::Invalid(m) if m == "An intent cannot be the chief of staff's."),
        "{err:?}"
    );
    let extras = CreateExtras {
        skills: vec!["not a skill".into()],
        ..CreateExtras::default()
    };
    let Err(err) = made_with(&fx, &web, IntentKind::Task, extras, IntentState::Complete).await
    else {
        panic!("made");
    };
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert!(fx
        .store
        .list_intents(helmsmith_protocol::intent::IntentFilter::default())
        .await
        .must()
        .is_empty());
}

#[tokio::test]
async fn an_agent_with_no_role_reads_none() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let id = intent_of(&fx, &web, IntentKind::Bug, IntentState::Complete).await;
    let agent = fx.start(id).await;
    assert_eq!(agent.role, None);
    // A stored word that is not a role's id reads as none.
    sqlx::query("UPDATE agents SET role = 'Not A Role' WHERE id = ?")
        .bind(agent.id.to_string())
        .execute(fx.store.writer())
        .await
        .must();
    let read = fx.store.get_agent(agent.id).await.must().must();
    assert_eq!(read.role, None);
}

/// A Complete intent on `repo`, as plans 4 and 5 make one.
fn complete_intent_on(repo: &Repo, references: Vec<Reference>) -> NewCompleteIntent {
    NewCompleteIntent {
        repo_id: repo.id,
        more_repo_ids: vec![],
        title: "Check the login design".into(),
        kind: IntentKind::Design,
        behavior: "The login page has no design.".into(),
        criteria: vec![
            "The design names each state".into(),
            "It names the errors".into(),
        ],
        references,
        role: Some(role("checker")),
        skills: vec!["shop-pack:brainstorming".into()],
        group_id: Some(GroupId::new()),
        base_branch: None,
        program: None,
    }
}

fn repo_reference(repo: &Repo, path: &str) -> Reference {
    Reference {
        kind: ReferenceKind::Design,
        at: ReferenceAt::Repo {
            repo_id: repo.id,
            path: path.into(),
            commit: None,
        },
        anchor: None,
        label: None,
    }
}

#[tokio::test]
async fn a_complete_intent_is_made_with_no_polish_and_its_fields() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let new = complete_intent_on(&web, vec![repo_reference(&web, "docs/design.md")]);
    let group = new.group_id;

    let made = fx.intents.make_complete_intent(new).await.must();

    assert_eq!(
        (made.state, &made.phase),
        (IntentState::Complete, &Phase::Review)
    );
    let stored = fx.intents.get(made.id).await.must();
    assert_eq!(stored.content.title, "Check the login design");
    assert_eq!(stored.content.kind, IntentKind::Design);
    let criteria: Vec<(&str, bool)> = stored
        .content
        .criteria
        .iter()
        .map(|c| (c.text.as_str(), c.fixed))
        .collect();
    assert_eq!(
        criteria,
        [
            ("The design names each state", true),
            ("It names the errors", true)
        ]
    );
    assert!(stored
        .content
        .criteria
        .iter()
        .all(|c| c.status == helmsmith_protocol::intent::ItemStatus::Accepted));
    assert_eq!(
        stored.references,
        vec![repo_reference(&web, "docs/design.md")]
    );
    assert_eq!(stored.role, Some(role("checker")));
    assert_eq!(stored.skills, ["shop-pack:brainstorming"]);
    assert_eq!(stored.group_id, group);
    assert_eq!(fx.store.list_versions(made.id).await.must().len(), 1);
    // No polish pass was asked for.
    assert!(fx.polished().is_empty());
}

#[tokio::test]
async fn a_complete_intent_with_a_bad_reference_is_refused() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    for path in ["../x", ".env"] {
        let Err(err) = fx
            .intents
            .make_complete_intent(complete_intent_on(&web, vec![repo_reference(&web, path)]))
            .await
        else {
            panic!("{path} was taken");
        };
        assert!(
            matches!(&err, IntentError::Invalid(m) if m.starts_with("Reference 1: ")),
            "{path}: {err:?}"
        );
    }
    assert!(fx
        .store
        .list_intents(helmsmith_protocol::intent::IntentFilter::default())
        .await
        .must()
        .is_empty());
}

// ---- .references/ copies ----

mod copies {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use helmsmith_protocol::agent::Repo;
    use helmsmith_protocol::artifacts::MadeBy;
    use helmsmith_protocol::event::EventKind;
    use helmsmith_protocol::ids::{ArtifactId, IntentId, RepoId};
    use helmsmith_protocol::intent::{Intent, IntentKind, IntentState};
    use helmsmith_protocol::references::{Reference, ReferenceAt, ReferenceKind};
    use helmsmith_runtime::agents::rows::agents::AgentRows;
    use helmsmith_runtime::artifacts::{ArtifactsConfig, ArtifactsService, Owner, StorageLimits};
    use helmsmith_runtime::brief::{Given, Place};
    use helmsmith_runtime::intent_groups::RuntimeIntentGroups;
    use helmsmith_runtime::intents::rows::intents::IntentRows;
    use helmsmith_runtime::paths::UnitKey;
    use helmsmith_runtime::tasks::TaskScope;

    use super::{intent_of, Must};
    use crate::common::logs::logs;
    use crate::common::scratch_git;
    use crate::common::sets::{commit_file, write_file, SetFx};

    const WAIT: Duration = Duration::from_secs(10);

    /// A Reference of `kind` design to `path` of `repo`, at `commit` when given.
    fn to_file(repo: RepoId, path: &str, commit: Option<&str>) -> Reference {
        Reference {
            kind: ReferenceKind::Design,
            at: ReferenceAt::Repo {
                repo_id: repo,
                path: path.into(),
                commit: commit.map(str::to_owned),
            },
            anchor: None,
            label: None,
        }
    }

    fn to_artifact(id: ArtifactId, file: &str) -> Reference {
        Reference {
            kind: ReferenceKind::Doc,
            at: ReferenceAt::Artifact {
                artifact_id: id,
                file: file.into(),
            },
            anchor: None,
            label: None,
        }
    }

    /// The tip of `main` in the repository at `dir`.
    fn tip(dir: &Path) -> String {
        scratch_git(dir, &["rev-parse", "main"]).trim().to_owned()
    }

    /// The world: shop-web (the intent's own) and shop-docs (no intent names it), each with
    /// `docs/design.md`, and the artifacts kept here.
    struct World {
        fx: SetFx,
        web: Repo,
        docs: Repo,
        artifacts: ArtifactsService,
        _tasks: TaskScope,
    }

    async fn world() -> World {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        commit_file(&web.path, "docs/design.md", "# Web design\n");
        let docs = fx.repo("shop-docs").await;
        commit_file(&docs.path, "docs/design.md", "# Docs design\n");
        let tasks = TaskScope::new();
        let artifacts = ArtifactsService::open(ArtifactsConfig {
            store: fx.store.clone(),
            paths: fx.paths.clone(),
            bus: fx.bus.clone(),
            tasks: tasks.clone(),
            intents: Arc::new(RuntimeIntentGroups {
                store: fx.store.clone(),
            }),
            limits: StorageLimits::default(),
            changes: Arc::new(fx.agents.clone()),
        })
        .await
        .must();
        fx.intents.set_artifacts(Some(artifacts.clone()));
        World {
            fx,
            web,
            docs,
            artifacts,
            _tasks: tasks,
        }
    }

    impl World {
        /// A Complete bug intent of shop-web holding `refs`.
        async fn intent(&self, refs: Vec<Reference>) -> Intent {
            let id = intent_of(&self.fx, &self.web, IntentKind::Bug, IntentState::Complete).await;
            let mut row = self.fx.store.get_intent(id).await.must().must();
            row.references = refs;
            self.fx.store.save_intent(&row).await.must();
            row
        }

        /// `intent`'s References as a start in its set (a worktree, no sandbox) gives them.
        async fn in_set(&self, intent: &Intent) -> helmsmith_runtime::intents::Resolved {
            let plan = self
                .fx
                .agents
                .plan_intent_set(intent, &self.web, None, false)
                .await
                .must();
            let place = Place::Set(plan.brief("intent/x"));
            self.fx
                .intents
                .resolve_references(intent, &place, Some(&plan))
                .await
        }

        /// A decision kept for `intent`.
        async fn decision(&self, intent: IntentId, text: &str) -> ArtifactId {
            self.artifacts
                .add_decision(
                    Owner::of(Some(intent), None).must(),
                    MadeBy {
                        agent: None,
                        role: None,
                    },
                    text,
                )
                .await
                .must()
                .id
        }

        /// The unit's `worktree/` of `intent`.
        fn worktree(&self, intent: IntentId) -> PathBuf {
            self.fx.paths.unit_worktree_dir(&UnitKey::Intent(intent))
        }
    }

    fn given(r: &helmsmith_runtime::intents::Resolved) -> Vec<Given> {
        r.given.iter().map(|g| g.given.clone()).collect()
    }

    fn not_given(why: &str) -> Given {
        Given::NotGiven(why.into())
    }

    #[tokio::test]
    async fn an_in_copy_reference_is_named_in_its_copy_and_not_copied() {
        let w = world().await;
        let i = w
            .intent(vec![to_file(w.web.id, "docs/design.md", None)])
            .await;
        let r = w.in_set(&i).await;
        assert_eq!(given(&r), [Given::InCopy("docs/design.md".into())]);
        assert!(r.copies.copies.is_empty());
    }

    #[tokio::test]
    async fn a_reference_with_a_commit_is_copied_as_it_was_at_that_commit() {
        let w = world().await;
        let at = tip(&w.docs.path);
        commit_file(&w.docs.path, "docs/design.md", "# Docs design, changed\n");
        let i = w
            .intent(vec![to_file(w.docs.id, "docs/design.md", Some(&at))])
            .await;
        let r = w.in_set(&i).await;
        assert_eq!(
            given(&r),
            [Given::Copied {
                path: "../.references/01/design.md".into(),
                note: format!("at {}", &at[..8]),
            }]
        );
        assert_eq!(r.copies.copies.len(), 1);
        let copy = &r.copies.copies[0];
        assert_eq!((copy.number, copy.name.as_str()), (1, "design.md"));
        assert_eq!(copy.text, "# Docs design\n");
        let seconds: u64 = scratch_git(&w.docs.path, &["show", "-s", "--format=%ct", &at])
            .trim()
            .parse()
            .must();
        assert_eq!(
            copy.modified,
            std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
        );
    }

    #[tokio::test]
    async fn a_reference_without_a_commit_names_the_default_branch_s_commit() {
        let w = world().await;
        let i = w
            .intent(vec![to_file(w.docs.id, "docs/design.md", None)])
            .await;
        let r = w.in_set(&i).await;
        assert_eq!(
            given(&r),
            [Given::Copied {
                path: "../.references/01/design.md".into(),
                note: format!("at {}", &tip(&w.docs.path)[..8]),
            }]
        );
        assert_eq!(r.copies.copies[0].text, "# Docs design\n");
    }

    #[tokio::test]
    async fn a_missing_file_or_a_folder_is_not_found_at_its_commit() {
        let w = world().await;
        let i = w
            .intent(vec![
                to_file(w.docs.id, "docs/none.md", None),
                to_file(w.docs.id, "docs", None),
            ])
            .await;
        let r = w.in_set(&i).await;
        let at = format!("not found at {}", &tip(&w.docs.path)[..8]);
        assert_eq!(given(&r), [not_given(&at), not_given(&at)]);
        assert!(r.copies.copies.is_empty());
    }

    #[tokio::test]
    async fn a_plain_reference_with_a_commit_is_not_found() {
        let w = world().await;
        let plain = w.fx.plain("shop-notes").await;
        write_file(&plain.path.join("notes.md"), b"notes\n");
        let i = w
            .intent(vec![
                to_file(plain.id, "notes.md", Some(&"a".repeat(40))),
                to_file(plain.id, "notes.md", None),
            ])
            .await;
        let r = w.in_set(&i).await;
        assert_eq!(
            given(&r)[0],
            not_given("not found: this folder has no history")
        );
        assert!(
            matches!(&given(&r)[1], Given::Copied { path, .. } if path == "../.references/02/notes.md")
        );
        assert_eq!(r.copies.copies[0].text, "notes\n");
    }

    #[tokio::test]
    async fn a_pipe_named_by_a_reference_is_not_given_and_nothing_waits() {
        let w = world().await;
        let plain = w.fx.plain("shop-pipes").await;
        let pipe = plain.path.join("pipe.md");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .must();
        assert!(made.success());
        let i = w.intent(vec![to_file(plain.id, "pipe.md", None)]).await;
        let resolved = tokio::time::timeout(WAIT, w.in_set(&i)).await;
        let Ok(r) = resolved else {
            // Ends the red run: the open that waits for a writer is given one.
            let _ = std::fs::OpenOptions::new().write(true).open(&pipe);
            panic!("the read of a pipe waited");
        };
        assert_eq!(given(&r), [not_given("not a file")]);
    }

    #[tokio::test]
    async fn a_file_past_one_mib_is_cut_with_its_line() {
        let w = world().await;
        let plain = w.fx.plain("shop-big").await;
        let big = "é".repeat(600 * 1024);
        write_file(&plain.path.join("big.md"), big.as_bytes());
        let i = w.intent(vec![to_file(plain.id, "big.md", None)]).await;
        let r = w.in_set(&i).await;
        let text = &r.copies.copies[0].text;
        assert!(
            text.ends_with("\n\n(Cut at 1 MiB.)"),
            "{}",
            &text[text.len() - 40..]
        );
        let kept = text.trim_end_matches("\n\n(Cut at 1 MiB.)");
        assert!(kept.len() <= 1024 * 1024);
        assert!(kept.chars().all(|c| c == 'é'));
    }

    #[tokio::test]
    async fn the_total_stops_at_eight_mib() {
        let w = world().await;
        w.fx.intents
            .set_reference_limits(20, Duration::from_secs(30));
        let i = w
            .intent(vec![
                to_file(w.docs.id, "docs/design.md", None),
                to_file(w.docs.id, "docs/design.md", None),
            ])
            .await;
        let r = w.in_set(&i).await;
        assert!(matches!(&given(&r)[0], Given::Copied { .. }));
        assert_eq!(
            given(&r)[1],
            not_given("not copied: the references' room (8 MiB) is used")
        );
        assert_eq!(r.copies.copies.len(), 1);
    }

    #[tokio::test]
    async fn an_artifact_reference_is_copied_from_the_artifacts_store() {
        let w = world().await;
        let other = w.intent(vec![]).await;
        let decision = w.decision(other.id, "Keep the queue per runtime.").await;
        let made_at = w.artifacts.get(decision).await.must().must().made_at;
        let i = w.intent(vec![to_artifact(decision, "decision.md")]).await;
        let r = w.in_set(&i).await;
        assert_eq!(
            given(&r),
            [Given::Copied {
                path: "../.references/01/decision.md".into(),
                note: format!("filed {}", made_at.format("%Y-%m-%d %H:%M UTC")),
            }]
        );
        assert!(r.copies.copies[0]
            .text
            .contains("Keep the queue per runtime."));
        // With no artifacts here, none is given.
        w.fx.intents.set_artifacts(None);
        let r = w.in_set(&i).await;
        assert_eq!(
            given(&r),
            [not_given("not given: this runtime keeps no artifacts")]
        );
        // An artifact that is gone.
        w.fx.intents.set_artifacts(Some(w.artifacts.clone()));
        let gone = w
            .intent(vec![to_artifact(ArtifactId::new(), "design.md")])
            .await;
        let r = w.in_set(&gone).await;
        assert_eq!(given(&r), [not_given("not found on this runtime")]);
    }

    #[tokio::test]
    async fn a_superseded_draft_reference_copies_the_newest_and_says_so() {
        let w = world().await;
        // A designer's intent, started, whose folder files two drafts.
        let designed = intent_of(&w.fx, &w.docs, IntentKind::Design, IntentState::Complete).await;
        let agent = w.fx.start(designed).await;
        tokio::time::timeout(WAIT, async {
            while w.fx.agents.turn_in_flight(agent.id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .must();
        let folder = agent.worktree_path.join(".artifacts");
        write_file(&folder.join("design.md"), b"# Draft one\n");
        let first = w.artifacts.file_from(&agent).await;
        assert_eq!(first.len(), 1, "the first draft was not filed");
        write_file(&folder.join("design.md"), b"# Draft two\n");
        let second = w.artifacts.file_from(&agent).await;
        assert_eq!(second.len(), 1, "the second draft was not filed");

        let i = w.intent(vec![to_artifact(first[0].id, "design.md")]).await;
        let r = w.in_set(&i).await;
        assert_eq!(
            given(&r),
            [Given::Copied {
                path: "../.references/01/design.md".into(),
                note: format!(
                    "the newest version, filed {}",
                    second[0].made_at.format("%Y-%m-%d %H:%M UTC")
                ),
            }]
        );
        assert_eq!(r.copies.copies[0].text, "# Draft two\n");
    }

    #[tokio::test]
    async fn places_other_than_a_set_copy_nothing() {
        let w = world().await;
        let decision = w.decision(IntentId::new(), "x").await;
        let i = w
            .intent(vec![
                to_file(w.web.id, "docs/design.md", None),
                to_file(w.docs.id, "docs/design.md", None),
                to_artifact(decision, "decision.md"),
            ])
            .await;
        let plan =
            w.fx.agents
                .plan_intent_set(&i, &w.web, None, false)
                .await
                .must();
        let set = plan.brief("intent/x");
        let elsewhere = [
            not_given("shop-docs: docs/design.md (not copied here)"),
            not_given("an artifact's decision.md (not copied here)"),
        ];
        let places = [
            (Place::BoxSet(set.clone()), "shop-web/docs/design.md"),
            (
                Place::SandboxSet {
                    repository: "/home/agent/shop-web".into(),
                    set: set.clone(),
                },
                "shop-web/docs/design.md",
            ),
            (Place::Container, "docs/design.md"),
            (
                Place::SandboxCopy {
                    repository: "/home/agent/shop-web".into(),
                },
                "docs/design.md",
            ),
            (Place::Worktree, "docs/design.md"),
        ];
        for (place, own) in places {
            let r =
                w.fx.intents
                    .resolve_references(&i, &place, Some(&plan))
                    .await;
            assert!(r.copies.copies.is_empty(), "{place:?}");
            let got = given(&r);
            assert_eq!(got[0], Given::InCopy(own.into()), "{place:?}");
            assert_eq!(got[1..], elsewhere, "{place:?}");
        }
        // A plain folder's own file, checked in the folder.
        let plain = w.fx.plain("shop-plain").await;
        write_file(&plain.path.join("notes.md"), b"n");
        let mut p = w.intent(vec![]).await;
        p.repo_id = plain.id;
        p.references = vec![
            to_file(plain.id, "notes.md", None),
            to_file(plain.id, "gone.md", None),
        ];
        let r =
            w.fx.intents
                .resolve_references(&p, &Place::Folder, None)
                .await;
        assert_eq!(
            given(&r),
            [
                Given::InCopy("notes.md".into()),
                not_given("not found in your copy")
            ]
        );
        assert!(r.copies.copies.is_empty());
    }

    #[tokio::test]
    async fn a_working_copy_named_references_stops_every_copy() {
        let w = world().await;
        let i = w
            .intent(vec![
                to_file(w.web.id, "docs/design.md", None),
                to_file(w.docs.id, "docs/design.md", None),
            ])
            .await;
        let mut plan =
            w.fx.agents
                .plan_intent_set(&i, &w.web, None, false)
                .await
                .must();
        plan.members[0].name = ".References".into();
        let place = Place::Set(plan.brief("intent/x"));
        let r =
            w.fx.intents
                .resolve_references(&i, &place, Some(&plan))
                .await;
        assert!(r.copies.copies.is_empty());
        assert_eq!(
            given(&r)[1],
            not_given("not copied: a working copy has the references folder's name")
        );
    }

    #[tokio::test]
    async fn nothing_is_logged_of_a_path_or_a_label() {
        let _from_now = logs();
        let w = world().await;
        let mut poisoned = to_file(w.docs.id, "docs/POISON-PATH.md", None);
        poisoned.label = Some("POISON-LABEL".into());
        let mut secret = to_file(w.docs.id, "POISON-DIR/.env", None);
        secret.anchor = Some("POISON-ANCHOR".into());
        let i = w.intent(vec![poisoned, secret]).await;
        let r = w.in_set(&i).await;
        assert_eq!(given(&r)[1], not_given("not copied: a secret file"));
        let id = i.id.to_string();
        assert!(
            !logs().lines_with(&[&id]).is_empty(),
            "the reads are logged by the intent's id"
        );
        assert!(logs().lines_with(&["POISON"]).is_empty());
    }

    // -- the start --

    #[tokio::test]
    async fn a_set_agent_s_brief_names_its_copied_reference_and_the_file_is_there() {
        let w = world().await;
        let i = w
            .intent(vec![to_file(w.docs.id, "docs/design.md", None)])
            .await;
        let agent = w.fx.start(i.id).await;
        let first = w.fx.first_request().await;
        assert!(
            first.prompt.contains("`../.references/01/design.md` (at "),
            "{}",
            first.prompt
        );
        let copied = w.worktree(i.id).join(".references/01/design.md");
        assert_eq!(std::fs::read_to_string(&copied).must(), "# Docs design\n");
        let home = w.fx.tmp.path().to_string_lossy().into_owned();
        assert!(
            !first.prompt.contains(&home),
            "no absolute path in the brief"
        );
        assert_eq!(agent.worktree_path, w.worktree(i.id));
    }

    #[tokio::test]
    async fn a_secret_file_reference_is_refused_and_never_copied() {
        let w = world().await;
        commit_file(&w.docs.path, ".env", "SECRET=1\n");
        commit_file(&w.docs.path, ".env.example", "SECRET=\n");
        let at = tip(&w.docs.path);
        let plain = w.fx.plain("shop-keys").await;
        write_file(&plain.path.join("id_ed25519"), b"KEY\n");
        let i = w
            .intent(vec![
                to_file(w.docs.id, ".env", Some(&at)),
                to_file(plain.id, "id_ed25519", None),
                to_file(w.docs.id, "x/.git/config", None),
                to_file(w.docs.id, ".env.example", None),
            ])
            .await;
        w.fx.start(i.id).await;
        let prompt = w.fx.first_request().await.prompt;
        assert!(
            prompt.contains("- .env (design): not copied: a secret file"),
            "{prompt}"
        );
        assert!(
            prompt.contains("- id_ed25519 (design): not copied: a secret file"),
            "{prompt}"
        );
        assert!(
            prompt.contains("- config (design): not copied: git's own files"),
            "{prompt}"
        );
        assert!(
            prompt.contains("`../.references/04/.env.example`"),
            "{prompt}"
        );
        let refs = w.worktree(i.id).join(".references");
        let held: Vec<String> = std::fs::read_dir(&refs)
            .must()
            .map(|e| e.must().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(held, ["04"]);
        assert_eq!(
            std::fs::read_to_string(refs.join("04/.env.example")).must(),
            "SECRET=\n"
        );
    }

    #[tokio::test]
    async fn a_failed_references_write_refuses_the_start_and_makes_no_agent() {
        use std::os::unix::fs::PermissionsExt;
        let w = world().await;
        let i = w
            .intent(vec![to_file(w.docs.id, "docs/design.md", None)])
            .await;
        let mut row = w.fx.store.get_intent(i.id).await.must().must();
        row.state = IntentState::Queued;
        row.queued_at = Some(chrono::Utc::now());
        w.fx.store.save_intent(&row).await.must();
        // An old `.references` whose removal fails: a folder that cannot be written.
        let locked = w.worktree(i.id).join(".references");
        write_file(&locked.join("kept.md"), b"k");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).must();
        let mut events = w.fx.bus.subscribe(None).must().live;

        let first = w.fx.intents.start(i.id).await;
        let second = w.fx.intents.start(i.id).await;

        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).must();
        let sentence = "The references could not be copied into the agent's folder, so the agent was not made. The next start tries again.";
        for refused in [first, second] {
            let Err(e) = refused else {
                panic!("the start made an agent");
            };
            assert_eq!(e.to_string(), sentence);
        }
        let now = w.fx.intents.get(i.id).await.must();
        assert_eq!(now.state, IntentState::Queued);
        assert_eq!(now.last_start_error.as_deref(), Some(sentence));
        assert!(w.fx.store.list_agents(true).await.must().is_empty());
        let mut updates = 0;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
            match event.kind {
                EventKind::AgentClosed { .. } | EventKind::AgentUpdated(_) => {
                    panic!("an agent event was published")
                }
                EventKind::IntentUpdated(_) => updates += 1,
                _ => {}
            }
        }
        assert_eq!(updates, 1, "the same error is recorded once");
        assert!(w.worktree(i.id).join(".references/kept.md").exists());
    }

    #[tokio::test]
    async fn an_in_copy_reference_missing_from_the_copy_is_not_given() {
        let w = world().await;
        let i = w
            .intent(vec![to_file(w.web.id, "docs/missing.md", None)])
            .await;
        w.fx.start(i.id).await;
        let prompt = w.fx.first_request().await.prompt;
        assert!(
            prompt.contains("- missing.md (design): not found in your copy"),
            "{prompt}"
        );
    }

    #[tokio::test]
    async fn reads_past_the_time_budget_are_not_given() {
        let w = world().await;
        w.fx.intents
            .set_reference_limits(8 * 1024 * 1024, Duration::ZERO);
        let i = w
            .intent(vec![to_file(w.docs.id, "docs/design.md", None)])
            .await;
        let r = w.in_set(&i).await;
        assert_eq!(given(&r), [not_given("could not be read in time")]);
    }

    #[tokio::test]
    async fn the_references_folder_goes_with_the_unit_s_clean_copies() {
        let w = world().await;
        let i = w
            .intent(vec![to_file(w.docs.id, "docs/design.md", None)])
            .await;
        let agent = w.fx.start(i.id).await;
        assert!(w.worktree(i.id).join(".references/01/design.md").exists());
        tokio::time::timeout(WAIT, async {
            while w.fx.agents.turn_in_flight(agent.id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .must();
        w.fx.agents
            .remove_clean_unit_copies(UnitKey::Intent(i.id))
            .await
            .must();
        assert!(!w.worktree(i.id).join(".references").exists());
        assert!(!w.worktree(i.id).exists(), "worktree/ is empty, and gone");
    }
}

// ---- a reviewer that changed files ----

mod review_mark {
    use std::sync::Arc;
    use std::time::Duration;

    use helmsmith_protocol::artifacts::ArtifactUse;
    use helmsmith_protocol::intent::{IntentKind, IntentState};
    use helmsmith_runtime::agents::CopiesChanged;
    use helmsmith_runtime::artifacts::{ArtifactsConfig, ArtifactsService, StorageLimits};
    use helmsmith_runtime::intent_groups::RuntimeIntentGroups;
    use helmsmith_runtime::intents::CreateExtras;
    use helmsmith_runtime::tasks::TaskScope;

    use super::{intent_of, made_with, role, Must};
    use crate::common::scratch_git;
    use crate::common::sets::{write_file, SetFx};

    /// Waits until no turn of `agent` runs.
    async fn turn_over(fx: &SetFx, agent: helmsmith_protocol::ids::AgentId) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while fx.agents.turn_in_flight(agent) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .must();
    }

    #[tokio::test]
    async fn a_reviewer_s_commit_marks_its_findings_through_the_real_changes() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let tasks = TaskScope::new();
        let artifacts = ArtifactsService::open(ArtifactsConfig {
            store: fx.store.clone(),
            paths: fx.paths.clone(),
            bus: fx.bus.clone(),
            tasks: tasks.clone(),
            intents: Arc::new(RuntimeIntentGroups {
                store: fx.store.clone(),
            }),
            limits: StorageLimits::default(),
            changes: Arc::new(fx.agents.clone()),
        })
        .await
        .must();
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(&fx, agent.id).await;
        // The reviewer committed a file in its copy, then wrote its findings.
        let copy = agent.worktree_path.join("shop-web");
        write_file(&copy.join("fix.txt"), b"a fix\n");
        scratch_git(&copy, &["add", "fix.txt"]);
        scratch_git(&copy, &["commit", "-q", "-m", "a fix"]);
        write_file(
            &agent.worktree_path.join(".artifacts/findings.md"),
            b"# Findings\n",
        );

        let filed = artifacts.file_from(&agent).await;

        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].use_, ArtifactUse::ChangedFiles);
        tasks.cancel();
    }

    /// The repository's common git folder of `repo`'s folder.
    fn common_git(repo: &std::path::Path) -> std::path::PathBuf {
        repo.join(".git")
    }

    #[tokio::test]
    async fn a_unit_a_sandboxed_builder_worked_in_is_read_guarded_for_its_reviewer() {
        use helmsmith_kernel::store::fixtures;
        use helmsmith_protocol::sandbox::{AgentSandbox, SandboxKind};
        use helmsmith_runtime::agents::rows::agents::AgentRows;

        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        // A builder of the same unit ran in a sandbox, and is closed.
        let mut builder = fixtures::agent(web.id, "builder");
        builder.intent_id = Some(id);
        builder.sandbox = Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: None,
        });
        builder.closed_at = Some(chrono::Utc::now());
        fx.store.insert_agent(&builder).await.must();
        let reviewer = fx.start(id).await;
        turn_over(&fx, reviewer.id).await;
        // A guarded read refuses a repository whose own attributes file is not empty; a
        // trusted read would not look.
        write_file(&common_git(&web.path).join("info/attributes"), b"* -diff\n");

        assert_eq!(
            fx.agents.copies_changed(reviewer.id).await.must(),
            CopiesChanged::Unread
        );
    }

    /// A reviewer's started agent on shop-web, its first turn over.
    async fn reviewer(
        fx: &SetFx,
    ) -> (
        helmsmith_protocol::agent::Repo,
        helmsmith_protocol::agent::Agent,
    ) {
        let web = fx.repo("shop-web").await;
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(fx, agent.id).await;
        (web, agent)
    }

    #[tokio::test]
    async fn a_reviewer_that_moves_its_base_branch_still_changed_files() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        write_file(&copy.join("fix.txt"), b"a fix\n");
        scratch_git(&copy, &["add", "fix.txt"]);
        scratch_git(&copy, &["commit", "-q", "-m", "a fix"]);
        // The base branch moved to the reviewer's own commit: counted from it, nothing
        // would have changed.
        scratch_git(&copy, &["update-ref", "refs/heads/main", "HEAD"]);
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_recorded_base_that_does_not_resolve_is_unread() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer(&fx).await;
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unchanged
        );
        sqlx::query("UPDATE working_copies SET start_commit = ? WHERE intent_id = ?")
            .bind("0123456789abcdef0123456789abcdef01234567")
            .bind(agent.intent_id.must().to_string())
            .execute(fx.store.writer())
            .await
            .must();
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unread
        );
        // With none recorded, nothing is known either.
        sqlx::query("UPDATE working_copies SET start_commit = NULL WHERE intent_id = ?")
            .bind(agent.intent_id.must().to_string())
            .execute(fx.store.writer())
            .await
            .must();
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unread
        );
    }

    #[tokio::test]
    async fn the_changes_read_says_when_it_counted_from_head() {
        use crate::flow_runs::{app_with_runs, StartWorld};
        use crate::flows_support::call;

        crate::flows_support::isolate_git_config();
        crate::common::sets::daemon_git();
        let s = StartWorld::new().await;
        let app = app_with_runs(&s).await;
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(
            &s.fx,
            &s.web,
            IntentKind::Bug,
            extras,
            IntentState::Complete,
        )
        .await
        .must();
        let agent = s.fx.start(id).await;
        turn_over(&s.fx, agent.id).await;
        sqlx::query("UPDATE working_copies SET base = 'gone-branch' WHERE intent_id = ?")
            .bind(id.to_string())
            .execute(s.fx.store.writer())
            .await
            .must();
        let (status, changes) = call(
            &app,
            axum::http::Method::GET,
            &format!("/v1/agents/{}/changes", agent.id),
            None,
        )
        .await;
        assert_eq!(status, 200, "{changes}");
        assert_eq!(
            changes["copies"][0]["note"],
            "Counted from its last commit: its base was not found in it."
        );
    }

    #[tokio::test]
    async fn an_ignored_file_a_reviewer_added_is_a_change() {
        let fx = SetFx::new().await;
        let (web, agent) = reviewer(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        // The repository ignores build output; the reviewer left some.
        std::fs::write(web.path.join(".git/info/exclude"), "target/\n").must();
        write_file(&copy.join("target/out.bin"), b"built\n");
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_skip_worktree_edit_is_a_change() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        crate::common::sets::commit_file(&web.path, "app.txt", "one\n");
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(&fx, agent.id).await;
        let copy = agent.worktree_path.join("shop-web");
        // Hidden from `git status` and `git diff` by the copy's own index.
        scratch_git(&copy, &["update-index", "--skip-worktree", "app.txt"]);
        write_file(&copy.join("app.txt"), b"two\n");
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_file_whose_name_is_not_utf8_is_a_change() {
        use std::os::unix::ffi::OsStrExt;
        let fx = SetFx::new().await;
        let (_, agent) = reviewer(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        // A file system that refuses a name that is not UTF-8 (APFS) gets one git must quote
        // instead: a line break and a tab in it.
        let name = std::ffi::OsStr::from_bytes(b"notes-\xff.txt");
        if std::fs::write(copy.join(name), b"x").is_err() {
            std::fs::write(copy.join("notes-\n\t.txt"), b"x").must();
        }
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    /// A reviewer's started agent on shop-web whose repository has local settings git
    /// ignores, so the daemon copies them into its copy; its first turn over.
    async fn reviewer_with_settings(
        fx: &SetFx,
    ) -> (
        helmsmith_protocol::agent::Repo,
        helmsmith_protocol::agent::Agent,
    ) {
        let web = fx.repo("shop-web").await;
        std::fs::write(
            web.path.join(".git/info/exclude"),
            ".claude/settings.local.json\n",
        )
        .must();
        write_file(
            &web.path.join(".claude/settings.local.json"),
            b"{\"a\":1}\n",
        );
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(fx, agent.id).await;
        let copied = agent
            .worktree_path
            .join("shop-web/.claude/settings.local.json");
        assert_eq!(
            std::fs::read(&copied).must(),
            b"{\"a\":1}\n",
            "copied at the start"
        );
        (web, agent)
    }

    #[tokio::test]
    async fn the_daemon_s_own_settings_copy_is_not_a_change() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer_with_settings(&fx).await;
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unchanged
        );
    }

    #[tokio::test]
    async fn a_tampered_settings_file_is_a_change() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer_with_settings(&fx).await;
        let copied = agent
            .worktree_path
            .join("shop-web/.claude/settings.local.json");
        write_file(&copied, b"{\"a\":2}\n");
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_settings_file_turned_into_a_link_is_a_change() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer_with_settings(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        // The same bytes, reached through a link to a file outside the copy: never read
        // through it.
        let outside = agent.worktree_path.join("outside.json");
        std::fs::write(&outside, b"{\"a\":1}\n").must();
        std::fs::remove_file(copy.join(".claude/settings.local.json")).must();
        std::os::unix::fs::symlink(&outside, copy.join(".claude/settings.local.json")).must();
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_settings_file_the_daemon_did_not_copy_is_a_change() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        write_file(&copy.join(".claude/settings.local.json"), b"{}");
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_base_holding_a_gitlink_is_read_as_it_was_checked_out() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        // A commit holding a gitlink (a nested repository's commit), never checked out.
        scratch_git(
            &web.path,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,0123456789abcdef0123456789abcdef01234567,vendor/lib",
            ],
        );
        scratch_git(&web.path, &["commit", "-q", "-m", "a nested repository"]);
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(&fx, agent.id).await;
        // Its folder was checked out empty, and is recorded so: nothing changed yet.
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unchanged
        );
        // A file in it, as a checkout of the nested repository would bring, is a change.
        write_file(
            &agent.worktree_path.join("shop-web/vendor/lib/lib.rs"),
            b"// nested\n",
        );
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    /// A reviewer's started agent on `web`, whose base holds `app.txt` ("one"), with the
    /// further files `files` committed after it; its first turn over. The copy's folder.
    async fn reviewer_of(
        fx: &SetFx,
        web: &helmsmith_protocol::agent::Repo,
        files: &[(&str, &str)],
    ) -> (helmsmith_protocol::ids::AgentId, std::path::PathBuf) {
        crate::common::sets::commit_file(&web.path, "app.txt", "one\n");
        for (name, text) in files {
            crate::common::sets::commit_file(&web.path, name, text);
        }
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(fx, web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(fx, agent.id).await;
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unchanged,
            "nothing changed yet"
        );
        (
            agent.id,
            agent.worktree_path.join(web.path.file_name().must()),
        )
    }

    #[tokio::test]
    async fn a_checkout_that_converts_line_endings_is_not_a_change() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        // git writes `app.txt` with CRLF in the copy: its bytes are not the blob's. The
        // helper's "nothing changed yet" is the test.
        let (agent, copy) =
            reviewer_of(&fx, &web, &[(".gitattributes", "*.txt text eol=crlf\n")]).await;
        write_file(&copy.join("app.txt"), b"two\r\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_checkout_through_a_smudge_filter_is_not_a_change() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        // The repository's own filter writes every `.txt` in capitals at checkout.
        scratch_git(&web.path, &["config", "filter.up.smudge", "tr a-z A-Z"]);
        scratch_git(&web.path, &["config", "filter.up.clean", "cat"]);
        let (agent, copy) =
            reviewer_of(&fx, &web, &[(".gitattributes", "*.txt filter=up\n")]).await;
        assert_eq!(std::fs::read(copy.join("app.txt")).must(), b"ONE\n");
        write_file(&copy.join("app.txt"), b"TWO\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_committed_filter_does_not_hide_an_edit() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) =
            reviewer_of(&fx, &web, &[(".gitattributes", "app.txt filter=hide\n")]).await;
        // A clean filter that gives back the committed text whatever the file holds.
        scratch_git(&copy, &["config", "filter.hide.clean", "echo one"]);
        write_file(&copy.join("app.txt"), b"two\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_committed_textconv_does_not_hide_an_edit() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) =
            reviewer_of(&fx, &web, &[(".gitattributes", "app.txt diff=hide\n")]).await;
        scratch_git(&copy, &["config", "diff.hide.textconv", "echo one; true"]);
        write_file(&copy.join("app.txt"), b"two\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn line_endings_and_modes_the_settings_would_hide_are_changes() {
        // Line endings git would convert back.
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        scratch_git(&copy, &["config", "core.autocrlf", "true"]);
        write_file(&copy.join("app.txt"), b"one\r\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed,
            "autocrlf"
        );
        // A mode git would not look at.
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        scratch_git(&copy, &["config", "core.fileMode", "false"]);
        std::fs::set_permissions(
            copy.join("app.txt"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .must();
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed,
            "fileMode"
        );
    }

    #[tokio::test]
    async fn a_link_turned_into_a_file_is_a_change() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        std::os::unix::fs::symlink("app.txt", web.path.join("link")).must();
        scratch_git(&web.path, &["add", "link"]);
        scratch_git(&web.path, &["commit", "-q", "-m", "a link"]);
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        // A plain file holding the link's target, which git reads as the link when it is
        // told the file system has no links.
        scratch_git(&copy, &["config", "core.symlinks", "false"]);
        std::fs::remove_file(copy.join("link")).must();
        std::fs::write(copy.join("link"), b"app.txt").must();
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn the_repository_s_own_attributes_file_hides_no_edit() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        write_file(
            &common_git(&web.path).join("info/attributes"),
            b"app.txt filter=hide\n",
        );
        scratch_git(&copy, &["config", "filter.hide.clean", "echo one"]);
        write_file(&copy.join("app.txt"), b"two\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_name_changed_only_in_case_is_a_change() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        // git told to ignore case reads `APP.TXT` as `app.txt`.
        scratch_git(&copy, &["config", "core.ignoreCase", "true"]);
        std::fs::rename(copy.join("app.txt"), copy.join("APP.TXT")).must();
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_work_tree_named_elsewhere_by_the_copy_s_settings_is_not_looked_at() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        // A clean folder the copy's own settings name as its work tree.
        let decoy = copy.parent().must().join("decoy");
        write_file(&decoy.join("app.txt"), b"one\n");
        scratch_git(&copy, &["config", "extensions.worktreeConfig", "true"]);
        scratch_git(
            &copy,
            &[
                "config",
                "--worktree",
                "core.worktree",
                decoy.to_str().must(),
            ],
        );
        write_file(&copy.join("app.txt"), b"two\n");
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_link_pointed_elsewhere_is_a_change() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        std::os::unix::fs::symlink("app.txt", web.path.join("link")).must();
        scratch_git(&web.path, &["add", "link"]);
        scratch_git(&web.path, &["commit", "-q", "-m", "a link"]);
        let (agent, copy) = reviewer_of(&fx, &web, &[]).await;
        std::fs::remove_file(copy.join("link")).must();
        std::os::unix::fs::symlink("elsewhere.txt", copy.join("link")).must();
        assert_eq!(
            fx.agents.copies_changed(agent).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_second_reviewer_on_a_reused_copy_with_edits_is_never_clean() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let first = fx.start(id).await;
        turn_over(&fx, first.id).await;
        // The first reviewer leaves an edit it never committed, and its start fails.
        write_file(&first.worktree_path.join("shop-web/notes.txt"), b"x\n");
        fx.as_after_a_failed_start(id, &first).await;
        let second = fx.start(id).await;
        turn_over(&fx, second.id).await;
        assert_eq!(
            second.worktree_path, first.worktree_path,
            "the copy is reused"
        );
        let seen = fx.agents.copies_changed(second.id).await.must();
        assert!(
            matches!(seen, CopiesChanged::Changed | CopiesChanged::Unread),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn an_adopted_copy_has_no_baseline_and_reads_unread() {
        use helmsmith_runtime::agents::rows::working_copies::WorkingCopyRows;
        use helmsmith_runtime::paths::UnitKey;
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        // A start cut short: the branch stored, a worktree at the copy's place, no row.
        fx.store
            .fix_intent_work_branch(id, "intent/left-behind")
            .await
            .must();
        let place = fx
            .paths
            .unit_worktree_dir(&UnitKey::Intent(id))
            .join("shop-web");
        scratch_git(
            &web.path,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "intent/left-behind",
                place.to_str().must(),
            ],
        );
        let agent = fx.start(id).await;
        turn_over(&fx, agent.id).await;
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unread
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reviewer_s_baseline_is_kept_before_its_agent_exists() {
        use helmsmith_protocol::event::{Event, EventKind};
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let mut events = fx.bus.subscribe(None).must().live;
        let intents = fx.intents.clone();
        let started = tokio::spawn(async move { intents.start(id).await });
        let created = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(Event {
                    kind: EventKind::AgentCreated(agent),
                    ..
                }) = events.recv().await
                {
                    return agent;
                }
            }
        })
        .await
        .must();
        // The moment the agent is there, its copies' baselines are.
        let kept: Vec<Option<Vec<u8>>> =
            sqlx::query_scalar("SELECT review_baseline FROM working_copies WHERE intent_id = ?")
                .bind(id.to_string())
                .fetch_all(fx.store.reader())
                .await
                .must();
        assert!(!kept.is_empty());
        assert!(kept.iter().all(Option::is_some), "agent {}", created.id);
        let _ = started.await;
    }

    #[tokio::test]
    async fn a_reviewer_that_resets_its_head_changed_files() {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        // A second commit that changes no file: a reset to the first leaves the same tree.
        scratch_git(
            &web.path,
            &["commit", "-q", "--allow-empty", "-m", "second"],
        );
        let extras = CreateExtras {
            role: Some(role("reviewer")),
            ..CreateExtras::default()
        };
        let id = made_with(&fx, &web, IntentKind::Bug, extras, IntentState::Complete)
            .await
            .must();
        let agent = fx.start(id).await;
        turn_over(&fx, agent.id).await;
        let copy = agent.worktree_path.join("shop-web");
        scratch_git(&copy, &["reset", "-q", "--hard", "HEAD~1"]);
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
    }

    #[tokio::test]
    async fn a_reviewer_s_mark_is_never_lifted() {
        let fx = SetFx::new().await;
        let tasks = TaskScope::new();
        let artifacts = ArtifactsService::open(ArtifactsConfig {
            store: fx.store.clone(),
            paths: fx.paths.clone(),
            bus: fx.bus.clone(),
            tasks: tasks.clone(),
            intents: Arc::new(RuntimeIntentGroups {
                store: fx.store.clone(),
            }),
            limits: StorageLimits::default(),
            changes: Arc::new(fx.agents.clone()),
        })
        .await
        .must();
        let (_, agent) = reviewer(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        // A turn that changed a file and filed nothing yet: what it saw is kept.
        write_file(&copy.join("scratch.txt"), b"x\n");
        assert!(artifacts.file_from(&agent).await.is_empty());
        // The file is gone again; the mark stays.
        std::fs::remove_file(copy.join("scratch.txt")).must();
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Changed
        );
        write_file(
            &agent.worktree_path.join(".artifacts/findings.md"),
            b"# Findings\n",
        );
        let filed = artifacts.file_from(&agent).await;
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].use_, ArtifactUse::ChangedFiles);
        // An unread copy is kept too, and never turns back to used.
        let (_, other) = {
            let fx2 = SetFx::new().await;
            let r = reviewer(&fx2).await;
            std::fs::rename(
                r.1.worktree_path.join("shop-web"),
                fx2.tmp.path().join("away"),
            )
            .must();
            assert_eq!(
                fx2.agents.copies_changed(r.1.id).await.must(),
                CopiesChanged::Unread
            );
            std::fs::rename(
                fx2.tmp.path().join("away"),
                r.1.worktree_path.join("shop-web"),
            )
            .must();
            assert_eq!(
                fx2.agents.copies_changed(r.1.id).await.must(),
                CopiesChanged::Unread
            );
            r
        };
        let _ = other;
        tasks.cancel();
    }

    #[tokio::test]
    async fn a_reviewer_back_at_work_before_its_check_is_kept_unread() {
        use helmsmith_runtime::agents::rows::agents::AgentRows;
        let fx = SetFx::new().await;
        let tasks = TaskScope::new();
        let artifacts = ArtifactsService::open(ArtifactsConfig {
            store: fx.store.clone(),
            paths: fx.paths.clone(),
            bus: fx.bus.clone(),
            tasks: tasks.clone(),
            intents: Arc::new(RuntimeIntentGroups {
                store: fx.store.clone(),
            }),
            limits: StorageLimits::default(),
            changes: Arc::new(fx.agents.clone()),
        })
        .await
        .must();
        let (_, agent) = reviewer(&fx).await;
        let copy = agent.worktree_path.join("shop-web");
        // The turn changed a file, then the next turn started before its end was checked;
        // that turn put the file back.
        write_file(&copy.join("scratch.txt"), b"x\n");
        fx.store
            .update_agent_state(agent.id, helmsmith_protocol::agent::AgentState::Working)
            .await
            .must();
        assert!(artifacts.file_from(&agent).await.is_empty());
        std::fs::remove_file(copy.join("scratch.txt")).must();
        fx.store
            .update_agent_state(agent.id, helmsmith_protocol::agent::AgentState::Idle)
            .await
            .must();
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unread,
            "never clean after a skipped check"
        );
        write_file(
            &agent.worktree_path.join(".artifacts/findings.md"),
            b"# Findings\n",
        );
        let filed = artifacts.file_from(&agent).await;
        assert_eq!(filed[0].use_, ArtifactUse::ChangesUnread);
        tasks.cancel();
    }

    #[tokio::test]
    async fn copies_changed_says_unread_for_a_gone_copy() {
        let fx = SetFx::new().await;
        let (_, agent) = reviewer(&fx).await;
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unchanged
        );
        std::fs::rename(
            agent.worktree_path.join("shop-web"),
            fx.tmp.path().join("moved-away"),
        )
        .must();
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unread
        );
    }

    #[tokio::test]
    async fn copies_changed_says_unread_for_a_copy_read_with_no_git() {
        let fx = SetFx::new().await;
        let folder = fx.plain("shop-notes").await;
        let id = intent_of(&fx, &folder, IntentKind::Bug, IntentState::Complete).await;
        let agent = fx.start(id).await;
        turn_over(&fx, agent.id).await;
        assert_eq!(
            fx.agents.copies_changed(agent.id).await.must(),
            CopiesChanged::Unread
        );
    }
}

// ---- the queue's groups ----

mod queue_groups {
    use helmsmith_protocol::event::EventKind;
    use helmsmith_protocol::ids::GroupId;
    use helmsmith_protocol::queue::{QueueCap, QueueGroup, MAX_GROUPS};
    use helmsmith_runtime::intents::IntentError;

    use super::Must;
    use crate::common::sets::SetFx;

    fn group(rank: u32) -> QueueGroup {
        QueueGroup {
            id: GroupId::new(),
            rank,
            cap: None,
            hold: None,
        }
    }

    #[tokio::test]
    async fn put_and_remove_publish_and_kick() {
        let fx = SetFx::new().await;
        let mut events = fx.bus.subscribe(None).must().live;
        let g = group(3);
        fx.intents.put_queue_group(g.clone()).await.must();
        fx.intents
            .put_queue_cap(QueueCap {
                name: "share".into(),
                max: 2,
                label: "the share".into(),
            })
            .await
            .must();
        fx.intents.remove_queue_group(g.id).await.must();
        fx.intents.remove_queue_cap("share").await.must();
        let mut updates = 0;
        while let Ok(event) = events.try_recv() {
            if matches!(event.kind, EventKind::QueueGroupsUpdated {}) {
                updates += 1;
            }
        }
        assert_eq!(updates, 4);
        let read = fx.intents.queue_groups().await.must();
        assert!(read.groups.is_empty() && read.caps.is_empty());
        // A bad cap is refused before anything is written.
        let bad = fx
            .intents
            .put_queue_cap(QueueCap {
                name: "share".into(),
                max: 0,
                label: "x".into(),
            })
            .await;
        assert!(matches!(bad, Err(IntentError::Invalid(_))), "{bad:?}");
    }

    #[tokio::test]
    async fn the_sixty_fifth_group_is_refused() {
        let fx = SetFx::new().await;
        for rank in 0..MAX_GROUPS {
            fx.intents
                .put_queue_group(group(u32::try_from(rank).must()))
                .await
                .must();
        }
        let more = fx.intents.put_queue_group(group(99)).await;
        assert!(matches!(more, Err(IntentError::Invalid(_))), "{more:?}");
        assert_eq!(
            fx.intents.queue_groups().await.must().groups.len(),
            MAX_GROUPS
        );
        // A group already there is put again freely.
        let first = fx.intents.queue_groups().await.must().groups[0].clone();
        fx.intents.put_queue_group(first).await.must();
    }
}
