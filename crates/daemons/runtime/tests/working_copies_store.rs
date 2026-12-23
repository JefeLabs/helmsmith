//! The working copies of a unit of work in the store: the order they are read in, a removed
//! copy, one live copy of a repository in a unit, touching a unit, an intent's unit branch,
//! the live copies' branches of a repository, the branches a container intent passes over,
//! and what holds a repository in use. No git runs.

mod common;

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use common::agent_row;
use helmsmith_protocol::agent::{Agent, Isolation, Repo, SourceControl};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId, WorkSessionId, WorkingCopyId};
use helmsmith_protocol::intent::{
    Content, Intent, IntentKind, IntentState, IntentVersion, Phase, Seed, SeedSource, VersionAuthor,
};
use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
use helmsmith_runtime::agents::rows::{
    agents::AgentRows,
    working_copies::{CopyRow, NewCopy, WorkingCopyRows},
};
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::paths::UnitKey;
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::store::{Store, StoreError};

/// The branch every copy of these tests is on, unless a test says otherwise.
const BRANCH: &str = "agent/mercury-1a2b3c4d";

fn time(s: &str) -> DateTime<Utc> {
    s.parse()
        .unwrap_or_else(|e| panic!("a time of these tests: {e}"))
}

fn repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    }
}

fn intent_of(repo_id: RepoId) -> Intent {
    let now = Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id,
        more_repo_ids: Vec::new(),
        slug: "fix-login".into(),
        state: IntentState::Draft,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: "seed".into(),
            kind: None,
        },
        content: Content {
            title: "Fix login".into(),
            kind: IntentKind::Bug,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin: None,
        program: None,
        flow_run_id: None,
        parent_intent_id: None,
        group_id: None,
        role: None,
        references: vec![],
        skills: vec![],
    }
}

fn first_version(i: &Intent) -> IntentVersion {
    IntentVersion {
        intent_id: i.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: i.content.clone(),
        at: Utc::now(),
    }
}

/// An intent of `repo_id` named `add-search` (the world's own is `fix-login`) that also
/// works in `more`, and its first version.
fn intent_naming(repo_id: RepoId, more: Vec<RepoId>) -> (Intent, IntentVersion) {
    let intent = Intent {
        more_repo_ids: more,
        slug: "add-search".into(),
        ..intent_of(repo_id)
    };
    let first = first_version(&intent);
    (intent, first)
}

/// A copy of `repo` named `name` at `path`, at its place `ord` in its set.
fn copy_at(repo: &Repo, name: &str, path: &Path, ord: i64) -> NewCopy {
    NewCopy {
        id: WorkingCopyId::new(),
        repo_id: repo.id,
        name: name.into(),
        path: Some(path.to_path_buf()),
        branch: BRANCH.into(),
        base: "main".into(),
        git_entry: None,
        ord,
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    }
}

/// A copy of `repo` named `name` in `unit`'s folder under the daemon's home.
fn copy_in(unit: UnitKey, repo: &Repo, name: &str, ord: i64) -> NewCopy {
    let path: PathBuf = [
        "/path/to/home/worktrees",
        &unit.folder_name(),
        "worktree",
        name,
    ]
    .iter()
    .collect();
    copy_at(repo, name, &path, ord)
}

/// The row `copy` reads back as, stored in `unit` at `at` and never removed.
fn row_of(copy: &NewCopy, unit: UnitKey, at: DateTime<Utc>) -> CopyRow {
    CopyRow {
        id: copy.id,
        unit,
        repo_id: copy.repo_id,
        name: copy.name.clone(),
        path: copy.path.clone(),
        branch: copy.branch.clone(),
        base: copy.base.clone(),
        created_at: at,
        last_used_at: at,
        git_entry: copy.git_entry.clone(),
        ord: copy.ord,
        removed_at: None,
        kept: None,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    }
}

fn names(rows: Vec<CopyRow>) -> Vec<String> {
    rows.into_iter().map(|c| c.name).collect()
}

