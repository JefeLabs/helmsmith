//! The agent service's tests that need the intents: those that store an
//! intent, start one through the intents' service, or read what the
//! intents read. They run over the agent service's own test world, whose
//! coordinator reads the store's agents and intents.

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::http::StatusCode;
use chrono::Utc;
use futures::stream::BoxStream;
use futures::FutureExt;
use helmsmith_protocol::agent::{AddSourceControl, Agent, AgentCopy, Isolation};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::{Intent, IntentState, IntentVersion, VersionAuthor};
use helmsmith_protocol::sandbox::SandboxKind;
use tokio::sync::Notify;

use crate::agents::rows::agents::AgentRows;
use crate::agents::rows::working_copies::WorkingCopyRows;
use crate::intents::rows::intents::{repository_users, IntentRows};
use crate::intents::{IntentService, IntentServiceConfig};
use crate::repositories::rows::repos::RepoRows;
use crate::service::fixtures::*;
use crate::service::{AgentService, CreateAgentOptions, ServiceError, Slot};
use crate::store::Store;
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_contracts::agent::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};

async fn fixture(turns: Vec<Vec<HarnessEvent>>) -> Fx {
    fixture_with(FakeHarness::scripted(turns), NEVER_QUIET, repository_users).await
}

async fn insert_intent(store: &Store, intent: &Intent) {
    let first = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    store.insert_intent(intent, &first).await.unwrap();
}

/// The agents-only reads the service's own tests use answer for intents only
/// while the store holds none: once it holds one, a read of the intents
/// panics instead of answering as if there were none.
#[tokio::test]
async fn the_agents_only_reads_refuse_a_store_that_holds_an_intent() {
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        NEVER_QUIET,
        agents_only_users,
    )
    .await;
    let intent = intent_in(fx.repo.id, "stored", IntentState::Queued, true);
    let users = fx.repo_coord.users();
    assert_eq!(users.get_intent(intent.id).await.unwrap(), None);
    assert!(!users
        .has_open_feedback_intent_in_repo(fx.repo.id)
        .await
        .unwrap());
    insert_intent(&fx.store, &intent).await;
    let reads = [
        AssertUnwindSafe(users.get_intent(intent.id).map(|_| ()))
            .catch_unwind()
            .await,
        AssertUnwindSafe(
            users
                .has_open_feedback_intent_in_repo(fx.repo.id)
                .map(|_| ()),
        )
        .catch_unwind()
        .await,
    ];
    for read in reads {
        let panicked = read.err();
        let said = panicked.as_ref().and_then(|p| p.downcast_ref::<String>());
        assert_eq!(said.map(String::as_str), Some(STORES_INTENTS));
    }
}

#[tokio::test]
async fn source_control_stays_on_while_a_feedback_intent_is_unresolved() {
    let fx = fixture(vec![]).await;
    // An intent the user wrote does not hold it; one Feedback made does.
    let own = intent_in(fx.repo.id, "own", IntentState::Queued, false);
    insert_intent(&fx.store, &own).await;
    let mut fed = intent_in(fx.repo.id, "fed", IntentState::Complete, true);
    insert_intent(&fx.store, &fed).await;
    assert!(matches!(
        fx.svc.set_source_control(fx.repo.id, false).await,
        Err(ServiceError::FeedbackIntentsOpen)
    ));
    assert!(!fx
        .store
        .get_repo(fx.repo.id)
        .await
        .unwrap()
        .unwrap()
        .is_plain());

    fed.state = IntentState::Resolved;
    fed.resolved_at = Some(Utc::now());
    fx.store.save_intent(&fed).await.unwrap();
    let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();
    assert_eq!(off.source_control, None);
}

#[tokio::test]
async fn an_intent_from_a_record_does_not_hold_source_control_on() {
    use helmsmith_protocol::intent::IntentOrigin;
    use helmsmith_protocol::plugin::RecordRef;

    let fx = fixture(vec![]).await;
    // Nothing of a record is on a branch of the repository.
    let mut from_record = intent_in(fx.repo.id, "record", IntentState::Complete, false);
    from_record.origin = Some(IntentOrigin::Record(RecordRef {
        plugin_id: "github".into(),
        resource: "issue".into(),
        id: "github.com/octo/alpha#7".into(),
    }));
    insert_intent(&fx.store, &from_record).await;

    let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();

    assert_eq!(off.source_control, None);
    assert!(fx
        .store
        .get_repo(fx.repo.id)
        .await
        .unwrap()
        .unwrap()
        .is_plain());
}

