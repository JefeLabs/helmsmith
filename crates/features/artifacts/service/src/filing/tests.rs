//! Filing what an agent leaves in its `.artifacts/` folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_agents_service::rows::agents::{store_with_repo, AgentRows};
use helmsmith_agents_service::rows::working_copies::{NewCopy, WorkingCopyRows};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::{fixtures, Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::agent::{Agent, AgentState, Isolation, Repo};
use helmsmith_protocol::artifacts::{
    Artifact, ArtifactKind, ArtifactSource, ArtifactsQuery, Media, SpendingReport, Stored,
};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{IntentId, WorkingCopyId};
use helmsmith_protocol::sandbox::{AgentSandbox, SandboxKind};
use tempfile::TempDir;
use tokio::sync::watch;

use super::*;
use crate::{
    ArtifactsConfig, ArtifactsService, IntentGroup, IntentGroups, Owner, ReviewChanges,
    StorageLimits,
};
use helmsmith_agents_service::CopiesChanged;
use helmsmith_protocol::artifacts::ArtifactUse;

/// How long any wait of these tests lasts at most.
const WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
enum Answer {
    NoGroup,
    Missing,
    Fail,
    Panic,
}

/// Counts its calls, the most that ran at once, and can hold every call
/// until released.
struct Counting {
    answer: Mutex<Answer>,
    calls: AtomicUsize,
    running: AtomicUsize,
    most: AtomicUsize,
    held: watch::Sender<bool>,
}

impl Counting {
    fn new() -> Arc<Counting> {
        Arc::new(Counting {
            answer: Mutex::new(Answer::NoGroup),
            calls: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
            held: watch::channel(false).0,
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn answer(&self, answer: Answer) {
        *self.answer.lock().unwrap() = answer;
    }

    /// Holds every call until the guard is dropped.
    fn hold(self: &Arc<Self>) -> Release {
        self.held.send_replace(true);
        Release(Arc::clone(self))
    }
}

/// Releases a held stand-in when dropped, so a failing assertion never
/// leaves a call waiting.
struct Release(Arc<Counting>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.held.send_replace(false);
    }
}

#[async_trait]
impl IntentGroups for Counting {
    async fn group_of(&self, _intent: IntentId) -> Result<IntentGroup, StoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        let mut held = self.held.subscribe();
        let _ = held.wait_for(|h| !*h).await;
        self.running.fetch_sub(1, Ordering::SeqCst);
        let answer = *self.answer.lock().unwrap();
        match answer {
            Answer::NoGroup => Ok(IntentGroup::NoGroup),
            Answer::Missing => Ok(IntentGroup::Missing),
            Answer::Fail => Err(StoreError::Corrupt("a read made to fail".into())),
            Answer::Panic => {
                self.answer(Answer::NoGroup);
                panic!("a filing made to panic")
            }
        }
    }
}

/// What a reviewer's copies did, as the fake answers it, and how often it
/// was asked.
struct FakeChanges {
    answer: Mutex<CopiesChanged>,
    asked: AtomicUsize,
    /// How often a skipped check was reported.
    skipped: AtomicUsize,
    /// At the `n`th ask, the agent is put back to work in the store first.
    busy_at: Mutex<Option<(Store, AgentId, usize)>>,
}

impl FakeChanges {
    fn new() -> Arc<FakeChanges> {
        Arc::new(FakeChanges {
            answer: Mutex::new(CopiesChanged::Unchanged),
            asked: AtomicUsize::new(0),
            skipped: AtomicUsize::new(0),
            busy_at: Mutex::new(None),
        })
    }

    fn skipped(&self) -> usize {
        self.skipped.load(Ordering::SeqCst)
    }

    /// At its `n`th ask (from 1), `agent` is put back to work in `store` first.
    fn busy_at(&self, store: &Store, agent: AgentId, n: usize) {
        *self.busy_at.lock().unwrap() = Some((store.clone(), agent, n));
    }

    fn answer(&self, answer: CopiesChanged) {
        *self.answer.lock().unwrap() = answer;
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ReviewChanges for FakeChanges {
    async fn copies_changed(&self, _agent: AgentId) -> CopiesChanged {
        let n = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let busy = self.busy_at.lock().unwrap().clone();
        if let Some((store, agent, at)) = busy {
            if at == n {
                store
                    .update_agent_state(agent, AgentState::Working)
                    .await
                    .unwrap();
            }
        }
        *self.answer.lock().unwrap()
    }

    async fn check_skipped(&self, _agent: AgentId) {
        self.skipped.fetch_add(1, Ordering::SeqCst);
    }
}

struct World {
    tmp: TempDir,
    store: Store,
    repo: Repo,
    bus: EventBus,
    groups: Arc<Counting>,
    changes: Arc<FakeChanges>,
    service: ArtifactsService,
    tasks: TaskScope,
}

impl Drop for World {
    fn drop(&mut self) {
        self.tasks.cancel();
    }
}

impl World {
    async fn new() -> World {
        World::with_bus(256).await
    }

    async fn with_bus(capacity: usize) -> World {
        World::build(capacity, StorageLimits::default()).await
    }

    async fn build(capacity: usize, limits: StorageLimits) -> World {
        let tmp = tempfile::tempdir().unwrap();
        let (store, repo) = store_with_repo().await;
        let bus = EventBus::new(capacity);
        let groups = Counting::new();
        let changes = FakeChanges::new();
        let tasks = TaskScope::new();
        let service = ArtifactsService::open(ArtifactsConfig {
            store: store.clone(),
            paths: Paths {
                home: tmp.path().join("home"),
            },
            bus: bus.clone(),
            tasks: tasks.clone(),
            intents: groups.clone(),
            limits,
            changes: changes.clone(),
        })
        .await
        .unwrap();
        World {
            tmp,
            store,
            repo,
            bus,
            groups,
            changes,
            service,
            tasks,
        }
    }

    /// The service opened again on the same store and folder, as after a
    /// restart: nothing it remembered of earlier filings is kept.
    async fn reopened(&self) -> ArtifactsService {
        ArtifactsService::open(ArtifactsConfig {
            store: self.store.clone(),
            paths: Paths {
                home: self.tmp.path().join("home"),
            },
            bus: self.bus.clone(),
            tasks: self.tasks.clone(),
            intents: self.groups.clone(),
            limits: StorageLimits::default(),
            changes: self.changes.clone(),
        })
        .await
        .unwrap()
    }

    /// An idle agent of an intent with a set, of `role`, stored.
    async fn with_role(&self, role: Option<&str>) -> Agent {
        let mut agent = self.agent(AgentState::Idle);
        agent.role = role.and_then(helmsmith_protocol::skill_packs::RoleName::new);
        self.store.insert_agent(&agent).await.unwrap();
        agent
    }

    /// An agent of an intent, with a set, on this computer, in `state`,
    /// stored; its unit's `worktree/` folder is made.
    fn agent(&self, state: AgentState) -> Agent {
        let mut agent = fixtures::agent(self.repo.id, "a");
        agent.has_set = true;
        agent.isolation = Isolation::Worktree;
        agent.intent_id = Some(IntentId::new());
        agent.state = state;
        agent.worktree_path = self
            .tmp
            .path()
            .join(format!("unit-{}", agent.id))
            .join("worktree");
        std::fs::create_dir_all(&agent.worktree_path).unwrap();
        agent
    }

    async fn stored(&self, state: AgentState) -> Agent {
        let agent = self.agent(state);
        self.store.insert_agent(&agent).await.unwrap();
        agent
    }

    /// Its turn ends: working, then `Idle` in the store and on the bus.
    async fn turn_end(&self, agent: &Agent) {
        self.set_state(agent, AgentState::Working).await;
        self.set_state(agent, AgentState::Idle).await;
    }

    async fn set_state(&self, agent: &Agent, state: AgentState) {
        self.store
            .update_agent_state(agent.id, state)
            .await
            .unwrap();
        let mut now = agent.clone();
        now.state = state;
        self.bus.publish(EventKind::AgentUpdated(now));
    }

    async fn of(&self, agent: &Agent) -> Vec<Artifact> {
        self.service
            .list(ArtifactsQuery {
                intent: agent.intent_id,
                group: None,
            })
            .await
            .unwrap()
            .artifacts
    }

    /// Waits until `agent`'s intent holds `n` artifacts.
    async fn until_filed(&self, agent: &Agent, n: usize) -> Vec<Artifact> {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let now = self.of(agent).await;
            if now.len() >= n {
                return now;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{n} artifacts were not filed within the wait; {} were",
                now.len()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Waits until the stand-in was asked `n` times.
    async fn until_calls(&self, n: usize) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.groups.calls() < n {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the group was not asked {n} times within the wait; {} times",
                self.groups.calls()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Waits until no filing runs in the service's tasks.
    async fn until_idle(&self) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.tasks.active_count() > 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "a filing still runs after the wait"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// A second agent whose filed artifact shows the listener handled every
    /// event published before its turn end.
    async fn barrier(&self) {
        let other = self.stored(AgentState::Working).await;
        write(&folder(&other).join("design.md"), "# Barrier\n");
        self.turn_end(&other).await;
        self.until_filed(&other, 1).await;
    }

    /// Every file's bytes under the artifacts folder.
    fn kept_bytes(&self) -> Vec<u8> {
        all_bytes(&self.tmp.path().join("home").join("artifacts"))
    }
}

fn folder(agent: &Agent) -> PathBuf {
    agent.worktree_path.join(".artifacts")
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn manifest(dir: &Path, kind: &str, files: &[&str]) {
    let files: Vec<_> = files
        .iter()
        .map(|f| serde_json::json!({ "name": f }))
        .collect();
    write(
        &dir.join("manifest.json"),
        &serde_json::json!({ "kind": kind, "title": "Flow list", "files": files }).to_string(),
    );
}

const TOUR: &str =
    r#"{"steps":[{"repo":"shop-web","file":"src/a.rs","lines":[1,2],"note":"risk"}]}"#;

fn all_bytes(dir: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return all;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        if meta.is_dir() {
            all.extend(all_bytes(&path));
        } else if meta.is_file() {
            all.extend(std::fs::read(&path).unwrap());
        }
    }
    all
}

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn a_turn_end_files_design_md_and_a_manifest_folder() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(
        &folder(&agent).join("design.md"),
        "intro\n# The flow list\nmore\n",
    );
    let tour = folder(&agent).join("tour");
    write(&tour.join("tour.json"), TOUR);
    manifest(&tour, "code_tour", &["tour.json"]);
    w.service.follow();
    w.turn_end(&agent).await;
    let filed = w.until_filed(&agent, 2).await;
    let design = filed
        .iter()
        .find(|a| a.kind == ArtifactKind::Design)
        .unwrap();
    assert_eq!(design.title, "The flow list");
    let code_tour = filed
        .iter()
        .find(|a| a.kind == ArtifactKind::CodeTour)
        .unwrap();
    assert_eq!(code_tour.files[0].name, "tour.json");
    for a in &filed {
        assert_eq!(a.made_by.agent, Some(agent.id));
        assert_eq!(a.made_from, ArtifactSource::Folder);
    }
}

#[tokio::test]
async fn working_to_quiet_is_not_a_turn_end() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.service.follow();
    w.set_state(&agent, AgentState::Working).await;
    // Quiet stays in the store while the barrier runs.
    w.set_state(&agent, AgentState::Quiet).await;
    w.barrier().await;
    assert_eq!(w.groups.calls(), 1, "only the barrier's turn end was filed");
    assert!(w.of(&agent).await.is_empty());
    w.set_state(&agent, AgentState::Working).await;
    w.set_state(&agent, AgentState::Idle).await;
    w.until_filed(&agent, 1).await;
    assert_eq!(w.groups.calls(), 2);
}

#[tokio::test]
async fn the_same_content_is_filed_once_and_a_change_supersedes() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("design.md"), "# One\n");
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(w.of(&agent).await.len(), 1);
    let first = w.of(&agent).await.remove(0);
    write(&folder(&agent).join("design.md"), "# Two\n");
    let second = w.service.file_from(&agent).await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].supersedes, Some(first.id));
    assert_eq!(second[0].title, "Two");
}

#[tokio::test]
async fn only_a_host_agent_with_a_set_and_an_intent_is_read() {
    let w = World::new().await;
    let mut container = w.agent(AgentState::Idle);
    container.isolation = Isolation::Container;
    let mut sandboxed = w.agent(AgentState::Idle);
    sandboxed.sandbox = Some(AgentSandbox {
        provider: SandboxKind::DockerSandboxes,
        policy: None,
    });
    let mut in_place = w.agent(AgentState::Idle);
    in_place.isolation = Isolation::Folder;
    let mut no_set = w.agent(AgentState::Idle);
    no_set.has_set = false;
    let mut no_intent = w.agent(AgentState::Idle);
    no_intent.intent_id = None;
    for agent in [&container, &sandboxed, &in_place, &no_set, &no_intent] {
        assert_eq!(artifacts_folder_of(agent), None);
        w.store.insert_agent(agent).await.unwrap();
        write(&folder(agent).join("design.md"), "# Flow\n");
        assert!(w.service.file_from(agent).await.is_empty());
    }
    let host = w.agent(AgentState::Idle);
    assert_eq!(artifacts_folder_of(&host), Some(folder(&host)));
}

#[tokio::test]
async fn a_copy_named_like_the_artifacts_folder_is_never_read() {
    let w = World::new().await;
    let agent = w.agent(AgentState::Idle);
    let copy = NewCopy {
        id: WorkingCopyId::new(),
        repo_id: w.repo.id,
        name: ".Artifacts".into(),
        path: Some(folder(&agent)),
        branch: "agent/a".into(),
        base: "main".into(),
        git_entry: None,
        ord: 0,
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    };
    // A copy's row names its intent's row; this feature reads no intent, so
    // the row is the least the table takes.
    sqlx::query(
        "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, content_json, \
         created_at, updated_at) VALUES (?, ?, 'add-flows', 'draft', 'null', 'null', 'null', \
         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
    )
    .bind(agent.intent_id.unwrap().to_string())
    .bind(w.repo.id.to_string())
    .execute(w.store.writer())
    .await
    .unwrap();
    w.store
        .insert_agent_with_copies(&agent, None, &[copy], &[])
        .await
        .unwrap();
    write(&folder(&agent).join("design.md"), "# Flow\n");
    let (log, _capturing) = Log::capture();
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(
        log.lines("a working copy has the artifacts folder's name")
            .len(),
        1
    );
    assert!(log.lines(".Artifacts").is_empty());
    w.service.follow();
    w.barrier().await;
    assert_eq!(w.groups.calls(), 1, "only the barrier was filed");
    assert!(w.of(&agent).await.is_empty());
}

#[tokio::test]
async fn a_link_anywhere_under_the_folder_is_never_followed() {
    let w = World::new().await;
    let secret = w.tmp.path().join("secret");
    std::fs::create_dir(&secret).unwrap();
    write(&secret.join("design.md"), "# SECRET-MARKER\n");
    write(&secret.join("key"), "SECRET-MARKER");

    // The folder itself a link.
    let linked = w.stored(AgentState::Idle).await;
    std::os::unix::fs::symlink(&secret, folder(&linked)).unwrap();
    assert!(w.service.file_from(&linked).await.is_empty());

    let agent = w.stored(AgentState::Idle).await;
    let dir = folder(&agent);
    std::fs::create_dir(&dir).unwrap();
    // A sub-folder that is a link.
    let elsewhere = w.tmp.path().join("elsewhere");
    write(&elsewhere.join("tour.json"), TOUR);
    manifest(&elsewhere, "code_tour", &["tour.json"]);
    std::os::unix::fs::symlink(&elsewhere, dir.join("linked-tour")).unwrap();
    // A must-hold file that is a link.
    let tour = dir.join("tour");
    std::fs::create_dir(&tour).unwrap();
    std::os::unix::fs::symlink(secret.join("key"), tour.join("tour.json")).unwrap();
    manifest(&tour, "code_tour", &["tour.json"]);
    // An extra listed file that is a link.
    let with_notes = dir.join("with-notes");
    write(&with_notes.join("tour.json"), TOUR);
    std::os::unix::fs::symlink(secret.join("key"), with_notes.join("notes.md")).unwrap();
    manifest(&with_notes, "code_tour", &["tour.json", "notes.md"]);
    // A bare document hard-linked to a secret.
    std::fs::hard_link(secret.join("key"), dir.join("design.md")).unwrap();

    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 1, "{filed:?}");
    assert_eq!(filed[0].files.len(), 1);
    assert_eq!(filed[0].refused.len(), 1);
    assert_eq!(filed[0].refused[0].name, "notes.md");
    assert_eq!(filed[0].refused[0].why, "a link, not a file");
    assert!(!holds(&w.kept_bytes(), b"SECRET-MARKER"));
}