/// SQLite's message for the unique index that refused `result`, which names the index's
/// columns (sqlx gives no constraint name for SQLite). Fails the test when `result` was not
/// refused by a unique index.
fn unique_refusal(result: &Result<(), StoreError>) -> String {
    match result {
        Err(StoreError::Sqlx(e)) => match e.as_database_error() {
            Some(db) if db.is_unique_violation() => db.message().to_owned(),
            _ => panic!("refused, but not by a unique index: {e}"),
        },
        other => panic!("not refused by the database: {other:?}"),
    }
}

struct World {
    store: Store,
    web_repo: Repo,
    api_repo: Repo,
    intent: Intent,
    ws: WorkSessionId,
    unit: UnitKey,
    other_unit: UnitKey,
    at: DateTime<Utc>,
    later: DateTime<Utc>,
    web: NewCopy,
    api: NewCopy,
}

impl World {
    /// The two repositories and the intent, and no copy stored.
    async fn empty() -> Result<World, StoreError> {
        let store = Store::open_in_memory().await?;
        let web_repo = repo("/path/to/shop-web");
        let api_repo = repo("/path/to/shop-api");
        store.insert_repo(&web_repo).await?;
        store.insert_repo(&api_repo).await?;
        let intent = intent_of(web_repo.id);
        store
            .insert_intent(&intent, &first_version(&intent))
            .await?;
        let ws = WorkSessionId::new();
        let unit = UnitKey::Session(ws);
        let web = copy_in(unit, &web_repo, "shop-web", 0);
        let api = copy_in(unit, &api_repo, "shop-api", 1);
        Ok(World {
            store,
            web_repo,
            api_repo,
            intent,
            ws,
            unit,
            other_unit: UnitKey::Session(WorkSessionId::new()),
            at: time("2026-12-14T10:00:00Z"),
            later: time("2026-12-14T10:01:00Z"),
            web,
            api,
        })
    }

    /// `web` and `api` stored in `unit` at `at`, and one copy of `web_repo` in `other_unit`.
    async fn stored() -> Result<World, StoreError> {
        let w = World::empty().await?;
        w.store
            .insert_copies(w.unit, &[w.web.clone(), w.api.clone()], w.at)
            .await?;
        let other = copy_in(w.other_unit, &w.web_repo, "shop-web", 0);
        w.store.insert_copies(w.other_unit, &[other], w.at).await?;
        Ok(w)
    }

    /// A copy of `repo` in `unit`'s folder.
    fn copy_of(&self, repo: &Repo, name: &str, ord: i64) -> NewCopy {
        copy_in(self.unit, repo, name, ord)
    }

    /// The intent's unit.
    fn intent_unit(&self) -> UnitKey {
        UnitKey::Intent(self.intent.id)
    }

    /// A copy of `web_repo` and one of `api_repo` in the intent's unit, on its branch.
    fn intent_copies(&self) -> [NewCopy; 2] {
        let unit = self.intent_unit();
        let mut web = copy_in(unit, &self.web_repo, "shop-web", 0);
        let mut api = copy_in(unit, &self.api_repo, "shop-api", 1);
        web.branch = "intent/fix-login".into();
        api.branch = "intent/fix-login".into();
        [web, api]
    }
}

#[tokio::test]
async fn copies_are_stored_and_read_in_their_order() {
    let w = World::empty().await.unwrap();
    let mut api = w.api.clone();
    api.git_entry = Some("/path/to/shop-api/.git/worktrees/shop-api".into());
    // Stored in the other order: the order read is ord's; insert_copies made the session row too.
    w.store
        .insert_copies(UnitKey::Session(w.ws), &[api.clone(), w.web.clone()], w.at)
        .await
        .unwrap();
    let live = w.store.live_copies(UnitKey::Session(w.ws)).await.unwrap();
    assert_eq!(
        live.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["shop-web", "shop-api"]
    );
    assert_eq!(live[0].last_used_at, w.at);
    assert_eq!(live[0].removed_at, None);
    assert_eq!(
        live,
        [row_of(&w.web, w.unit, w.at), row_of(&api, w.unit, w.at)]
    );
    assert_eq!(w.store.get_work_session(w.ws).await.unwrap(), Some(w.at));
    assert_eq!(
        w.store
            .get_work_session(WorkSessionId::new())
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_removed_copy_leaves_the_live_ones_and_frees_its_place() {
    let w = World::stored().await.unwrap();
    w.store
        .mark_copies_removed(&[w.web.id], w.later)
        .await
        .unwrap();
    assert_eq!(
        names(w.store.live_copies(w.unit).await.unwrap()),
        ["shop-api"]
    );
    let all = w.store.copies_of_unit(w.unit).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].removed_at, Some(w.later));
    // A copy removed already keeps the time it was first marked.
    w.store
        .mark_copies_removed(&[w.web.id], time("2026-12-14T11:00:00Z"))
        .await
        .unwrap();
    assert_eq!(
        w.store.copies_of_unit(w.unit).await.unwrap()[0].removed_at,
        Some(w.later)
    );
    // Its repository and path may hold a live copy again.
    let same_path = w.web.path.clone().unwrap();
    w.store
        .insert_copies(
            w.unit,
            &[copy_at(&w.web_repo, "shop-web", &same_path, 2)],
            w.later,
        )
        .await
        .unwrap();
    assert_eq!(
        names(w.store.live_copies(w.unit).await.unwrap()),
        ["shop-api", "shop-web"]
    );
}