/// `agent`'s working copies as a read of its row, saved now, gives them.
async fn copies_read_back(fx: &Fx, agent: &Agent) -> Vec<AgentCopy> {
    if let Err(e) = fx.store.insert_agent(agent).await {
        panic!("the agent was not saved: {e:?}");
    }
    fx.agent(agent.id).await.working_copies
}

/// An intent of `fx`'s repository whose base branch is `release`, saved.
async fn intent_on_release(fx: &Fx) -> IntentId {
    let mut intent = intent_in(fx.repo.id, "ship", IntentState::Queued, false);
    intent.base_branch = Some("release".into());
    insert_intent(&fx.store, &intent).await;
    intent.id
}

#[tokio::test]
async fn a_container_agent_answered_from_its_row_is_answered_as_a_read_gives_it() {
    let fx = fixture(vec![]).await;
    let release = intent_on_release(&fx).await;
    let mut no_base = intent_in(fx.repo.id, "plain", IntentState::Queued, false);
    no_base.base_branch = None;
    insert_intent(&fx.store, &no_base).await;

    // What the container creator answers when the read-back fails: the copy built from the
    // repository and the intent's base the start was given.
    for (intent_id, intent_base) in [
        (None, None),
        (Some(release), Some("release")),
        (Some(no_base.id), None),
    ] {
        let id = AgentId::new();
        let agent = Agent {
            id,
            isolation: Isolation::Container,
            worktree_path: fx.paths.home.join("containers").join(id.to_string()),
            intent_id,
            ..agent_with_no_set(&fx.repo, PathBuf::new())
        };

        let answered = copy_with_base(&fx.repo, &agent, intent_base);

        assert_eq!(vec![answered], copies_read_back(&fx, &agent).await);
    }
}

#[tokio::test]
async fn a_sandboxed_agent_answered_from_its_row_is_answered_as_a_read_gives_it() {
    use helmsmith_protocol::sandbox::AgentSandbox;
    let fx = fixture(vec![]).await;
    let release = intent_on_release(&fx).await;
    let notes_dir = fx.tmp.path().join("notes");
    std::fs::create_dir(&notes_dir).unwrap();
    let notes = fx
        .svc
        .add_repo(&notes_dir, AddSourceControl::None)
        .await
        .unwrap();
    let boxed = Some(AgentSandbox {
        provider: SandboxKind::StrandsBox,
        policy: None,
    });
    let worktree = fx.paths.repo_worktrees_dir(&fx.repo).join("mercury");
    let on_release = CreateAgentOptions {
        intent_id: Some(release),
        base: Some("release".into()),
        ..Default::default()
    };

    // What the sandbox creator answers when the read-back fails: the copy built from the
    // repository it read and the options it was given.
    for (repo, agent, opts) in [
        (
            &fx.repo,
            Agent {
                sandbox: boxed,
                ..agent_with_no_set(&fx.repo, worktree.clone())
            },
            CreateAgentOptions::default(),
        ),
        (
            &fx.repo,
            Agent {
                sandbox: boxed,
                intent_id: Some(release),
                ..agent_with_no_set(&fx.repo, worktree.clone())
            },
            on_release,
        ),
        (
            &notes,
            Agent {
                sandbox: boxed,
                isolation: Isolation::Folder,
                branch: None,
                ..agent_with_no_set(&notes, notes.path.clone())
            },
            CreateAgentOptions::default(),
        ),
    ] {
        let answered = own_copy(repo, &agent, &opts);

        assert_eq!(vec![answered], copies_read_back(&fx, &agent).await);
    }
}