#[tokio::test]
async fn the_manifest_s_own_ids_and_sizes_are_ignored() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    let dir = folder(&agent).join("plan");
    write(&dir.join("plan.md"), "# Plan\n");
    let claimed = serde_json::json!({
        "id": "00000000-0000-0000-0000-000000000001",
        "group": "00000000-0000-0000-0000-000000000002",
        "intent": "00000000-0000-0000-0000-000000000003",
        "made_by": {"agent": "00000000-0000-0000-0000-000000000004"},
        "made_at": "2000-01-01T00:00:00Z",
        "made_from": "daemon",
        "kind": "plan",
        "title": "Plan",
        "files": [{"name": "plan.md", "bytes": 1, "media": "text/html", "stored": "meta"}],
    });
    write(&dir.join("manifest.json"), &claimed.to_string());
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 1);
    let a = &filed[0];
    assert_ne!(a.id.to_string(), "00000000-0000-0000-0000-000000000001");
    assert_eq!((a.intent, a.group), (agent.intent_id, None));
    assert_eq!(a.made_by.agent, Some(agent.id));
    assert!(a.made_at > chrono::Utc::now() - chrono::Duration::minutes(1));
    assert_eq!(a.made_from, ArtifactSource::Folder);
    assert_eq!(
        (a.files[0].bytes, a.files[0].media, a.files[0].stored),
        (7, Media::Markdown, Stored::Data)
    );
}