#[tokio::test]
async fn two_live_copies_of_one_repository_in_a_unit_are_refused() {
    let w = World::stored().await.unwrap();
    let second = w
        .store
        .insert_copies(w.unit, &[w.copy_of(&w.web_repo, "shop-web-2", 1)], w.at)
        .await;
    assert!(matches!(second, Err(StoreError::Sqlx(_))), "{second:?}");
    // Refused by the index of its unit and repository, not by the path's: its path is free.
    let refusal = unique_refusal(&second);
    assert!(
        refusal.contains("working_copies.work_session_id, working_copies.repo_id"),
        "{refusal}"
    );
    assert_eq!(
        names(w.store.live_copies(w.unit).await.unwrap()),
        ["shop-web", "shop-api"]
    );
}

#[tokio::test]
async fn an_intent_s_copies_are_stored_and_read_in_their_order() {
    let w = World::empty().await.unwrap();
    let unit = w.intent_unit();
    let [web, api] = w.intent_copies();
    // Stored in the other order: the order read is ord's.
    w.store
        .insert_copies(unit, &[api.clone(), web.clone()], w.at)
        .await
        .unwrap();
    assert_eq!(
        w.store.live_copies(unit).await.unwrap(),
        [row_of(&web, unit, w.at), row_of(&api, unit, w.at)]
    );
}

#[tokio::test]
async fn touching_an_intent_moves_its_copies_and_no_session_s() {
    let w = World::stored().await.unwrap();
    let unit = w.intent_unit();
    w.store
        .insert_copies(unit, &w.intent_copies(), w.at)
        .await
        .unwrap();
    assert_eq!(w.store.touch_copies(unit, w.later).await.unwrap(), 2);
    let touched = w.store.live_copies(unit).await.unwrap();
    assert_eq!(touched.len(), 2);
    assert!(touched.iter().all(|c| c.last_used_at == w.later));
    for session in [w.unit, w.other_unit] {
        let untouched = w.store.live_copies(session).await.unwrap();
        assert!(!untouched.is_empty(), "{session:?}");
        assert!(
            untouched.iter().all(|c| c.last_used_at == w.at),
            "{session:?}"
        );
    }
}

#[tokio::test]
async fn two_live_copies_of_one_repository_in_an_intent_are_refused() {
    let w = World::empty().await.unwrap();
    let unit = w.intent_unit();
    let [web, _] = w.intent_copies();
    w.store.insert_copies(unit, &[web], w.at).await.unwrap();
    let second = w
        .store
        .insert_copies(unit, &[copy_in(unit, &w.web_repo, "shop-web-2", 1)], w.at)
        .await;
    // Refused by the index of its unit and repository, not by the path's: its path is free.
    let refusal = unique_refusal(&second);
    assert!(
        refusal.contains("working_copies.intent_id, working_copies.repo_id"),
        "{refusal}"
    );
    assert_eq!(
        names(w.store.live_copies(unit).await.unwrap()),
        ["shop-web"]
    );
}