#[tokio::test]
async fn a_live_copy_left_in_a_sandbox_is_answered_and_never_named_in_the_brief() {
    // A closed agent of the intent left other-repo's copy in its sandbox: a live row of the
    // unit with no folder here, of a repository the intent does not name.
    let fx = fixture(vec![]).await;
    let other = other_repo(&fx).await;
    let intent = intent_in(fx.repo.id, "fix-login", IntentState::Complete, false);
    insert_intent(&fx.store, &intent).await;
    let earlier = Agent {
        intent_id: Some(intent.id),
        has_set: true,
        ..agent_with_no_set(&fx.repo, fx.tmp.path().join("sandboxed"))
    };
    let left = crate::agents::rows::working_copies::NewCopy {
        id: helmsmith_protocol::ids::WorkingCopyId::new(),
        repo_id: other.id,
        name: "other-repo".into(),
        path: None,
        branch: "intent/fix-login".into(),
        base: "main".into(),
        git_entry: None,
        ord: 0,
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    };
    fx.store
        .insert_agent_with_copies(&earlier, None, &[left], &[])
        .await
        .unwrap();
    fx.store.close_agent(earlier.id, Utc::now()).await.unwrap();

    let plan = fx
        .svc
        .plan_intent_set(&intent, &fx.repo, None, false)
        .await
        .unwrap();

    // Answered when the agent cannot be read back, as a read gives the unit's live copies.
    let answered = copies_once_saved(&plan, &[]);
    assert!(
        answered.iter().any(|copy| copy.name == "other-repo"),
        "{answered:?}"
    );
    // Never named in the brief as a folder beside the agent's own.
    let brief = plan.brief("intent/fix-login");
    assert!(
        brief.copies.iter().all(|copy| copy.name != "other-repo"),
        "the brief names a copy with no folder here"
    );
}

/// Tells that a turn of agent `id` ended: the event the close of a failed
/// start's agent waits for.
async fn tell_a_turn_ended(fx: &Fx, id: AgentId) {
    fx.bus.publish(EventKind::AgentUpdated(fx.agent(id).await));
}

// The close of the agent of a failed start waits for a sandbox's clearing up
// of the agent as it waits for a turn: it neither gives up nor reports an
// error, and it closes the agent once the clearing up is over.
#[tokio::test]
async fn the_close_after_a_turn_waits_for_a_sandbox_s_clearing_up() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let held = fx.svc.reserve(agent.id, Slot::Cleaning).unwrap();
    let waiting = tokio::spawn(crate::intents::close_after_turn(
        fx.svc.clone(),
        agent.id,
        fx.live(),
        fx.tasks.child_token(),
    ));
    // A turn's end is told; the close is tried and refused for the clearing up.
    tell_a_turn_ended(&fx, agent.id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !waiting.is_finished(),
        "the close gave up on the clearing up"
    );
    assert!(fx.agent(agent.id).await.closed_at.is_none());
    drop(held);
    tell_a_turn_ended(&fx, agent.id).await;
    let done = tokio::time::timeout(TURN_TIMEOUT, waiting).await;
    assert!(done.is_ok(), "the close never came");
    assert!(fx.agent(agent.id).await.closed_at.is_some());
}

