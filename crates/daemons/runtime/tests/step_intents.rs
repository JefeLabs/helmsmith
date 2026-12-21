//! A flow step's intent: made `Complete` without polish, sent through the queue, started
//! with the brief the flows' seam gives, its copies cut from the run's branch with nothing
//! of the repository run on them, and read-only for the person. Over the daemon's
//! services, the fake harness and a stub seam; git runs only in the test's own
//! repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flow_steps.rs"]
mod flow_steps;
#[path = "common/flows.rs"]
mod flows_support;

use std::sync::Arc;

use axum::http::Method;
use flow_steps::StepWorld;
use flows_support::{call, Must};
use helmsmith_contracts::agent::HarnessEvent;
use helmsmith_flows_service::runs::FlowRunError;
use helmsmith_protocol::agent::{AgentProgram, Effort, Role};
use helmsmith_protocol::ids::{IntentId, ItemId, MessageId};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, IntentState, Item, ItemStatus, Patch, Phase, ReviewAction,
};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::messages::MessageRows;
use helmsmith_runtime::agents::rows::working_copies::WorkingCopyRows;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::intents::{IntentError, NewStepIntent};
use helmsmith_runtime::paths::UnitKey;
use serde_json::json;

use common::scratch_git;
use flow_runs::{app_with_runs, there};

const MADE_BY_DEMO: &str = "Made by the flow demo. Change the flow, not this intent.";

/// The world with a run started on `show-hometowns` (and `shop-api`), the stub seam set,
/// and a step intent `a` made: the parent and the step intent.
async fn sent_world(others: &[&str]) -> (StepWorld, IntentId, IntentId) {
    let s = StepWorld::new().await;
    let parent = s.started_parent(others).await;
    let id = s.step_intent(parent, "a").await;
    s.stub_steps();
    (s, parent, id)
}

/// Waits until `agent`'s turn has ended (it is `Done` or `Dead`), within 10 s.
async fn turn_ended(s: &StepWorld, agent: helmsmith_protocol::ids::AgentId) {
    use helmsmith_protocol::agent::AgentState;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let read = s.fx.store.get_agent(agent).await.must().must();
            if matches!(read.state, AgentState::Done | AgentState::Dead)
                && !s.fx.agents.turn_in_flight(agent)
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the agent's turn did not end within 10 s"));
}