#[tokio::test]
async fn a_kind_only_the_route_or_the_daemon_makes_is_not_filed_from_a_folder() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    let dir = folder(&agent);
    let walk = dir.join("walk");
    std::fs::create_dir_all(&walk).unwrap();
    std::fs::write(walk.join("run.webm"), [0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0, 0]).unwrap();
    manifest(&walk, "walkthrough", &["run.webm"]);
    let spend = dir.join("spend");
    write(&spend.join("spending.json"), "{}");
    manifest(&spend, "spending", &["spending.json"]);
    let decide = dir.join("decide");
    write(&decide.join("decision.md"), "# Use the fake programs\n");
    manifest(&decide, "decision", &["decision.md"]);
    assert!(w.service.file_from(&agent).await.is_empty());
}

#[tokio::test]
async fn a_sub_folder_never_fights_a_bare_document_or_the_daemon() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    let dir = folder(&agent);
    write(&dir.join("design.md"), "# Bare\n");
    // A folder cannot share the bare document's name, so the sub-folder
    // named like it lives in a second agent's folder of the same intent.
    let mut twin = w.agent(AgentState::Idle);
    twin.intent_id = agent.intent_id;
    twin.worktree_path = w.tmp.path().join("twin").join("worktree");
    w.store.insert_agent(&twin).await.unwrap();
    let twin_sub = folder(&twin).join("design.md");
    write(&twin_sub.join("design.md"), "# In a folder\n");
    manifest(&twin_sub, "design", &["design.md"]);
    for _ in 0..3 {
        w.service.file_from(&agent).await;
        w.service.file_from(&twin).await;
    }
    assert_eq!(w.of(&agent).await.len(), 2);

    // A sub-folder named like the daemon's spending never supersedes it.
    let owner = Owner::of(agent.intent_id, None).unwrap();
    let report: SpendingReport = serde_json::from_value(serde_json::json!({
        "usage": {
            "from": "2026-12-26T00:00:00Z", "to": "2026-12-27T00:00:00Z",
            "counted_tokens": 10, "input_tokens": 10, "output_tokens": 0,
            "cache_creation_tokens": 0, "cache_read_tokens": 0,
            "cost_usd": null, "runs": 1
        },
        "est_usd": null,
        "by_agent": []
    }))
    .unwrap();
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
    let spending = w
        .service
        .add_spending(owner, day, report)
        .await
        .unwrap()
        .unwrap();
    let fake = dir.join("spending-2026-12-26");
    write(&fake.join("tour.json"), TOUR);
    manifest(&fake, "code_tour", &["tour.json"]);
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].supersedes, None);
    assert_eq!(w.service.get(spending.id).await.unwrap(), Some(spending));
}

