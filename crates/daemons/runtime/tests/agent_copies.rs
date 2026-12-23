//! An agent's working copies and its session, as the store fills them on every read and the
//! creators answer them, and the changes route's answer of each copy. Git runs only in the
//! test's own repositories: the daemon's through `common::sets::daemon_git`.

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_contracts::agent::HarnessEvent;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentCopy, AgentState, Repo, SourceControl,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId, WorkSessionId, WorkingCopyId};
use helmsmith_protocol::intent::{CreateIntentRequest, Intent, SeedInput};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::working_copies::{NewCopy, WorkingCopyRows};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::intents::rows::intents::{repository_users, IntentRows};
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig, PolishRunner};
use helmsmith_runtime::paths::{Paths, UnitKey};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::service::{
    AgentService, AgentServiceConfig, CreateAgentOptions, ServiceError,
};
use helmsmith_runtime::store::{Store, StoreError};
use helmsmith_runtime::tasks::TaskScope;
use tempfile::TempDir;
use tokio::sync::broadcast;

use common::agent_row;

/// A polish runner that starts nothing: no intent here is polished.
struct NoPolish;

impl PolishRunner for NoPolish {
    fn start(&self, _id: IntentId, _pass: u8) {}
}

/// The service world of `intents.rs`' `build`, cut to what these tests use: a store, the
/// bus, the agents and the intents over a scratch home.
struct Fx {
    tmp: TempDir,
    store: Store,
    bus: EventBus,
    agents: AgentService,
    intents: IntentService,
}

async fn fx() -> Fx {
    fx_with(vec![]).await
}

/// [`fx`] whose harness plays `turns`, one for each turn in order; a turn past them fails.
async fn fx_with(turns: Vec<Vec<HarnessEvent>>) -> Fx {
    common::sets::daemon_git();
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e:?}"));
    let bus = EventBus::new(64);
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no home folders: {e:?}"));
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
    let harness = Arc::new(FakeHarness::scripted(turns));
    let agents = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: harness.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord,
        limits: None,
        programs: None,
        agent_env: None,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness,
        agents: agents.clone(),
        paths,
        kicker: None,
        tasks,
    })
    .with_polish_runner(Arc::new(NoPolish));
    Fx {
        tmp,
        store,
        bus,
        agents,
        intents,
    }
}

impl Fx {
    /// A git repository `<tmp>/<name>` on `main`, added with source control.
    async fn git_repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        common::init_repo(&dir);
        self.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e:?}"))
    }

    /// A plain folder `<tmp>/<name>`, added without source control.
    async fn plain_repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        self.agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("the folder was not added: {e:?}"))
    }

    /// A repository row `<tmp>/<name>` on `main`, stored with no folder on disk.
    async fn stored_repo(&self, name: &str) -> Repo {
        let repo = Repo {
            id: RepoId::new(),
            path: self.tmp.path().join(name),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: Utc::now(),
        };
        self.store
            .insert_repo(&repo)
            .await
            .unwrap_or_else(|e| panic!("the repository was not stored: {e:?}"));
        repo
    }

    /// Waits until no turn of agent `id` is in flight.
    async fn wait_turn_over(&self, id: AgentId) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.agents.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the turn did not end"));
    }
}

/// An intent of `repo_id`, made through the intents service.
async fn intent_on(fx: &Fx, repo_id: RepoId) -> Intent {
    fx.intents
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(repo_id),
            seed: SeedInput::Text("make it faster".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        })
        .await
        .unwrap_or_else(|e| panic!("the intent was not made: {e:?}"))
}