#[tokio::test]
async fn touching_a_unit_moves_every_live_copy_and_no_other() {
    let w = World::stored().await.unwrap();
    assert_eq!(w.store.touch_copies(w.unit, w.later).await.unwrap(), 2);
    let touched = w.store.live_copies(w.unit).await.unwrap();
    assert_eq!(touched.len(), 2);
    assert!(touched.iter().all(|c| c.last_used_at == w.later));
    let others = w.store.live_copies(w.other_unit).await.unwrap();
    assert_eq!(others.len(), 1);
    assert!(others.iter().all(|c| c.last_used_at == w.at));
}

#[tokio::test]
async fn the_unit_branch_is_fixed_by_the_first_writer() {
    let w = World::empty().await.unwrap();
    let store = &w.store;
    assert_eq!(store.intent_work_branch(w.intent.id).await.unwrap(), None);
    assert_eq!(
        store
            .fix_intent_work_branch(w.intent.id, "intent/fix-login")
            .await
            .unwrap()
            .as_deref(),
        Some("intent/fix-login")
    );
    assert_eq!(
        store
            .fix_intent_work_branch(w.intent.id, "intent/other")
            .await
            .unwrap()
            .as_deref(),
        Some("intent/fix-login")
    );
    assert_eq!(
        store
            .intent_work_branch(w.intent.id)
            .await
            .unwrap()
            .as_deref(),
        Some("intent/fix-login")
    );
    assert_eq!(
        store
            .fix_intent_work_branch(IntentId::new(), "intent/x")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn saving_an_intent_keeps_its_unit_branch() {
    let w = World::empty().await.unwrap();
    w.store
        .fix_intent_work_branch(w.intent.id, "intent/fix-login")
        .await
        .unwrap();
    // The struct was read before the branch was fixed.
    w.store.save_intent(&w.intent).await.unwrap();
    assert_eq!(
        w.store
            .intent_work_branch(w.intent.id)
            .await
            .unwrap()
            .as_deref(),
        Some("intent/fix-login")
    );
}

#[tokio::test]
async fn live_copy_branches_of_a_repository() {
    let w = World::stored().await.unwrap();
    // web_repo's live copies: unit's and other_unit's on BRANCH, and one on intent/fix-login in
    // the intent's unit; a removed one on intent/gone in a third unit, beside a live copy of
    // api_repo on a branch of its own.
    let intent_unit = UnitKey::Intent(w.intent.id);
    let mut on_intent = copy_in(intent_unit, &w.web_repo, "shop-web", 0);
    on_intent.branch = "intent/fix-login".into();
    w.store
        .insert_copies(intent_unit, &[on_intent], w.at)
        .await
        .unwrap();
    let third = UnitKey::Session(WorkSessionId::new());
    let mut gone = copy_in(third, &w.web_repo, "shop-web", 0);
    gone.branch = "intent/gone".into();
    let mut elsewhere = copy_in(third, &w.api_repo, "shop-api", 1);
    elsewhere.branch = "intent/elsewhere".into();
    w.store
        .insert_copies(third, &[gone.clone(), elsewhere], w.at)
        .await
        .unwrap();
    w.store
        .mark_copies_removed(&[gone.id], w.later)
        .await
        .unwrap();
    let mut got = w.store.live_copy_branches(w.web_repo.id).await.unwrap();
    got.sort();
    assert_eq!(got, [BRANCH, "intent/fix-login"]);
}

#[tokio::test]
async fn a_live_copy_of_an_open_agent_holds_its_repository_in_use() {
    // The world's copies web and api are unit's (session ws): an open agent with a set works
    // there.
    let w = World::stored().await.unwrap();
    let agent = Agent {
        has_set: true,
        work_session_id: Some(w.ws),
        ..agent_row(&w.web_repo, None)
    };
    w.store
        .insert_agent_with_copies(&agent, None, &[], &[])
        .await
        .unwrap();
    assert!(w.store.repo_in_use(w.api_repo.id).await.unwrap());
    w.store.close_agent(agent.id, Utc::now()).await.unwrap();
    assert!(!w.store.repo_in_use(w.api_repo.id).await.unwrap());
}

#[tokio::test]
async fn a_live_copy_of_an_open_intent_agent_with_a_set_holds_its_repository_in_use() {
    let w = World::empty().await.unwrap();
    w.store
        .insert_copies(w.intent_unit(), &w.intent_copies(), w.at)
        .await
        .unwrap();
    // An agent of the intent that does not work in its set (one made before sets) holds only
    // its own repository.
    let before = agent_row(&w.web_repo, Some(w.intent.id));
    w.store.insert_agent(&before).await.unwrap();
    assert!(!w.store.repo_in_use(w.api_repo.id).await.unwrap());
    let agent = Agent {
        has_set: true,
        ..agent_row(&w.web_repo, Some(w.intent.id))
    };
    w.store.insert_agent(&agent).await.unwrap();
    assert!(w.store.repo_in_use(w.api_repo.id).await.unwrap());
    w.store.close_agent(agent.id, Utc::now()).await.unwrap();
    assert!(!w.store.repo_in_use(w.api_repo.id).await.unwrap());
}

#[tokio::test]
async fn an_unresolved_intent_naming_a_repository_holds_it_in_use() {
    // No agent anywhere.
    let w = World::empty().await.unwrap();
    let (mut i, first) = intent_naming(w.web_repo.id, vec![w.api_repo.id]);
    w.store.insert_intent(&i, &first).await.unwrap();
    assert!(w.store.repo_in_use(w.api_repo.id).await.unwrap());
    i.resolved_at = Some(Utc::now());
    w.store.save_intent(&i).await.unwrap();
    assert!(!w.store.repo_in_use(w.api_repo.id).await.unwrap());
}

#[tokio::test]
async fn a_container_intent_passes_over_a_set_s_branch() {
    // web_repo: a live copy on intent/fix-login in another intent's unit (no agent row holds
    // that name), a closed agent row on agent/old-1a2b3c4d, and a removed copy on intent/gone.
    let w = World::empty().await.unwrap();
    let [web, _] = w.intent_copies();
    w.store
        .insert_copies(w.intent_unit(), &[web], w.at)
        .await
        .unwrap();
    let closed = Agent {
        branch: Some("agent/old-1a2b3c4d".into()),
        closed_at: Some(w.at),
        ..agent_row(&w.web_repo, None)
    };
    w.store.insert_agent(&closed).await.unwrap();
    let mut gone = w.copy_of(&w.web_repo, "shop-web", 0);
    gone.branch = "intent/gone".into();
    w.store
        .insert_copies(w.unit, std::slice::from_ref(&gone), w.at)
        .await
        .unwrap();
    w.store
        .mark_copies_removed(&[gone.id], w.later)
        .await
        .unwrap();
    // A name held twice is answered once; another repository's rows hold nothing of
    // web_repo's.
    let mut twice = copy_in(w.other_unit, &w.web_repo, "shop-web", 0);
    twice.branch = "intent/fix-login".into();
    w.store
        .insert_copies(w.other_unit, &[twice], w.at)
        .await
        .unwrap();
    let other = Agent {
        branch: Some("agent/other-1a2b3c4d".into()),
        ..agent_row(&w.api_repo, None)
    };
    w.store.insert_agent(&other).await.unwrap();

    let mut held = w.store.held_branches(w.web_repo.id).await.unwrap();
    held.sort();

    assert_eq!(held, ["agent/old-1a2b3c4d", "intent/fix-login"]);
}

#[test]
fn a_unit_s_folder_name_writes_its_id_with_hyphens() {
    let id: IntentId = "6f1c2d3e-0000-4000-8000-000000000001".parse().unwrap();
    assert_eq!(
        UnitKey::Intent(id).folder_name(),
        "intent-6f1c2d3e-0000-4000-8000-000000000001"
    );
    let id: WorkSessionId = "6f1c2d3e-0000-4000-8000-000000000002".parse().unwrap();
    assert_eq!(
        UnitKey::Session(id).folder_name(),
        "session-6f1c2d3e-0000-4000-8000-000000000002"
    );
}

#[tokio::test]
async fn a_start_copy_is_stored_with_its_agent_and_none_for_one_made_before() {
    let w = World::stored().await.unwrap();
    // As every agent was saved before the start copy.
    let before = agent_row(&w.web_repo, None);
    w.store
        .insert_agent_with_copies(&before, None, &[], &[])
        .await
        .unwrap();
    let new = Agent {
        id: AgentId::new(),
        ..agent_row(&w.web_repo, None)
    };
    w.store
        .insert_agent_starting_in(&new, Some("brief"), &[], &[], "shop-web")
        .await
        .unwrap();

    assert_eq!(w.store.agent_start_copy(before.id).await.unwrap(), None);
    assert_eq!(
        w.store.agent_start_copy(new.id).await.unwrap().as_deref(),
        Some("shop-web")
    );
    assert_eq!(
        w.store
            .agent_system_prompt_append(new.id)
            .await
            .unwrap()
            .as_deref(),
        Some("brief")
    );
    assert_eq!(
        w.store.agent_start_copy(AgentId::new()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_unit_s_set_was_worked_in_a_box_only_through_a_strands_box_row_with_a_set() {
    let w = World::stored().await.unwrap();
    let unit = UnitKey::Session(w.ws);
    let in_unit = |agent: Agent| Agent {
        work_session_id: Some(w.ws),
        ..agent
    };
    let boxed = |has_set: bool| {
        in_unit(Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Locked),
            }),
            has_set,
            ..agent_row(&w.web_repo, None)
        })
    };
    // A container agent clones in its container, and a Strands Box agent with no set has
    // a worktree of its own: neither worked in the unit's copies.
    let container = in_unit(Agent {
        isolation: Isolation::Container,
        ..agent_row(&w.web_repo, None)
    });
    w.store.insert_agent(&container).await.unwrap();
    let alone = boxed(false);
    w.store.insert_agent(&alone).await.unwrap();
    assert!(!w.store.unit_set_worked_in_box(unit).await.unwrap());
    assert!(
        w.store
            .unit_worked_in_sandbox_or_container(unit)
            .await
            .unwrap(),
        "the panels' read stays broad"
    );

    let set = boxed(true);
    w.store.insert_agent(&set).await.unwrap();
    w.store.close_agent(set.id, w.at).await.unwrap();
    assert!(
        w.store.unit_set_worked_in_box(unit).await.unwrap(),
        "a closed Strands Box row with a set"
    );
}

#[tokio::test]
async fn a_unit_is_worked_in_a_sandbox_or_container_through_any_row_open_or_closed() {
    let w = World::stored().await.unwrap();
    let worked = |unit: UnitKey| {
        let store = w.store.clone();
        async move {
            store
                .unit_worked_in_sandbox_or_container(unit)
                .await
                .unwrap()
        }
    };
    let in_session = |ws: WorkSessionId, agent: Agent| Agent {
        has_set: true,
        work_session_id: Some(ws),
        ..agent
    };
    let plain = in_session(w.ws, agent_row(&w.web_repo, None));
    w.store.insert_agent(&plain).await.unwrap();
    assert!(!worked(UnitKey::Session(w.ws)).await);

    let docker = in_session(
        w.ws,
        Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::DockerSandboxes,
                policy: None,
            }),
            ..agent_row(&w.web_repo, None)
        },
    );
    w.store.insert_agent(&docker).await.unwrap();
    w.store.close_agent(docker.id, w.at).await.unwrap();
    assert!(
        worked(UnitKey::Session(w.ws)).await,
        "a closed Docker Sandboxes row"
    );

    let boxed_ws = WorkSessionId::new();
    let boxed = in_session(
        boxed_ws,
        Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Locked),
            }),
            ..agent_row(&w.web_repo, None)
        },
    );
    w.store.insert_agent(&boxed).await.unwrap();
    assert!(
        worked(UnitKey::Session(boxed_ws)).await,
        "an open Strands Box row"
    );

    let other_ws = WorkSessionId::new();
    let container = Agent {
        isolation: Isolation::Container,
        work_session_id: Some(other_ws),
        ..agent_row(&w.web_repo, None)
    };
    w.store.insert_agent(&container).await.unwrap();
    assert!(
        worked(UnitKey::Session(other_ws)).await,
        "an open container row"
    );
    assert!(!worked(UnitKey::Session(WorkSessionId::new())).await);
}