#[tokio::test]
async fn a_bad_manifest_files_nothing_and_logs_no_folder_name() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    let dir = folder(&agent).join("zz-secret-name");
    write(&dir.join("plan.md"), "# Plan\n");
    write(&dir.join("manifest.json"), "{ not json");
    let (log, _capturing) = Log::capture();
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(log.lines("an artifact folder was not filed").len(), 1);
    assert!(log.lines("zz-secret-name").is_empty());
}

#[tokio::test]
async fn at_most_32_folders_are_read() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    for i in 0..40 {
        let dir = folder(&agent).join(format!("f{i:02}"));
        write(&dir.join("plan.md"), &format!("# Plan {i}\n"));
        manifest(&dir, "plan", &["plan.md"]);
    }
    let (log, _capturing) = Log::capture();
    assert_eq!(w.service.file_from(&agent).await.len(), 32);
    let skipped = log.lines("artifact folders past the first 32 were not read");
    assert_eq!(skipped.len(), 1);
    assert!(skipped[0].contains("skipped=8"), "{skipped:?}");
}

#[tokio::test]
async fn a_folder_of_many_entries_is_read_to_its_bound() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    let dir = folder(&agent);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..5000 {
        std::fs::write(dir.join(format!("e{i:04}")), "").unwrap();
    }
    let (log, _capturing) = Log::capture();
    assert!(w.service.file_from(&agent).await.is_empty());
    let more = log.lines("an artifacts folder holds more than 4096 entries");
    assert_eq!(more.len(), 1);
}

#[tokio::test]
async fn an_intent_that_is_gone_files_nothing() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.groups.answer(Answer::Missing);
    let (log, _capturing) = Log::capture();
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(log.lines("an artifact's intent is gone").len(), 1);
    assert_eq!(w.groups.calls(), 1);
}

#[tokio::test]
async fn a_store_failure_reading_the_group_files_nothing() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.groups.answer(Answer::Fail);
    let (log, _capturing) = Log::capture();
    assert!(w.service.file_from(&agent).await.is_empty());
    let lines = log.lines("the group of an artifact's intent could not be read");
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("unreadable"), "{lines:?}");
    assert!(!lines[0].contains("made to fail"), "{lines:?}");
}