#[tokio::test]
async fn a_step_intent_is_made_complete_without_polish_and_cut_from_the_run_s_branch() {
    let s = StepWorld::new().await;
    let parent = s.started_parent(&["shop-api"]).await; // a run started, copies on intent/show-hometowns
    s.commit_in_copy(parent, "shop-api", "merged.txt").await; // the run's branch moves in shop-api
    let id = s.step_intent(parent, "a").await;
    let made = s.fx.intents.get(id).await.must();
    assert_eq!(
        (made.state, made.phase.clone(), made.content.title.as_str()),
        (
            IntentState::Complete,
            Phase::Review,
            "Builder · Show applicants' hometowns"
        )
    );
    assert_eq!(
        (made.slug.as_str(), made.parent_intent_id),
        ("show-hometowns--a", Some(parent))
    );
    assert_eq!(made.program, Some(AgentProgram::ClaudeCode));
    assert!(made.content.criteria.is_empty() && made.content.depends_on.is_empty());
    assert!(
        s.fx.harness.structured_calls().is_empty(),
        "no polish pass ran"
    );
    s.stub_steps();
    s.turn("Done.");
    let sent = s.fx.intents.send_step(id).await.must();
    assert_eq!(sent.state, IntentState::Sent);
    for name in ["shop-web", "shop-api"] {
        assert_eq!(
            s.git_in_copy(id, name, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "intent/show-hometowns--a"
        );
        assert_eq!(
            s.git_in_copy(
                id,
                name,
                &[
                    "merge-base",
                    "--is-ancestor",
                    "intent/show-hometowns",
                    "HEAD"
                ]
            ),
            ""
        );
    }
    assert!(
        s.exists_in_copy(id, "shop-api", "merged.txt"),
        "the other copy is cut from the run's branch too"
    );
    let agent =
        s.fx.store
            .get_agent(sent.agent_id.must())
            .await
            .must()
            .must();
    let append =
        s.fx.store
            .agent_system_prompt_append(agent.id)
            .await
            .must()
            .must();
    assert!(append.ends_with("Run git inside a repository's folder. Stub step words."));
    assert_eq!(
        s.fx.first_request().await.system_prompt_append.as_deref(),
        Some(append.as_str())
    );
    assert_eq!(
        s.fx.first_request().await.prompt,
        "Your part: Builder.\n\nDo the thing."
    );
    assert_eq!(s.steps_started(), [(id, agent.id)]);
}

#[tokio::test]
async fn a_step_slug_is_cut_to_48_and_numbered_when_taken() {
    let s = StepWorld::new().await;
    let parent_slug = "show-every-applicant-s-hometown-on-a-map";
    assert_eq!(parent_slug.len(), 40);
    let parent = s.complete_intent_as(&[], parent_slug).await;
    s.keep_flow(flow_runs::flow(
        vec![flow_runs::trigger("t"), flow_runs::agent("a")],
        vec![flow_runs::seq("t", "a")],
    ))
    .await;
    s.runs.start(parent, s.request("demo")).await.must();
    let run_id = s.run_of(parent).await;
    let make = |step: &str| NewStepIntent {
        parent,
        run_id,
        step_id: step.into(),
        role: "Builder".into(),
        program: AgentProgram::ClaudeCode,
        base_branch: format!("intent/{parent_slug}"),
    };
    let first =
        s.fx.intents
            .make_step_intent(make("Review the API"))
            .await
            .must();
    // 48 in all: the step's part whole (14), `--`, and the intent's cut to 32, its
    // trailing hyphen trimmed.
    assert_eq!(
        first.slug,
        "show-every-applicant-s-hometown--review-the-api"
    );
    assert!(first.slug.len() <= 48);
    let second =
        s.fx.intents
            .make_step_intent(make("Review the API"))
            .await
            .must();
    assert_eq!(
        second.slug,
        "show-every-applicant-s-hometown--review-the-ap-2"
    );
    let empty = s.fx.intents.make_step_intent(make("!!!")).await.must();
    assert_eq!(empty.slug, "show-every-applicant-s-hometown-on-a-map--step");
    let long =
        s.fx.intents
            .make_step_intent(make("a step id far longer than twenty four"))
            .await
            .must();
    // The step's part cut to 24, and the intent's to what is left of 48.
    assert_eq!(
        long.slug,
        "show-every-applicant-s--a-step-id-far-longer-tha"
    );
}

#[tokio::test]
async fn a_step_intent_s_branch_takes_the_suffix_when_taken() {
    let (s, _parent, id) = sent_world(&[]).await;
    scratch_git(&s.web.path, &["branch", "intent/show-hometowns--a", "main"]);
    s.turn("Done.");
    s.fx.intents.send_step(id).await.must();
    let branch = s.git_in_copy(id, "shop-web", &["rev-parse", "--abbrev-ref", "HEAD"]);
    let suffix = branch
        .strip_prefix("intent/show-hometowns--a-")
        .unwrap_or_else(|| panic!("the branch took no suffix: {branch}"));
    assert_eq!(suffix, &id.0.simple().to_string()[..6]);
}

#[tokio::test]
async fn a_step_intent_waits_queued_until_its_seam_is_set() {
    let s = StepWorld::new().await;
    let parent = s.started_parent(&[]).await;
    let id = s.step_intent(parent, "a").await;
    let queued = s.fx.intents.send_step(id).await.must();
    assert_eq!(
        (
            queued.state,
            queued.last_start_error.clone(),
            queued.agent_id
        ),
        (IntentState::Queued, None, None)
    );
    let scheduler = s.scheduler();
    scheduler.run_pass().await;
    assert_eq!(s.fx.intents.get(id).await.must().state, IntentState::Queued);
    s.turn("Done.");
    s.stub_steps();
    scheduler.run_pass().await;
    let sent = s.fx.intents.get(id).await.must();
    assert_eq!(sent.state, IntentState::Sent);
    assert_eq!(s.steps_started(), [(id, sent.agent_id.must())]);
}

#[tokio::test]
async fn a_withdrawn_brief_puts_it_back_complete_and_makes_nothing() {
    let (s, _parent, id) = sent_world(&[]).await;
    s.stub_withdraws(true);
    let answered = s.fx.intents.send_step(id).await.must();
    assert_eq!(
        (
            answered.state,
            answered.last_start_error.clone(),
            answered.agent_id
        ),
        (IntentState::Complete, None, None)
    );
    let stored = s.fx.intents.get(id).await.must();
    assert_eq!(
        (stored.state, stored.last_start_error),
        (IntentState::Complete, None)
    );
    assert!(!there(&s.unit_folder(id)), "no copy folder was made");
    let agents = s.fx.store.list_agents(true).await.must();
    assert!(
        agents.iter().all(|a| a.intent_id != Some(id)),
        "no agent was made"
    );
    assert!(s.steps_started().is_empty() && s.steps_failed().is_empty());
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_failed_start_is_told_and_never_retried_by_the_queue() {
    let s = StepWorld::new().await;
    let parent = s.started_parent(&[]).await;
    let run_id = s.run_of(parent).await;
    let id =
        s.fx.intents
            .make_step_intent(NewStepIntent {
                parent,
                run_id,
                step_id: "a".into(),
                role: "Builder".into(),
                program: AgentProgram::ClaudeCode,
                base_branch: "intent/gone".into(),
            })
            .await
            .must()
            .id;
    s.stub_steps();
    assert!(s.fx.intents.send_step(id).await.is_err());
    let failed = s.fx.intents.get(id).await.must();
    assert_eq!(failed.state, IntentState::Complete);
    let sentence = failed.last_start_error.clone().must();
    assert_eq!(s.steps_failed(), [(id, sentence)]);
    let scheduler = s.scheduler();
    scheduler.run_pass().await;
    scheduler.run_pass().await;
    assert_eq!(
        s.fx.intents.get(id).await.must().state,
        IntentState::Complete
    );
    assert_eq!(s.steps_failed().len(), 1, "the queue tried it no more");
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn the_brief_s_model_and_effort_reach_the_first_turn() {
    let (s, _parent, id) = sent_world(&[]).await;
    s.stub_model(Some("claude-sonnet-4-6"), Some(Effort::High));
    s.turn("Done.");
    let sent = s.fx.intents.send_step(id).await.must();
    let first = s.fx.first_request().await;
    assert_eq!(
        (first.model.as_deref(), first.effort),
        (Some("claude-sonnet-4-6"), Some(Effort::High))
    );
    let agent =
        s.fx.store
            .get_agent(sent.agent_id.must())
            .await
            .must()
            .must();
    assert_eq!(agent.model.as_deref(), Some("claude-sonnet-4-6"));
}

#[tokio::test]
async fn a_closed_agent_is_let_go_and_the_step_intent_sent_again() {
    let (s, _parent, id) = sent_world(&["shop-api"]).await;
    s.turn("Done.");
    let first = s.fx.intents.send_step(id).await.must().agent_id.must();
    turn_ended(&s, first).await;
    let folder = s.copy(id, "shop-web");
    let worktrees = scratch_git(&s.web.path, &["worktree", "list", "--porcelain"]);
    s.fx.agents.close_agent(first).await.must();
    let second_message = MessageId::new();
    s.stub_message_id(second_message);
    s.turn("Again.");
    let again = s.fx.intents.send_step(id).await.must();
    let second = again.agent_id.must();
    assert_ne!(second, first);
    assert_eq!(again.state, IntentState::Sent);
    assert!(folder.is_dir(), "the copy is the one the first agent had");
    assert_eq!(
        scratch_git(&s.web.path, &["worktree", "list", "--porcelain"]),
        worktrees,
        "no new worktree was made"
    );
    let rows = s.fx.store.copies_of_unit(UnitKey::Intent(id)).await.must();
    assert_eq!(rows.len(), 2);
    assert!(
        s.fx.store
            .unit_worked_in_sandbox_or_container(UnitKey::Intent(id))
            .await
            .must(),
        "the rows are still marked as cut with nothing of the repository run"
    );
    assert!(s
        .fx
        .store
        .branch_worked_in_sandbox_or_container(s.web.id, "intent/show-hometowns--a")
        .await
        .must());
    let messages = s.fx.store.list_messages(second, 0, 100).await.must();
    let user = messages.iter().find(|m| m.role == Role::User).must();
    assert_eq!(user.id, second_message);
    assert_eq!(s.steps_started(), [(id, first), (id, second)]);
}

#[tokio::test]
async fn a_start_cut_short_is_adopted_and_its_turn_sent_once() {
    let (s, _parent, id) = sent_world(&[]).await;
    s.turn("Done.");
    s.fx.intents.set_after_agent_hook(Some(Arc::new(|_| {
        Box::pin(std::future::pending::<()>()) as futures::future::BoxFuture<'static, ()>
    })));
    let intents = s.fx.intents.clone();
    let held = tokio::spawn(async move { intents.send_step(id).await });
    // The start made its agent and sent its first message, then stopped there.
    let agent = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let open = s.fx.store.list_agents(false).await.must();
            if let Some(agent) = open.into_iter().find(|a| a.intent_id == Some(id)) {
                if !s.fx.harness.requests().is_empty() {
                    return agent;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the start made no agent within 10 s"));
    turn_ended(&s, agent.id).await;
    assert!(!held.is_finished());
    // The daemon made again over the same store.
    let again = s.services_again();
    let steps: Arc<dyn helmsmith_runtime::intents::FlowSteps> = s.stub.clone();
    again.set_flow_steps(Some(steps));
    assert_eq!(again.get(id).await.must().state, IntentState::Complete);
    let adopted = again.send_step(id).await.must();
    assert_eq!(
        (adopted.state, adopted.agent_id),
        (IntentState::Sent, Some(agent.id))
    );
    assert_eq!(s.fx.harness.requests().len(), 1, "the turn was sent once");
    assert_eq!(s.steps_started(), [(id, agent.id)]);
    assert!(matches!(
        again.send_step(id).await,
        Err(IntentError::InvalidState { .. })
    ));
    assert_eq!(s.fx.harness.requests().len(), 1);
    held.abort();
}

#[tokio::test]
async fn send_step_refuses_a_step_intent_whose_agent_is_open() {
    let (s, _parent, id) = sent_world(&[]).await;
    s.turn("Done.");
    s.fx.intents.send_step(id).await.must();
    assert!(matches!(
        s.fx.intents.send_step(id).await,
        Err(IntentError::InvalidState { .. })
    ));
}

#[tokio::test]
async fn a_step_intent_started_after_a_sandbox_default_was_set_is_refused() {
    for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
        let (s, _parent, id) = sent_world(&[]).await;
        let mut defaults = s.fx.store.agent_defaults().await.must();
        defaults.isolation.sandbox.default = Some(kind);
        s.fx.store
            .set_setting(helmsmith_kernel::store::AGENT_DEFAULTS_KEY, &defaults)
            .await
            .must();
        let refused = s.fx.intents.send_step(id).await;
        assert!(
            matches!(refused, Err(IntentError::FlowIsolation(_))),
            "{kind:?}"
        );
        let sentence = IntentError::FlowIsolation(kind.label()).to_string();
        let stored = s.fx.intents.get(id).await.must();
        assert_eq!(
            (stored.state, stored.last_start_error.clone()),
            (IntentState::Complete, Some(sentence.clone()))
        );
        assert_eq!(s.steps_failed(), [(id, sentence)]);
        assert!(!there(&s.unit_folder(id)), "no copy was made");
        let agents = s.fx.store.list_agents(true).await.must();
        assert!(
            agents.iter().all(|a| a.intent_id != Some(id)),
            "no agent was made"
        );
    }
}

#[tokio::test]
async fn a_step_copy_is_checked_out_with_no_hook_of_the_repository() {
    let (s, parent, id) = sent_world(&[]).await;
    let marks = s.fx.tmp.path().join("marks");
    std::fs::create_dir_all(&marks).must();
    let hook = s.web.path.join(".git/hooks/post-checkout");
    helmsmith_test_support::shell_script(
        &hook,
        &format!("touch '{}'", marks.join("post-checkout").display()),
    );
    scratch_git(
        &s.web.path,
        &[
            "config",
            "filter.planted.smudge",
            &format!("sh -c 'touch {}; cat'", marks.join("smudge").display()),
        ],
    );
    // The run's branch holds the attribute, as another step agent could have written it.
    let run_copy = s.copy(parent, "shop-web");
    std::fs::write(run_copy.join(".gitattributes"), "* filter=planted\n").must();
    std::fs::write(run_copy.join("page.txt"), "a page\n").must();
    scratch_git(&run_copy, &["add", "--", ".gitattributes", "page.txt"]);
    scratch_git(&run_copy, &["commit", "-q", "-m", "attributes"]);
    // Positive control: a checkout of the run's branch by the test's own git runs both.
    let control = s.fx.tmp.path().join("control");
    scratch_git(
        &s.web.path,
        &[
            "worktree",
            "add",
            "--detach",
            &control.display().to_string(),
            "intent/show-hometowns",
        ],
    );
    assert!(marks.join("post-checkout").exists() && marks.join("smudge").exists());
    scratch_git(
        &s.web.path,
        &[
            "worktree",
            "remove",
            "--force",
            &control.display().to_string(),
        ],
    );
    std::fs::remove_file(marks.join("post-checkout")).must();
    std::fs::remove_file(marks.join("smudge")).must();
    s.turn("Done.");
    s.fx.intents.send_step(id).await.must();
    assert!(s.exists_in_copy(id, "shop-web", "page.txt"));
    assert!(!marks.join("post-checkout").exists(), "the hook ran");
    assert!(!marks.join("smudge").exists(), "the filter ran");
}

#[tokio::test]
async fn withdraw_takes_a_queued_step_intent_out_of_the_queue() {
    let (s, _parent, id) = sent_world(&[]).await;
    s.fx.intents
        .set_agent_defaults(AgentDefaults {
            queue_limit: Some(1),
            ..AgentDefaults::default()
        })
        .await
        .must();
    // Another agent's turn holds the one slot.
    s.fx.harness.pending_turn();
    let other = s.fx.agents.create_agent(s.web.id).await.must();
    s.fx.agents.send_message(other.id, "go".into()).await.must();
    s.fx.first_request().await;
    let queued = s.fx.intents.send_step(id).await.must();
    assert_eq!(queued.state, IntentState::Queued);
    let withdrawn = s.fx.intents.withdraw_step(id).await.must();
    assert_eq!(withdrawn.state, IntentState::Complete);
    s.fx.harness.end_pending_turn(vec![HarnessEvent::Failed {
        message: "ended".into(),
    }]);
    turn_ended(&s, other.id).await;
    s.scheduler().run_pass().await;
    assert_eq!(
        s.fx.intents.get(id).await.must().state,
        IntentState::Complete
    );
    assert_eq!(s.fx.harness.requests().len(), 1, "no step turn was started");
}

/// Each person's change of a step intent, answered `made_by_flow`.
async fn refusals(s: &StepWorld, id: IntentId) -> Vec<(&'static str, Result<(), IntentError>)> {
    let i = &s.fx.intents;
    let item = ItemId::new();
    let q = helmsmith_protocol::ids::QuestionId::new();
    let drop_ok = |r: Result<helmsmith_protocol::intent::Intent, IntentError>| r.map(|_| ());
    vec![
        ("update", drop_ok(i.update(id, Patch::default()).await)),
        (
            "set_program",
            drop_ok(i.set_program(id, Some(AgentProgram::Agy)).await),
        ),
        (
            "review",
            drop_ok(i.review(id, item, ReviewAction::Accept).await),
        ),
        ("answer", drop_ok(i.answer(id, q, AnswerInput::Skip).await)),
        ("retry_polish", drop_ok(i.retry_polish(id).await)),
        ("send", drop_ok(i.send(id).await)),
        ("start", drop_ok(i.start(id).await)),
        ("resolve", drop_ok(i.resolve(id).await)),
    ]
}

#[tokio::test]
async fn the_person_cannot_change_a_step_intent() {
    let (s, _parent, id) = sent_world(&[]).await;
    let before = s.fx.intents.get(id).await.must();
    for (what, refused) in refusals(&s, id).await {
        match refused {
            Err(e @ IntentError::MadeByFlow { .. }) => {
                assert_eq!(e.to_string(), MADE_BY_DEMO, "{what}");
                assert_eq!(e.status_and_code().1, "made_by_flow", "{what}");
            }
            other => panic!("{what} was not refused as made by a flow: {other:?}"),
        }
    }
    s.keep_flow(flow_runs::flow(
        vec![flow_runs::trigger("t"), flow_runs::agent("a")],
        vec![flow_runs::seq("t", "a")],
    ))
    .await;
    match s.runs.start(id, s.request("demo")).await {
        Err(FlowRunError::Intent(e @ IntentError::MadeByFlow { .. })) => {
            assert_eq!(e.to_string(), MADE_BY_DEMO);
        }
        other => panic!("a flow start was not refused: {other:?}"),
    }
    assert_eq!(
        s.fx.intents.get(id).await.must(),
        before,
        "the intent is unchanged"
    );
    let app = app_with_runs(&s.start).await;
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/intents/{id}"),
        Some(json!({"title": "Another title"})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str(), body["message"].as_str()),
        (409, Some("made_by_flow"), Some(MADE_BY_DEMO))
    );
    // With the run's row unreadable, the sentence names no flow.
    let run =
        s.fx.intents
            .get(id)
            .await
            .must()
            .flow_step_origin()
            .must()
            .run_id;
    sqlx::query("UPDATE flow_runs SET flow_id = x'00ff' WHERE id = ?")
        .bind(run.to_string())
        .execute(s.fx.store.writer())
        .await
        .must();
    let refused = s.fx.intents.update(id, Patch::default()).await;
    assert_eq!(
        refused.map(|_| ()).map_err(|e| e.to_string()),
        Err("This intent was made by a flow. Change the flow, not this intent.".to_owned())
    );
}

#[tokio::test]
async fn a_step_intent_cannot_be_a_dependency() {
    let (s, _parent, id) = sent_world(&[]).await;
    let other = s.complete_intent_as(&[], "other-work").await;
    let mut row = s.fx.store.get_intent(other).await.must().must();
    let item = Item {
        id: ItemId::new(),
        text: "the step".into(),
        status: ItemStatus::Pending,
        edited: false,
        intent_ref: Some(id),
        fixed: false,
    };
    let item_id = item.id;
    row.content.depends_on.push(item);
    s.fx.store.save_intent(&row).await.must();
    let refused =
        s.fx.intents
            .review(other, item_id, ReviewAction::Accept)
            .await;
    match refused {
        Err(e @ IntentError::Invalid(_)) => assert_eq!(
            e.to_string(),
            "an intent made by a flow cannot be a dependency"
        ),
        other => panic!("the dependency was not refused: {other:?}"),
    }
}

#[tokio::test]
async fn resolve_step_resolves_from_any_state() {
    // Complete.
    let (s, _parent, id) = sent_world(&[]).await;
    let resolved = s.fx.intents.resolve_step(id).await.must();
    assert_eq!(resolved.state, IntentState::Resolved);
    // Queued: no seam, so it waits.
    let s = StepWorld::new().await;
    let parent = s.started_parent(&[]).await;
    let id = s.step_intent(parent, "a").await;
    assert_eq!(
        s.fx.intents.send_step(id).await.must().state,
        IntentState::Queued
    );
    assert_eq!(
        s.fx.intents.resolve_step(id).await.must().state,
        IntentState::Resolved
    );
    // Sent: its copies stay.
    let (s, _parent, id) = sent_world(&[]).await;
    s.turn("Done.");
    let agent = s.fx.intents.send_step(id).await.must().agent_id.must();
    turn_ended(&s, agent).await;
    assert_eq!(
        s.fx.intents.resolve_step(id).await.must().state,
        IntentState::Resolved
    );
    assert!(s.copy(id, "shop-web").is_dir(), "no copy was removed");
    let rows = s.fx.store.copies_of_unit(UnitKey::Intent(id)).await.must();
    assert!(rows.iter().all(|row| row.removed_at.is_none()));
    let _ = s.fx.store.list_messages(agent, 0, 1).await.must();
}