#[tokio::test]
async fn a_branch_was_worked_in_a_sandbox_through_its_agent_s_row_or_its_unit_s_copies() {
    let w = World::stored().await.unwrap();
    let worked = |repo: RepoId, branch: &'static str| {
        let store = w.store.clone();
        async move {
            store
                .branch_worked_in_sandbox_or_container(repo, branch)
                .await
                .unwrap()
        }
    };
    // An agent with no sandbox, in the session whose copies are on BRANCH.
    let plain = Agent {
        has_set: true,
        work_session_id: Some(w.ws),
        ..agent_row(&w.web_repo, None)
    };
    w.store.insert_agent(&plain).await.unwrap();
    assert!(!worked(w.web_repo.id, BRANCH).await);
    assert!(!worked(w.api_repo.id, BRANCH).await);

    // A closed Strands Box agent of that session, with a set: shop-web's BRANCH through its
    // own row, and shop-api's through the session's copy of shop-api on it.
    let boxed = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        }),
        ..plain.clone()
    };
    let boxed = Agent {
        id: AgentId::new(),
        ..boxed
    };
    w.store.insert_agent(&boxed).await.unwrap();
    w.store.close_agent(boxed.id, w.at).await.unwrap();
    assert!(worked(w.web_repo.id, BRANCH).await, "its own row");
    assert!(worked(w.api_repo.id, BRANCH).await, "its session's copy");
    assert!(!worked(w.api_repo.id, "main").await, "another branch");

    // A container agent of the intent, on a branch of its own: its repository's branch, and
    // the intent's copy of shop-api on `intent/fix-login`.
    w.store
        .insert_copies(w.intent_unit(), &w.intent_copies()[1..], w.at)
        .await
        .unwrap();
    let container = Agent {
        isolation: Isolation::Container,
        branch: Some("intent/container".into()),
        ..agent_row(&w.web_repo, Some(w.intent.id))
    };
    w.store.insert_agent(&container).await.unwrap();
    assert!(worked(w.web_repo.id, "intent/container").await);
    assert!(!worked(w.api_repo.id, "intent/container").await);
    assert!(worked(w.api_repo.id, "intent/fix-login").await);
    assert!(
        !worked(w.web_repo.id, "intent/fix-login").await,
        "the intent has no copy of shop-web on it"
    );
}