#[tokio::test]
async fn an_agent_back_at_work_is_not_read() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    let mut idle = agent.clone();
    idle.state = AgentState::Idle;
    assert!(w.service.file_from(&idle).await.is_empty());
    assert_eq!(w.groups.calls(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_turn_ends_in_a_row_file_once() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.service.follow();
    let release = w.groups.hold();
    w.turn_end(&agent).await;
    w.until_calls(1).await;
    w.turn_end(&agent).await;
    // The second turn end waits behind the first filing.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.groups.calls(), 1);
    drop(release);
    w.until_calls(2).await;
    w.until_filed(&agent, 1).await;
    assert_eq!(w.of(&agent).await.len(), 1);
    assert_eq!(w.groups.most.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_lagged_listener_reads_every_open_agent() {
    let w = World::with_bus(2).await;
    let agent = w.stored(AgentState::Idle).await;
    w.service.follow();
    // The first sweep reads the idle agent, whose folder is empty, and its
    // filing ends before anything is written.
    w.until_calls(1).await;
    w.until_idle().await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.store
        .update_agent_state(agent.id, AgentState::Working)
        .await
        .unwrap();
    let mut working = agent.clone();
    working.state = AgentState::Working;
    w.bus.publish(EventKind::AgentUpdated(working));
    w.store
        .update_agent_state(agent.id, AgentState::Idle)
        .await
        .unwrap();
    // Published with no await between them: the turn end is evicted.
    w.bus.publish(EventKind::AgentUpdated(agent.clone()));
    for _ in 0..3 {
        w.bus.publish(EventKind::SecretsUpdated {});
    }
    w.until_filed(&agent, 1).await;
}

#[tokio::test]
async fn follow_files_what_open_agents_left_before_the_daemon_started() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("plan.md"), "# The plan\n");
    w.service.follow();
    let filed = w.until_filed(&agent, 1).await;
    assert_eq!(filed[0].kind, ArtifactKind::Plan);
    assert_eq!(filed[0].title, "The plan");
}

#[tokio::test]
async fn a_sweep_skips_an_agent_mid_turn() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.service.follow();
    w.barrier().await;
    assert_eq!(w.groups.calls(), 1);
    assert!(w.of(&agent).await.is_empty());
    w.set_state(&agent, AgentState::Idle).await;
    w.until_filed(&agent, 1).await;
}

#[tokio::test]
async fn a_second_agent_on_the_same_intent_files_the_same_document_as_its_own() {
    let w = World::new().await;
    let first = w.stored(AgentState::Idle).await;
    write(&folder(&first).join("design.md"), "# Flow\n");
    let firsts = w.service.file_from(&first).await;
    assert_eq!(firsts.len(), 1);
    let mut second = w.agent(AgentState::Idle);
    second.intent_id = first.intent_id;
    second.worktree_path = first.worktree_path.clone();
    w.store.insert_agent(&second).await.unwrap();
    // The same document, in the same folder, read for another maker: its own artifact,
    // which supersedes the first's, while the daemon runs as after a restart.
    let seconds = w.service.file_from(&second).await;
    assert_eq!(seconds.len(), 1);
    assert_eq!(seconds[0].made_by.agent, Some(second.id));
    assert_eq!(seconds[0].supersedes, Some(firsts[0].id));
    // Each maker files it once.
    assert!(w.service.file_from(&second).await.is_empty());
    assert!(w.service.file_from(&first).await.is_empty());
    assert_eq!(w.of(&first).await.len(), 2);
}

#[tokio::test]
async fn the_listener_never_keeps_the_daemon_from_its_idle_exit() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.service.follow();
    w.turn_end(&agent).await;
    w.until_filed(&agent, 1).await;
    // A filing counts while it runs; the listener never does.
    let deadline = tokio::time::Instant::now() + WAIT;
    while w.tasks.active_count() > 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the daemon's task scope still counts {} tasks once nothing is filed",
            w.tasks.active_count()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_bare_findings_md_is_a_review_with_its_findings() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    write(
        &folder(&agent).join("findings.md"),
        "# Review of the flow list\n\
         - [major] src/flows/store.rs:42: the lock is held across an await\n\
         - [note] fine otherwise\n\
         - [urgent] not a severity\n",
    );
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].kind, ArtifactKind::Review);
    assert_eq!(filed[0].title, "Review of the flow list");
    let Some(helmsmith_protocol::artifacts::ArtifactBody::Review(review)) = &filed[0].body else {
        panic!("no findings in {:?}", filed[0].body);
    };
    assert_eq!(review.findings.len(), 2);
    assert_eq!(review.findings[0].line, Some(42));
    assert_eq!(review.unread_lines, 1);
}

/// A world whose service keeps artifacts within `limits`.
async fn world_with(limits: StorageLimits) -> World {
    World::build(256, limits).await
}

#[tokio::test]
async fn an_unchanged_folder_copies_nothing_on_the_second_turn_end() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    let tour = folder(&agent).join("tour");
    write(&tour.join("tour.json"), TOUR);
    manifest(&tour, "code_tour", &["tour.json"]);
    assert_eq!(w.service.file_from(&agent).await.len(), 2);
    let staged = w.service.staged_count();
    assert_eq!(staged, 2);
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(
        w.service.staged_count(),
        staged,
        "an unchanged artifact was copied again"
    );
    // A change is copied, and only it.
    write(&folder(&agent).join("design.md"), "# Flow, again\n");
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
    assert_eq!(w.service.staged_count(), staged + 1);
}

#[tokio::test]
async fn a_filing_past_its_budget_stops_at_the_budget() {
    let w = world_with(StorageLimits {
        file_bytes: 128,
        artifact_bytes: 128,
        owner_bytes: 1024,
        total_bytes: 4096,
    })
    .await;
    let agent = w.stored(AgentState::Idle).await;
    for name in ["a", "b", "c"] {
        let dir = folder(&agent).join(name);
        write(
            &dir.join("plan.md"),
            &format!("# Plan {name}\n{}", "x".repeat(90)),
        );
        manifest(&dir, "plan", &["plan.md"]);
    }
    let (log, _capturing) = Log::capture();
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
    assert_eq!(w.service.staged_count(), 1, "staged past the budget");
    assert_eq!(log.lines("a filing's budget was spent").len(), 1);
    // The next turn end goes on where this one stopped.
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
    assert_eq!(w.of(&agent).await.len(), 3);
}