// The close of a failed start's agent, refused for a clearing up, is left to
// the background, which closes the agent when the clearing up is over.
#[tokio::test]
async fn a_failed_start_s_agent_held_by_a_clearing_up_is_closed_in_the_background() {
    use crate::intents::{IntentService, IntentServiceConfig};
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let intents = IntentService::new(IntentServiceConfig {
        store: fx.store.clone(),
        bus: fx.bus.clone(),
        harness: Arc::new(fx.harness.clone()),
        agents: fx.svc.clone(),
        paths: fx.paths.clone(),
        kicker: None,
        tasks: fx.tasks.clone(),
    });
    let held = fx.svc.reserve(agent.id, Slot::Cleaning).unwrap();
    intents.discard_agent(agent.id).await;
    assert!(fx.agent(agent.id).await.closed_at.is_none());
    drop(held);
    let closed = tokio::time::timeout(TURN_TIMEOUT, async {
        while fx.agent(agent.id).await.closed_at.is_none() {
            tell_a_turn_ended(&fx, agent.id).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the agent was never closed");
}

// The close of a failed start's agent, refused while a person works in it in CLI, is
// left to the background without a refusal logged, and comes once CLI's end is told.
#[tokio::test]
async fn the_agent_of_a_failed_start_in_cli_is_closed_after_it() {
    use crate::intents::{IntentService, IntentServiceConfig};
    use helmsmith_kernel::test_log::Log;
    let (log, _capturing) = Log::capture();
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let intents = IntentService::new(IntentServiceConfig {
        store: fx.store.clone(),
        bus: fx.bus.clone(),
        harness: Arc::new(fx.harness.clone()),
        agents: fx.svc.clone(),
        paths: fx.paths.clone(),
        kicker: None,
        tasks: fx.tasks.clone(),
    });
    let held = fx.svc.reserve_cli(agent.id, "Mercury").unwrap();
    intents.discard_agent(agent.id).await;
    assert!(fx.agent(agent.id).await.closed_at.is_none());
    assert!(
        log.lines("could not close the agent of a failed start")
            .is_empty(),
        "a refusal was logged"
    );
    assert_eq!(
        log.lines("the agent of a failed start is busy").len(),
        1,
        "the close was not left to the background"
    );
    // CLI's end lets the agent go, then tells it on the bus.
    drop(held);
    let closed = tokio::time::timeout(TURN_TIMEOUT, async {
        while fx.agent(agent.id).await.closed_at.is_none() {
            tell_a_turn_ended(&fx, agent.id).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the agent was never closed");
}

// A solo routine's agent that a person works in in CLI waits for that person, and is no
// turn in flight.
#[tokio::test]
async fn a_solo_routine_s_agent_in_cli_waits_for_its_person() {
    use crate::intents::{IntentService, IntentServiceConfig};
    use crate::routine_runs::RuntimeSoloRuns;
    use helmsmith_routines_service::run::ports::SoloRuns;
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let intents = IntentService::new(IntentServiceConfig {
        store: fx.store.clone(),
        bus: fx.bus.clone(),
        harness: Arc::new(fx.harness.clone()),
        agents: fx.svc.clone(),
        paths: fx.paths.clone(),
        kicker: None,
        tasks: fx.tasks.clone(),
    });
    let solo = RuntimeSoloRuns {
        intents,
        agents: fx.svc.clone(),
        store: fx.store.clone(),
    };
    assert!(!solo.waits_for_person(agent.id));
    let held = fx.svc.reserve_cli(agent.id, "Mercury").unwrap();
    assert!(solo.waits_for_person(agent.id));
    assert!(!solo.turn_in_flight(agent.id));
    drop(held);
    assert!(!solo.waits_for_person(agent.id));
}

#[test]
fn a_program_that_cannot_run_is_logged_by_class() {
    use crate::intents::IntentError;
    // The sentence of a flag's file that is gone names that file.
    let refused = ServiceError::ProgramUnavailable(
            "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, which the \
             daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.".into());
    assert_eq!(refused.logged(), "the program cannot run here");
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "program_unavailable")
    );
    assert_eq!(
        IntentError::from(refused).logged(),
        "the program cannot run here"
    );
    // An intent's own refusal is logged by its class too.
    let start = IntentError::ProgramUnavailable(
        "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev."
            .into(),
    );
    assert_eq!(start.logged(), "the program cannot run here");
}

#[test]
fn a_push_credential_that_does_not_resolve_is_answered_with_its_sentence_and_logged_by_class() {
    use crate::intents::IntentError;
    let sentence = "the push credential could not be put together: container_git.token (its \
                    command failed (exit status 3)). See Settings, Secrets.";
    let refused = ServiceError::PushCredentialUnresolved(sentence.into());
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "agent_env_unresolved")
    );
    assert_eq!(refused.to_string(), sentence);
    assert_eq!(
        refused.logged(),
        "the push credential could not be put together"
    );
    // An intent's start keeps the sentence for the person and logs the class.
    let start = IntentError::from(refused);
    assert_eq!(
        start.logged(),
        "the push credential could not be put together"
    );
}

mod quiet_window {
    use helmsmith_protocol::intent::{CreateIntentRequest, SeedInput};

    use super::*;
    use crate::service::fixtures::quiet_window::*;

    /// A harness whose structured runs wait to be let go, so a polish pass
    /// is held inside its run.
    struct GatedPolish {
        inner: FakeHarness,
        reached: Arc<Notify>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl Harness for GatedPolish {
        async fn run_turn(
            &self,
            req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            self.inner.run_turn(req).await
        }

        async fn run_structured(
            &self,
            req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            self.reached.notify_one();
            self.release.notified().await;
            self.inner.run_structured(req).await
        }
    }

    fn intents_over(fx: &Fx, svc: &AgentService, harness: Arc<dyn Harness>) -> IntentService {
        IntentService::new(IntentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            harness,
            agents: svc.clone(),
            paths: fx.paths.clone(),
            kicker: None,
            tasks: fx.tasks.clone(),
        })
    }

    /// An after-environment hook that says it was reached and waits to be
    /// let go.
    fn hold_at_the_hook(intents: &IntentService) -> (Arc<Notify>, Arc<Notify>) {
        let reached = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let (said, waits) = (Arc::clone(&reached), Arc::clone(&release));
        intents.set_after_env_hook(Some(Arc::new(move |_id| {
            let (said, waits) = (Arc::clone(&said), Arc::clone(&waits));
            async move {
                said.notify_one();
                waits.notified().await;
            }
            .boxed()
        })));
        (reached, release)
    }

    async fn arrived(reached: &Notify) {
        let said = tokio::time::timeout(TURN_TIMEOUT, reached.notified()).await;
        assert!(said.is_ok(), "the start did not reach its hook in time");
    }

    #[tokio::test]
    async fn quiet_program_refuses_while_a_start_is_held_at_the_hook_and_succeeds_once_it_is_released(
    ) {
        let fx = fixture(vec![a_turn()]).await;
        let intents = intents_over(&fx, &fx.svc, Arc::new(fx.harness.clone()));
        let (reached, release) = hold_at_the_hook(&intents);
        let intent = intent_in(fx.repo.id, "held", IntentState::Complete, false);
        insert_intent(&fx.store, &intent).await;
        let sending = {
            let (intents, id) = (intents.clone(), intent.id);
            tokio::spawn(async move { intents.send(id).await })
        };
        arrived(&reached).await;

        // The start holds the gate: the window refuses and takes nothing.
        let refused = fx.svc.quiet_program(CLAUDE).await.err();
        assert!(
            matches!(refused, Some(ServiceError::TurnInProgress)),
            "{refused:?}"
        );
        assert!(fx.svc.reserved_agents().is_empty(), "none taken");

        release.notify_one();
        let sent = tokio::time::timeout(TURN_TIMEOUT, sending)
            .await
            .expect("the start did not end after its hook was released")
            .unwrap()
            .unwrap();
        let agent = sent.agent_id.expect("the start made its agent");
        until_released(&fx.svc, agent).await;
        // The start ended and so did its turn: now the window is given.
        fx.svc.quiet_program(CLAUDE).await.unwrap();
    }

    #[tokio::test]
    async fn an_intent_start_waits_at_a_closed_gate_and_runs_after_the_window() {
        let fx = fixture(vec![a_turn()]).await;
        let intents = intents_over(&fx, &fx.svc, Arc::new(fx.harness.clone()));
        let (reached, release) = hold_at_the_hook(&intents);
        let intent = intent_in(fx.repo.id, "waits", IntentState::Complete, false);
        insert_intent(&fx.store, &intent).await;
        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        let sending = {
            let (intents, id) = (intents.clone(), intent.id);
            tokio::spawn(async move { intents.send(id).await })
        };

        assert!(
            tokio::time::timeout(SHORT, reached.notified())
                .await
                .is_err(),
            "the start did not get past the gate"
        );
        assert!(fx.svc.reserved_agents().is_empty());
        assert!(fx.store.list_agents(false).await.unwrap().is_empty());

        drop(quiet);
        arrived(&reached).await;
        release.notify_one();
        let sent = tokio::time::timeout(TURN_TIMEOUT, sending)
            .await
            .expect("the start did not end after the window was given back")
            .unwrap()
            .unwrap();
        assert_eq!(sent.state, IntentState::Sent);
        until_released(&fx.svc, sent.agent_id.unwrap()).await;
    }

    #[tokio::test]
    async fn a_polish_pass_holds_the_gate_from_before_its_environment_until_its_run_ends() {
        let fx = fixture(vec![]).await;
        let source = CountingSource::default();
        let svc = fx.svc_with(
            Arc::new(fx.harness.clone()),
            fx.svc.limits(),
            None,
            Some(Arc::new(source.clone())),
        );
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        fx.harness
            .script_structured(vec![Err(HarnessError::Failed("not a polish".into()))]);
        let gated = GatedPolish {
            inner: fx.harness.clone(),
            reached: Arc::clone(&reached),
            release: Arc::clone(&release),
        };
        let intents = intents_over(&fx, &svc, Arc::new(gated));

        // A pass that begins in the window waits, and reads no environment.
        let quiet = svc.quiet_program(CLAUDE).await.unwrap();
        let request = CreateIntentRequest {
            repo_id: Some(fx.repo.id),
            kind: None,
            seed: SeedInput::Text("fix the thing".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        };
        intents.create(request).await.unwrap();
        assert!(
            tokio::time::timeout(SHORT, reached.notified())
                .await
                .is_err(),
            "the pass did not get past the gate"
        );
        assert_eq!(source.counts(), (0, 0));

        // Once the window is given it runs, and while its run is on, no
        // window is.
        drop(quiet);
        arrived(&reached).await;
        assert_eq!(source.counts().0, 1);
        let refused = svc.quiet_program(CLAUDE).await.err();
        assert!(
            matches!(refused, Some(ServiceError::TurnInProgress)),
            "{refused:?}"
        );
        release.notify_one();
        tokio::time::timeout(TURN_TIMEOUT, async {
            loop {
                match svc.quiet_program(CLAUDE).await {
                    Ok(_window) => break,
                    Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            }
        })
        .await
        .expect("the pass ended and gave the gate back");
    }
}

mod turn_modes {
    use helmsmith_protocol::agent::{Role, TurnMode};

    use super::*;
    use crate::service::fixtures::turn_modes::*;

    #[tokio::test]
    async fn an_intent_s_turns_stay_agent() {
        let fx = fixture(vec![reply("started")]).await;
        let intents = IntentService::new(IntentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            harness: Arc::new(fx.harness.clone()),
            agents: fx.svc.clone(),
            paths: fx.paths.clone(),
            kicker: None,
            tasks: fx.tasks.clone(),
        });
        let intent = intent_in(fx.repo.id, "stays-agent", IntentState::Complete, false);
        insert_intent(&fx.store, &intent).await;
        let mut rx = fx.live();
        let sent = intents.send(intent.id).await.unwrap();
        let agent = sent.agent_id.expect("the start made its agent");
        until_turn_ends(&mut rx, agent).await;
        assert_eq!(fx.harness.requests()[0].mode, TurnMode::Agent);
        assert_eq!(
            stored_modes(&fx, agent).await[0],
            (Role::User, Some(TurnMode::Agent)),
            "the brief is the person's message, kept as Agent"
        );
    }
}

mod parts {
    use helmsmith_protocol::agent::Role;
    use helmsmith_protocol::parts::PartKind;

    use super::*;
    use crate::agents::rows::messages::MessageRows;
    use crate::service::fixtures::parts::*;

    #[tokio::test]
    async fn parts_are_absent_from_polish_s_seed_and_the_intents_reads() {
        let fx = fixture(vec![a_turn_of_every_part()]).await;
        let (agent, _) = first_turn(&fx).await;
        let rows = rows(&fx, agent).await;
        let seed =
            crate::polish::seed_from_transcript(&rows, None, None, crate::polish::MAX_SEED_BYTES)
                .unwrap();
        assert_eq!(
            seed,
            "User: hi\n\nAssistant: Let me look.\n\nAssistant: Done."
        );
        let read = fx
            .store
            .list_messages_range(
                agent,
                None,
                None,
                Some(&[Role::User, Role::Assistant]),
                None,
            )
            .await
            .unwrap();
        let kinds: Vec<_> = read.iter().map(|m| m.kind).collect();
        assert_eq!(kinds, [Some(PartKind::Text); 3]);
    }
}