#[tokio::test]
async fn a_copy_marked_from_a_sandbox_marks_its_unit_and_its_branch_removed_or_not() {
    let w = World::stored()
        .await
        .unwrap_or_else(|e| panic!("no world: {e:?}"));
    let unit = w.intent_unit();
    let [web, mut api] = w.intent_copies();
    api.from_sandbox = true;
    let stored = w.store.insert_copies(unit, &[web], w.at).await;
    stored.unwrap_or_else(|e| panic!("the unmarked copy was not stored: {e:?}"));
    assert!(!unit_marked(&w, unit).await, "an unmarked copy");
    assert!(!branch_marked(&w, w.web_repo.id).await, "an unmarked copy");

    let stored = w.store.insert_copies(unit, &[api.clone()], w.at).await;
    stored.unwrap_or_else(|e| panic!("the marked copy was not stored: {e:?}"));
    let removed = w.store.mark_copies_removed(&[api.id], w.at).await;
    removed.unwrap_or_else(|e| panic!("the marked copy was not removed: {e:?}"));
    assert!(
        unit_marked(&w, unit).await,
        "its unit, after the copy's removal too"
    );
    assert!(
        branch_marked(&w, w.api_repo.id).await,
        "its repository's branch"
    );
    assert!(
        !branch_marked(&w, w.web_repo.id).await,
        "another repository's copy on that branch, unmarked"
    );
    assert!(!unit_marked(&w, w.unit).await, "another unit");
}

/// Whether the store reads `unit` as worked in a sandbox or a container.
async fn unit_marked(w: &World, unit: UnitKey) -> bool {
    let read = w.store.unit_worked_in_sandbox_or_container(unit).await;
    read.unwrap_or_else(|e| panic!("the unit was not read: {e:?}"))
}

/// Whether the store reads `intent/fix-login` of `repo` as worked in a sandbox or a container.
async fn branch_marked(w: &World, repo: RepoId) -> bool {
    let read = w
        .store
        .branch_worked_in_sandbox_or_container(repo, "intent/fix-login")
        .await;
    read.unwrap_or_else(|e| panic!("the branch was not read: {e:?}"))
}