#[tokio::test]
async fn at_the_runtime_s_limit_nothing_is_staged() {
    let w = world_with(StorageLimits {
        file_bytes: 1024,
        artifact_bytes: 1024,
        owner_bytes: 4096,
        total_bytes: 100,
    })
    .await;
    let first = w.stored(AgentState::Idle).await;
    write(&folder(&first).join("design.md"), &"x".repeat(100));
    assert_eq!(w.service.file_from(&first).await.len(), 1);
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    let staged = w.service.staged_count();
    let (log, _capturing) = Log::capture();
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(
        w.service.staged_count(),
        staged,
        "a file was copied at the limit"
    );
    let lines = log.lines("This runtime's artifacts are at their 32 GiB limit.");
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[tokio::test]
async fn a_filing_that_panics_does_not_stop_the_agent_s_next_filing() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Flow\n");
    w.service.follow();
    w.groups.answer(Answer::Panic);
    w.turn_end(&agent).await;
    w.until_calls(1).await;
    w.until_idle().await;
    w.turn_end(&agent).await;
    w.until_filed(&agent, 1).await;
}

#[tokio::test]
async fn the_scope_s_cancel_ends_the_listener() {
    let w = World::new().await;
    w.service.follow();
    w.until_idle().await;
    assert!(Arc::strong_count(&w.service.inner) > 1, "no listener runs");
    w.tasks.cancel();
    let deadline = tokio::time::Instant::now() + WAIT;
    while Arc::strong_count(&w.service.inner) > 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the listener still holds the service after the scope's cancel"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_file_that_grows_during_the_copy_stops_at_the_budget() {
    let w = world_with(StorageLimits {
        file_bytes: 1024,
        artifact_bytes: 100,
        owner_bytes: 4096,
        total_bytes: 8192,
    })
    .await;
    let agent = w.stored(AgentState::Idle).await;
    write(
        &folder(&agent).join("design.md"),
        &format!("# Design\n{}", "d".repeat(51)),
    );
    let plan = folder(&agent).join("plan.md");
    write(&plan, "# Plan\n");
    // Once surveyed at 7 bytes, the plan grows to 90 before it is copied:
    // with 60 bytes of the budget spent, it no longer fits.
    let growing = plan.clone();
    w.service.set_after_survey(Box::new(move |key| {
        if key == "doc:plan.md" {
            std::fs::write(&growing, format!("# Plan\n{}", "p".repeat(83))).unwrap();
        }
    }));
    let filed = w.service.file_from(&agent).await;
    let kinds: Vec<ArtifactKind> = filed.iter().map(|a| a.kind).collect();
    assert_eq!(
        kinds,
        [ArtifactKind::Design],
        "the grown plan passed the budget"
    );
    let kept: u64 = w
        .of(&agent)
        .await
        .iter()
        .flat_map(|a| a.files.iter().map(|f| f.bytes))
        .sum();
    assert!(kept <= 100, "{kept} bytes kept past a budget of 100");
}

fn small_budget() -> StorageLimits {
    StorageLimits {
        file_bytes: 1024,
        artifact_bytes: 128,
        owner_bytes: 8192,
        total_bytes: 16384,
    }
}

#[tokio::test]
async fn an_oversized_first_artifact_does_not_block_a_small_second_one() {
    let w = world_with(small_budget()).await;
    let agent = w.stored(AgentState::Idle).await;
    write(&folder(&agent).join("design.md"), &"d".repeat(500));
    write(&folder(&agent).join("plan.md"), "# Plan\n");
    let (log, _capturing) = Log::capture();
    let filed = w.service.file_from(&agent).await;
    let kinds: Vec<ArtifactKind> = filed.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ArtifactKind::Plan]);
    assert_eq!(log.lines("an artifact folder was not filed").len(), 1);
}

#[tokio::test]
async fn a_candidate_past_the_budget_s_rest_lets_a_smaller_one_through() {
    let w = world_with(small_budget()).await;
    let agent = w.stored(AgentState::Idle).await;
    for (name, extra) in [("a", 90), ("b", 90), ("c", 0)] {
        let dir = folder(&agent).join(name);
        write(
            &dir.join("plan.md"),
            &format!("# Plan {name}\n{}", "x".repeat(extra)),
        );
        manifest(&dir, "plan", &["plan.md"]);
    }
    let titles: Vec<String> = w
        .service
        .file_from(&agent)
        .await
        .into_iter()
        .map(|a| a.title)
        .collect();
    assert_eq!(titles, ["Flow list", "Flow list"]);
    assert_eq!(
        w.service.staged_count(),
        2,
        "b, past the budget, was staged"
    );
}

#[tokio::test]
async fn a_refused_candidate_is_not_copied_again_next_turn() {
    let w = World::new().await;
    let agent = w.stored(AgentState::Idle).await;
    // A design that lacks its design.md is refused at its commit.
    let bad = folder(&agent).join("bad");
    write(&bad.join("notes.md"), "notes");
    manifest(&bad, "design", &["notes.md"]);
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(w.service.staged_count(), 1);
    assert!(w.service.file_from(&agent).await.is_empty());
    assert_eq!(
        w.service.staged_count(),
        1,
        "the refused folder was copied again"
    );
    // Once it changes, it is looked at again.
    write(&bad.join("design.md"), "# Design\n");
    manifest(&bad, "design", &["notes.md", "design.md"]);
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
}

#[tokio::test]
async fn made_by_names_the_agent_s_role() {
    let w = World::new().await;
    let mut agent = w.agent(AgentState::Working);
    agent.role = helmsmith_protocol::skill_packs::RoleName::new("reviewer");
    w.store.insert_agent(&agent).await.unwrap();
    let plain = w.stored(AgentState::Working).await;
    write(&folder(&agent).join("design.md"), "# Findings\n");
    write(&folder(&plain).join("design.md"), "# Notes\n");
    w.service.follow();
    w.turn_end(&agent).await;
    w.turn_end(&plain).await;
    let filed = w.until_filed(&agent, 1).await;
    assert_eq!(filed[0].made_by.agent, Some(agent.id));
    assert_eq!(filed[0].made_by.role, agent.role);
    let other = w.until_filed(&plain, 1).await;
    assert_eq!(other[0].made_by.role, None);
}

// ---- a reviewer that changed files ----

#[tokio::test]
async fn a_reviewer_that_changed_files_is_marked() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Changed);
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].use_, ArtifactUse::ChangedFiles);
    // At the turn's end, before the commit, and once the filing's last commit is done.
    assert_eq!(w.changes.asked(), 3);
    assert_eq!(
        ArtifactUse::ChangedFiles.sentence(),
        Some("This review changed files; its findings were not used.")
    );
}