/// The next `agent_created` event's agent.
async fn next_agent_created(events: &mut broadcast::Receiver<Event>) -> Agent {
    let next = async {
        loop {
            match events.recv().await {
                Ok(Event {
                    kind: EventKind::AgentCreated(agent),
                    ..
                }) => return agent,
                Ok(_) => {}
                Err(e) => panic!("no agent_created: {e}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), next)
        .await
        .unwrap_or_else(|_| panic!("no agent_created within 5 s"))
}

/// The names of `copies`, in order.
fn names(copies: &[AgentCopy]) -> Vec<&str> {
    copies.iter().map(|copy| copy.name.as_str()).collect()
}

#[tokio::test]
async fn a_new_agent_without_an_intent_gets_a_session_of_its_own() {
    let fx = fx().await;
    let git_repo = fx.git_repo("shop-web").await;
    let plain_repo = fx.plain_repo("notes").await;

    let a = fx.agents.create_agent(git_repo.id).await.unwrap();
    let b = fx.agents.create_agent(plain_repo.id).await.unwrap();

    assert!(
        a.work_session_id.is_some() && b.work_session_id.is_some(),
        "{:?} {:?}",
        a.work_session_id,
        b.work_session_id
    );
    assert_ne!(a.work_session_id, b.work_session_id);
    for session in [a.work_session_id.unwrap(), b.work_session_id.unwrap()] {
        assert!(fx.store.get_work_session(session).await.unwrap().is_some());
    }
}

#[tokio::test]
async fn the_create_answer_the_event_and_a_read_agree() {
    let fx = fx().await;
    let git_repo = fx.git_repo("shop-web").await;
    let mut events = fx.bus.subscribe(None).unwrap().live;

    let made = fx.agents.create_agent(git_repo.id).await.unwrap();
    let created = next_agent_created(&mut events).await;
    let read = fx.store.get_agent(made.id).await.unwrap().unwrap();

    assert_eq!(made, created);
    assert_eq!(made, read);
    assert_eq!(
        read.working_copies,
        [AgentCopy {
            repo_id: git_repo.id,
            name: "shop-web".into(),
            branch: made.branch.clone(),
            base: Some("main".into()),
        }]
    );
    // A chat agent works in a set: here of the one repository there is.
    assert!(read.has_set);
}

#[tokio::test]
async fn a_folder_agent_answers_one_copy_with_no_base() {
    let fx = fx().await;
    let plain_repo = fx.plain_repo("notes").await;

    let a = fx.agents.create_agent(plain_repo.id).await.unwrap();

    assert_eq!(
        a.working_copies,
        [AgentCopy {
            repo_id: plain_repo.id,
            name: "notes".into(),
            branch: None,
            base: None,
        }]
    );
}

#[tokio::test]
async fn an_intent_agent_s_copy_counts_against_its_intent_s_base() {
    let fx = fx().await;
    let git_repo = fx.git_repo("shop-web").await;
    let mut intent = intent_on(&fx, git_repo.id).await;
    intent.base_branch = Some("release".into());
    fx.store.save_intent(&intent).await.unwrap();
    let agent = agent_row(&git_repo, Some(intent.id));

    fx.store
        .insert_agent_with_append(&agent, None)
        .await
        .unwrap();

    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    let bases: Vec<Option<&str>> = read
        .working_copies
        .iter()
        .map(|copy| copy.base.as_deref())
        .collect();
    assert_eq!(bases, [Some("release")]);
}

#[tokio::test]
async fn an_agent_with_a_set_answers_its_unit_s_live_copies_in_order() {
    let fx = fx().await;
    let web = fx.stored_repo("shop-web").await;
    let api = fx.stored_repo("shop-api").await;
    let meta = fx.stored_repo("shop-meta").await;
    let ws = WorkSessionId::new();
    let unit_dir = fx
        .tmp
        .path()
        .join(format!("worktrees/session-{ws}/worktree"));
    let agent = Agent {
        has_set: true,
        work_session_id: Some(ws),
        worktree_path: unit_dir.clone(),
        ..agent_row(&web, None)
    };
    let new_copy = |repo: &Repo, name: &str, ord: i64| NewCopy {
        id: WorkingCopyId::new(),
        repo_id: repo.id,
        name: name.into(),
        path: Some(unit_dir.join(name)),
        branch: "agent/mercury-1a2b3c4d".into(),
        base: "main".into(),
        git_entry: None,
        ord,
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    };
    let copies = [
        new_copy(&web, "shop-web", 0),
        new_copy(&api, "shop-api", 1),
        new_copy(&meta, "shop-meta", 2),
    ];

    fx.store
        .insert_agent_with_copies(&agent, None, &copies, &[])
        .await
        .unwrap();

    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(
        names(&read.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
    fx.store
        .mark_copies_removed(&[copies[1].id], Utc::now())
        .await
        .unwrap();
    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(names(&read.working_copies), ["shop-web", "shop-meta"]);
    assert_eq!(
        read.primary_copy_folder(),
        agent.worktree_path.join("shop-web")
    );
}

/// A copy of `repo` named for it, in `unit_dir`, for the insert tests below.
fn set_copy(unit_dir: &std::path::Path, repo: &Repo, name: &str) -> NewCopy {
    NewCopy {
        id: WorkingCopyId::new(),
        repo_id: repo.id,
        name: name.into(),
        path: Some(unit_dir.join(name)),
        branch: "agent/mercury-1a2b3c4d".into(),
        base: "main".into(),
        git_entry: None,
        ord: 0,
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    }
}

#[tokio::test]
async fn copies_of_an_agent_with_neither_an_intent_nor_a_session_are_refused_whole() {
    let fx = fx().await;
    let web = fx.stored_repo("shop-web").await;
    let agent = Agent {
        has_set: true,
        ..agent_row(&web, None)
    };
    let copy = set_copy(&fx.tmp.path().join("unit"), &web, "shop-web");

    let refused = fx
        .store
        .insert_agent_with_copies(&agent, None, &[copy], &[])
        .await;

    assert!(
        matches!(refused, Err(StoreError::Corrupt(_))),
        "copies with no unit are refused: {refused:?}"
    );
    assert_eq!(
        fx.store.get_agent(agent.id).await.unwrap(),
        None,
        "nothing is written"
    );
}

#[tokio::test]
async fn an_agent_s_insert_removes_the_copies_it_replaces_in_the_same_write() {
    let fx = fx().await;
    let web = fx.stored_repo("shop-web").await;
    let ws = WorkSessionId::new();
    let first = Agent {
        has_set: true,
        work_session_id: Some(ws),
        ..agent_row(&web, None)
    };
    let old = set_copy(&fx.tmp.path().join("first"), &web, "shop-web");
    fx.store
        .insert_agent_with_copies(&first, None, std::slice::from_ref(&old), &[])
        .await
        .unwrap();
    let second = Agent {
        has_set: true,
        work_session_id: Some(ws),
        ..agent_row(&web, None)
    };
    let new = set_copy(&fx.tmp.path().join("second"), &web, "shop-web");
    let new_id = new.id;

    let kept_both = fx
        .store
        .insert_agent_with_copies(&second, None, std::slice::from_ref(&new), &[])
        .await;
    // Refused by the index of its unit and repository (its path is free).
    let by_its_unit = matches!(
        &kept_both,
        Err(StoreError::Sqlx(e)) if e.as_database_error().is_some_and(|db| {
            db.is_unique_violation()
                && db
                    .message()
                    .contains("working_copies.work_session_id, working_copies.repo_id")
        })
    );
    assert!(
        by_its_unit,
        "a unit holds one live copy of a repository: {kept_both:?}"
    );
    assert_eq!(
        fx.store.get_agent(second.id).await.unwrap(),
        None,
        "a refused insert writes no agent"
    );
    let replaced = fx
        .store
        .insert_agent_with_copies(&second, None, &[new], &[old.id])
        .await;

    assert!(replaced.is_ok(), "{replaced:?}");
    let read = fx.store.get_agent(second.id).await.unwrap().unwrap();
    assert_eq!(names(&read.working_copies), ["shop-web"]);
    // The new copy is the live one; the old one is marked removed.
    assert_eq!(live_ids(&fx, UnitKey::Session(ws)).await, [new_id]);
}

/// The ids of `unit`'s live copies, in the set's order.
async fn live_ids(fx: &Fx, unit: UnitKey) -> Vec<WorkingCopyId> {
    fx.store
        .live_copies(unit)
        .await
        .unwrap_or_else(|e| panic!("the live copies were not read: {e:?}"))
        .iter()
        .map(|copy| copy.id)
        .collect()
}

#[tokio::test]
async fn a_refused_insert_keeps_the_copies_it_would_remove_and_writes_no_session() {
    let fx = fx().await;
    let web = fx.stored_repo("shop-web").await;
    let api = fx.stored_repo("shop-api").await;
    let held = WorkSessionId::new();
    let unit_dir = fx.tmp.path().join("held");
    let first = Agent {
        has_set: true,
        work_session_id: Some(held),
        ..agent_row(&web, None)
    };
    let x = set_copy(&unit_dir, &web, "shop-web");
    let z = NewCopy {
        ord: 1,
        ..set_copy(&unit_dir, &api, "shop-api")
    };
    fx.store
        .insert_agent_with_copies(&first, None, &[x.clone(), z.clone()], &[])
        .await
        .unwrap();
    // An agent of a fresh session whose one copy's folder is `z`'s, and that
    // names `x` as the copy it replaces.
    let fresh = WorkSessionId::new();
    let second = Agent {
        has_set: true,
        work_session_id: Some(fresh),
        ..agent_row(&web, None)
    };
    let taken = NewCopy {
        path: z.path.clone(),
        ..set_copy(&unit_dir, &web, "shop-web")
    };

    let refused = fx
        .store
        .insert_agent_with_copies(&second, None, &[taken], &[x.id])
        .await;

    assert!(
        refused.is_err(),
        "a folder holds one live copy: {refused:?}"
    );
    assert_eq!(fx.store.get_agent(second.id).await.unwrap(), None);
    assert_eq!(live_ids(&fx, UnitKey::Session(held)).await, [x.id, z.id]);
    assert_eq!(fx.store.get_work_session(fresh).await.unwrap(), None);
}

#[tokio::test]
async fn an_agent_s_own_copy_is_found_by_its_repository_wherever_it_stands() {
    let fx = fx().await;
    let web = fx.stored_repo("shop-web").await;
    let api = fx.stored_repo("shop-api").await;
    let ws = WorkSessionId::new();
    let unit_dir = fx.tmp.path().join("unit");
    // The agent is `api`'s; `web`'s copy stands first.
    let agent = Agent {
        has_set: true,
        work_session_id: Some(ws),
        worktree_path: unit_dir.clone(),
        ..agent_row(&api, None)
    };
    let own = NewCopy {
        ord: 1,
        ..set_copy(&unit_dir, &api, "shop-api")
    };
    let copies = [set_copy(&unit_dir, &web, "shop-web"), own.clone()];
    fx.store
        .insert_agent_with_copies(&agent, None, &copies, &[])
        .await
        .unwrap();

    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(read.primary_copy_folder(), unit_dir.join("shop-api"));
    assert_eq!(
        read.copy_folders(),
        [unit_dir.join("shop-web"), unit_dir.join("shop-api")]
    );

    // With no live copy of its repository, the agent's folder is the set's.
    fx.store
        .mark_copies_removed(&[own.id], Utc::now())
        .await
        .unwrap();
    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(read.primary_copy_folder(), unit_dir);
    assert_eq!(read.copy_folders(), [unit_dir.join("shop-web")]);

    // An agent with no set has one folder: its own.
    let alone = agent_row(&web, None);
    assert_eq!(alone.copy_folders(), std::slice::from_ref(&web.path));
    assert_eq!(alone.primary_copy_folder(), web.path);
}

#[tokio::test]
async fn the_changes_route_answers_one_copy_for_an_agent_without_a_set() {
    let fx = fx().await;
    let git_repo = fx.git_repo("shop-web").await;
    // Cut from a base the caller names: one worktree, no set.
    let agent = fx
        .agents
        .create_agent_with(
            git_repo.id,
            CreateAgentOptions {
                base: Some("main".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!agent.has_set);
    std::fs::write(agent.worktree_path.join("a.txt"), "a\n")
        .unwrap_or_else(|e| panic!("no changed file: {e}"));
    let finder: PathBuf = fx.tmp.path().join("finder");
    std::fs::create_dir_all(&finder).unwrap_or_else(|e| panic!("no finder folder: {e}"));
    let manager = common::hosts::manager(&fx.store, &fx.bus, &finder, Vec::new()).await;
    let api = common::hosts::api(&fx.store, &fx.bus, &manager);

    let (status, body) = api.get(&format!("/v1/agents/{}/changes", agent.id)).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"].as_array().map(Vec::len), Some(1), "{body}");
    assert_eq!(body["copies"][0]["name"], "shop-web", "{body}");
    assert_eq!(body["copies"][0]["state"], "read", "{body}");
    assert_eq!(body["copies"][0]["files"][0]["path"], "a.txt", "{body}");
}

/// The names of the copies [`agent_with_a_set`] stores, in the set's order.
const SET_NAMES: [&str; 3] = ["shop-web", "shop-api", "shop-meta"];

/// An open agent of `repos[0]`, made at `made_at`, stored with its session's live copies of
/// `repos` named [`SET_NAMES`] in that order; no folder is made.
async fn agent_with_a_set(
    fx: &Fx,
    repos: [&Repo; 3],
    made_at: DateTime<Utc>,
) -> (Agent, WorkSessionId) {
    let ws = WorkSessionId::new();
    let unit_dir = fx
        .tmp
        .path()
        .join(format!("home/worktrees/session-{ws}/worktree"));
    let agent = Agent {
        has_set: true,
        work_session_id: Some(ws),
        worktree_path: unit_dir.clone(),
        created_at: made_at,
        ..agent_row(repos[0], None)
    };
    let copies: Vec<NewCopy> = repos
        .iter()
        .zip(SET_NAMES)
        .zip(0..)
        .map(|((repo, name), ord)| NewCopy {
            ord,
            ..set_copy(&unit_dir, repo, name)
        })
        .collect();
    fx.store
        .insert_agent_with_copies(&agent, None, &copies, &[])
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    (agent, ws)
}

#[tokio::test]
async fn turning_source_control_off_waits_for_a_set_s_copy() {
    let fx = fx().await;
    let web = fx.stored_repo("shop-web").await;
    let api = fx.git_repo("shop-api").await;
    let meta = fx.stored_repo("shop-meta").await;
    // An open agent of shop-web whose set holds a copy of shop-api.
    let (agent, _) = agent_with_a_set(&fx, [&web, &api, &meta], Utc::now()).await;

    let refused = fx.agents.set_source_control(api.id, false).await;

    assert!(
        matches!(refused, Err(ServiceError::RepoInUse)),
        "{refused:?}"
    );
    // The sentence names what holds it here: no agent of shop-api's own.
    assert_eq!(
        refused.err().map(|e| e.to_string()).as_deref(),
        Some(
            "this repository is in use by an agent that is not closed or an intent that is not resolved"
        )
    );
    fx.store.close_agent(agent.id, Utc::now()).await.unwrap();
    let off = fx.agents.set_source_control(api.id, false).await.unwrap();
    assert!(off.is_plain());
}

#[tokio::test]
async fn a_turn_s_end_touches_every_live_copy_of_the_unit() {
    // One turn succeeds; none is scripted after it, so the next fails, and still ends.
    let fx = fx_with(vec![vec![HarnessEvent::TurnCompleted {
        session_id: "s".into(),
        is_error: false,
        result_text: None,
    }]])
    .await;
    let web = fx.stored_repo("shop-web").await;
    let api = fx.stored_repo("shop-api").await;
    let meta = fx.stored_repo("shop-meta").await;
    // Made an hour ago: its copies were last used then.
    let made_at = Utc::now() - chrono::Duration::hours(1);
    // Each turn on an agent of its own, so each end is seen apart from the other's.
    for (turn, ended) in [
        ("a turn that succeeds", AgentState::Done),
        ("a turn that fails", AgentState::Dead),
    ] {
        let (agent, ws) = agent_with_a_set(&fx, [&web, &api, &meta], made_at).await;
        for name in SET_NAMES {
            std::fs::create_dir_all(agent.worktree_path.join(name))
                .unwrap_or_else(|e| panic!("no copy: {e}"));
        }
        let unit = UnitKey::Session(ws);
        let before = fx.store.live_copies(unit).await.unwrap();
        assert!(before.iter().all(|copy| copy.last_used_at == made_at));

        fx.agents
            .send_message(agent.id, "hello".into())
            .await
            .unwrap();
        fx.wait_turn_over(agent.id).await;
        let state = fx.store.get_agent(agent.id).await.unwrap().map(|a| a.state);
        assert_eq!(state, Some(ended), "{turn}");

        let after = fx.store.live_copies(unit).await.unwrap();
        assert_eq!(after.len(), 3);
        assert!(
            after.iter().all(|copy| copy.last_used_at > made_at),
            "{turn}: {:?}",
            after
                .iter()
                .map(|copy| (&copy.name, copy.last_used_at))
                .collect::<Vec<_>>()
        );
    }
}
