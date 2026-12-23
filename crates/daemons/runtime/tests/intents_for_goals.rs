//! Intents for coordinated work: the design and plan kinds, whose result is one document
//! filed from a worktree agent on this computer with no sandbox. Git runs only in the test's
//! own repositories, through `common::sets::daemon_git` (`SetFx::new`).

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flows.rs"]
mod flows_support;

use flow_runs::*;
use flows_support::{isolate_git_config, Must};
use helmsmith_kernel::store::AGENT_DEFAULTS_KEY;
use helmsmith_protocol::agent::{Isolation, Repo};
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::{CreateIntentRequest, IntentKind, IntentState, Phase, SeedInput};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::intents::IntentError;

use common::sets::{daemon_git, SetFx};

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
async fn a_design_intent_starts_as_a_worktree_agent_under_a_container_default() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    defaults(&fx, |d| d.isolation.default = Isolation::Container).await;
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