#[tokio::test]
async fn an_unreadable_copy_marks_the_review() {
    let w = World::new().await;
    let agent = w.with_role(Some("checker")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unread);
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed[0].use_, ArtifactUse::ChangesUnread);
    assert_eq!(
        ArtifactUse::ChangesUnread.sentence(),
        Some("This review's working copies could not be read; its findings were not used.")
    );
    assert_eq!(ArtifactUse::Used.sentence(), None);
}

#[tokio::test]
async fn a_builder_is_never_asked() {
    let w = World::new().await;
    w.changes.answer(CopiesChanged::Changed);
    for role in [Some("builder"), None] {
        let agent = w.with_role(role).await;
        write(&folder(&agent).join("design.md"), "# Design\n");
        let filed = w.service.file_from(&agent).await;
        assert_eq!(filed[0].use_, ArtifactUse::Used, "{role:?}");
    }
    assert_eq!(w.changes.asked(), 0);
}

#[tokio::test]
async fn a_later_change_raises_the_findings_already_filed() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unchanged);
    let first = w.service.file_from(&agent).await;
    assert_eq!(first[0].use_, ArtifactUse::Used);
    // A later turn changes files and leaves findings.md as it was: the artifact already
    // filed is raised, and nothing is filed again.
    w.changes.answer(CopiesChanged::Changed);
    assert!(w.service.file_from(&agent).await.is_empty());
    let stored = w.of(&agent).await;
    assert_eq!(stored.len(), 1, "no new artifact");
    assert_eq!(stored[0].id, first[0].id);
    assert_eq!(stored[0].use_, ArtifactUse::ChangedFiles);
}

#[tokio::test]
async fn the_mark_survives_a_restart() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unchanged);
    let first = w.service.file_from(&agent).await;
    assert_eq!(first.len(), 1);
    // After a restart nothing is remembered: the same bytes are staged, found unchanged,
    // and the artifact kept is raised.
    let restarted = w.reopened().await;
    w.changes.answer(CopiesChanged::Changed);
    assert!(restarted.file_from(&agent).await.is_empty());
    let stored = w.of(&agent).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].use_, ArtifactUse::ChangedFiles);
}

// ---- a check that is skipped, and one made again before the commit ----

#[tokio::test]
async fn a_reviewer_back_at_work_before_its_check_keeps_unread() {
    let w = World::new().await;
    let reviewer = w.with_role(Some("reviewer")).await;
    write(&folder(&reviewer).join("findings.md"), "# Findings\n");
    // Its next turn started before the check of the last one's end ran.
    w.store
        .update_agent_state(reviewer.id, AgentState::Working)
        .await
        .unwrap();
    assert!(w.service.file_from(&reviewer).await.is_empty());
    assert_eq!(w.changes.skipped(), 1, "a skipped check is kept as unread");
    // A builder has no mark to keep.
    let builder = w.with_role(Some("builder")).await;
    w.store
        .update_agent_state(builder.id, AgentState::Working)
        .await
        .unwrap();
    assert!(w.service.file_from(&builder).await.is_empty());
    assert_eq!(w.changes.skipped(), 1);
}

#[tokio::test]
async fn files_changed_between_staging_and_commit_mark_it_changed() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unchanged);
    let changes = w.changes.clone();
    // The copies change once the turn's end was checked, before the commit.
    w.service
        .set_after_survey(Box::new(move |_| changes.answer(CopiesChanged::Changed)));
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 1);
    assert_eq!(
        filed[0].use_,
        ArtifactUse::ChangedFiles,
        "the stricter mark"
    );
}

#[tokio::test]
async fn an_unchanged_check_before_the_commit_never_lifts_the_first() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unread);
    let changes = w.changes.clone();
    w.service
        .set_after_survey(Box::new(move |_| changes.answer(CopiesChanged::Unchanged)));
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed[0].use_, ArtifactUse::ChangesUnread);
}

#[tokio::test]
async fn a_reviewer_at_work_again_before_the_commit_files_nothing() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    // Back at work while the check before the commit runs.
    w.changes.busy_at(&w.store, agent.id, 2);
    assert!(w.service.file_from(&agent).await.is_empty());
    assert!(w.of(&agent).await.is_empty(), "the filing was left");
    // Its next turn's end files it.
    w.store
        .update_agent_state(agent.id, AgentState::Idle)
        .await
        .unwrap();
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
}

// ---- the mark covers the whole filing ----

#[tokio::test]
async fn a_mark_raised_later_in_a_filing_covers_what_it_filed_before() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    write(&folder(&agent).join("design.md"), "# Design\n");
    w.changes.answer(CopiesChanged::Unchanged);
    // The copies change between the first artifact's commit and the second's.
    let (changes, surveys) = (w.changes.clone(), Arc::new(AtomicUsize::new(0)));
    w.service.set_after_survey(Box::new(move |_| {
        if surveys.fetch_add(1, Ordering::SeqCst) == 1 {
            changes.answer(CopiesChanged::Changed);
        }
    }));
    let filed = w.service.file_from(&agent).await;
    assert_eq!(filed.len(), 2);
    assert!(
        filed.iter().all(|a| a.use_ == ArtifactUse::ChangedFiles),
        "{:?}",
        filed.iter().map(|a| a.use_).collect::<Vec<_>>()
    );
    let stored = w.of(&agent).await;
    assert_eq!(stored.len(), 2);
    assert!(stored.iter().all(|a| a.use_ == ArtifactUse::ChangedFiles));
    // Metadata only: nothing is filed again, now or after a restart.
    assert!(w.service.file_from(&agent).await.is_empty());
    let restarted = w.reopened().await;
    assert!(restarted.file_from(&agent).await.is_empty());
    assert_eq!(w.of(&agent).await.len(), 2);
}

// ---- marks raised by maker ----

#[tokio::test]
async fn a_marked_reviewer_whose_folder_is_now_empty_still_raises_its_artifacts() {
    let w = World::new().await;
    let agent = w.with_role(Some("reviewer")).await;
    write(&folder(&agent).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unchanged);
    assert_eq!(w.service.file_from(&agent).await.len(), 1);
    // A later turn changed files and removed its findings: nothing is left to walk.
    std::fs::remove_file(folder(&agent).join("findings.md")).unwrap();
    w.changes.answer(CopiesChanged::Changed);
    assert!(w.service.file_from(&agent).await.is_empty());
    let stored = w.of(&agent).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].use_, ArtifactUse::ChangedFiles);
}

#[tokio::test]
async fn another_maker_s_identical_artifact_keeps_its_mark_and_a_new_one_is_filed() {
    let w = World::new().await;
    let builder = w.with_role(Some("builder")).await;
    write(&folder(&builder).join("design.md"), "# Design\n");
    let built = w.service.file_from(&builder).await;
    assert_eq!(built.len(), 1);
    // A reviewer of the same intent, which changed files, leaves the same document. Read
    // by a service that remembers nothing of the builder's filing, the commit decides.
    let mut reviewer = w.agent(AgentState::Idle);
    reviewer.intent_id = builder.intent_id;
    reviewer.role = helmsmith_protocol::skill_packs::RoleName::new("reviewer");
    w.store.insert_agent(&reviewer).await.unwrap();
    write(&folder(&reviewer).join("design.md"), "# Design\n");
    w.changes.answer(CopiesChanged::Changed);
    let restarted = w.reopened().await;
    let reviewed = restarted.file_from(&reviewer).await;
    assert_eq!(
        reviewed.len(),
        1,
        "same content from another maker is filed"
    );
    assert_eq!(reviewed[0].made_by.agent, Some(reviewer.id));
    assert_eq!(reviewed[0].use_, ArtifactUse::ChangedFiles);
    assert_eq!(reviewed[0].supersedes, Some(built[0].id));
    // The builder's own artifact keeps its mark.
    let kept = restarted
        .get(built[0].id)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("the builder's artifact"));
    assert_eq!(kept.use_, ArtifactUse::Used);
}

#[tokio::test]
async fn a_reviewer_back_at_work_before_its_check_has_what_it_filed_marked_unread() {
    let w = World::new().await;
    let reviewer = w.with_role(Some("reviewer")).await;
    write(&folder(&reviewer).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unchanged);
    assert_eq!(
        w.service.file_from(&reviewer).await[0].use_,
        ArtifactUse::Used
    );
    // Its next turn starts before the end of this one is checked.
    w.store
        .update_agent_state(reviewer.id, AgentState::Working)
        .await
        .unwrap();
    assert!(w.service.file_from(&reviewer).await.is_empty());
    let stored = w.of(&reviewer).await;
    assert_eq!(stored[0].use_, ArtifactUse::ChangesUnread);
}

// ---- no laundering of a mark through another agent ----

/// An agent of `of`'s intent with `role`, working in a folder of its own.
async fn another_of(w: &World, of: &Agent, role: Option<&str>) -> Agent {
    let mut other = w.agent(AgentState::Idle);
    other.intent_id = of.intent_id;
    other.role = role.and_then(helmsmith_protocol::skill_packs::RoleName::new);
    w.store.insert_agent(&other).await.unwrap();
    other
}

#[tokio::test]
async fn another_agent_s_identical_file_takes_the_marked_one_s_mark() {
    let w = World::new().await;
    let reviewer = w.with_role(Some("reviewer")).await;
    write(&folder(&reviewer).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Changed);
    let marked = w.service.file_from(&reviewer).await;
    assert_eq!(marked[0].use_, ArtifactUse::ChangedFiles);
    // Another agent files the identical file: the mark is not washed off.
    let builder = another_of(&w, &reviewer, None).await;
    write(&folder(&builder).join("findings.md"), "# Findings\n");
    let theirs = w.service.file_from(&builder).await;
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].supersedes, Some(marked[0].id));
    assert_eq!(theirs[0].use_, ArtifactUse::ChangedFiles);
}

#[tokio::test]
async fn a_later_raise_reaches_the_same_content_filed_after_it() {
    let w = World::new().await;
    let reviewer = w.with_role(Some("reviewer")).await;
    write(&folder(&reviewer).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Unchanged);
    let first = w.service.file_from(&reviewer).await;
    assert_eq!(first[0].use_, ArtifactUse::Used);
    let builder = another_of(&w, &reviewer, None).await;
    write(&folder(&builder).join("findings.md"), "# Findings\n");
    let second = w.service.file_from(&builder).await;
    assert_eq!(second[0].use_, ArtifactUse::Used);
    // The reviewer is marked later: its artifact and the same content after it are raised.
    w.changes.answer(CopiesChanged::Changed);
    assert!(w.service.file_from(&reviewer).await.is_empty());
    let stored = w.of(&reviewer).await;
    assert_eq!(stored.len(), 2);
    assert!(
        stored.iter().all(|a| a.use_ == ArtifactUse::ChangedFiles),
        "{:?}",
        stored.iter().map(|a| a.use_).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn the_same_content_after_another_takes_every_earlier_copy_s_mark() {
    let w = World::new().await;
    let reviewer = w.with_role(Some("reviewer")).await;
    write(&folder(&reviewer).join("findings.md"), "# Findings\n");
    w.changes.answer(CopiesChanged::Changed);
    assert_eq!(
        w.service.file_from(&reviewer).await[0].use_,
        ArtifactUse::ChangedFiles
    );
    // Another agent files other content over it, clean.
    let builder = another_of(&w, &reviewer, None).await;
    write(&folder(&builder).join("findings.md"), "# Other findings\n");
    assert_eq!(
        w.service.file_from(&builder).await[0].use_,
        ArtifactUse::Used
    );
    // A third files the first content again: the newest is clean, an earlier copy is not.
    let third = another_of(&w, &reviewer, None).await;
    write(&folder(&third).join("findings.md"), "# Findings\n");
    let again = w.service.file_from(&third).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].use_, ArtifactUse::ChangedFiles);
}
