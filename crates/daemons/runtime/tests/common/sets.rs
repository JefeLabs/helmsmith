//! What the tests of working copies share: the daemon's git, kept from the system's and the
//! user's configuration for the whole test binary; a service world with its repositories
//! ([`SetFx`]); a folder made read-only for a test ([`ReadOnly`]); and a git that writes down
//! where it ran ([`GitRuns`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use chrono::Utc;
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_contracts::agent::TurnRequest;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, ChatMessage, Isolation, Repo, Role,
};
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::parts::{Part, PartKind};
use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::messages::MessageRows;
use helmsmith_runtime::agents::rows::working_copies::{CopyRow, WorkingCopyRows};
use helmsmith_runtime::copy_settings::LOCAL_SETTINGS;
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::git;
use helmsmith_runtime::intents::rows::intents::{repository_users, IntentRows};
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig, PolishRunner};
use helmsmith_runtime::paths::{Paths, UnitKey};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::secrets::{AgentEnv, AgentEnvSource};
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use tempfile::TempDir;

use super::{scratch_git, scratch_repo};

/// Makes the daemon's git, for this whole test binary, a wrapper that keeps git from the
/// system's and the user's configuration. Called first, outside any `with_git_program`.
///
/// The wrapper is written once per binary in cargo's own scratch folder, with an empty home
/// of its own, and exports what `common::agent_files::World`'s stand-in exports before it
/// runs the real git: so neither configuration reaches a command the daemon runs, in any of
/// its tasks. The daemon's git is set once for the process; when something set it first,
/// every call panics.
pub fn daemon_git() {
    let wrapper = daemon_git_wrapper();
    git::set_program(wrapper.to_path_buf());
    assert!(
        git::program_file().as_deref() == Some(wrapper),
        "the daemon's git is not the tests' wrapper: something set it first"
    );
}

/// [`daemon_git`]'s wrapper, written once per binary and set as nothing: for a test binary
/// whose other tests run the daemon's own git, to be given to one test's task alone
/// (`with_git_program`).
pub fn daemon_git_wrapper() -> &'static Path {
    static WRAPPER: OnceLock<PathBuf> = OnceLock::new();
    WRAPPER.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("daemon-git-{}", env!("CARGO_CRATE_NAME")));
        std::fs::create_dir_all(dir.join("home/.config"))
            .unwrap_or_else(|e| panic!("could not make the daemon git's folder: {e}"));
        let real = git::programs_to_test()
            .into_iter()
            .next()
            .map(|(program, _)| program)
            .unwrap_or_else(|| panic!("no git to test with"));
        let home = dir.join("home");
        let body = format!(
            "export HOME='{home}' XDG_CONFIG_HOME='{home}/.config' GIT_CONFIG_NOSYSTEM=1 \
             GIT_CONFIG_GLOBAL=/dev/null\nexec '{real}' \"$@\"",
            home = home.display(),
            real = real.display(),
        );
        helmsmith_test_support::shell_script(&dir.join("git"), &body)
    })
}

/// An agent environment that is always the same.
struct FixedEnv(AgentEnv);

#[async_trait::async_trait]
impl AgentEnvSource for FixedEnv {
    async fn container_git(
        &self,
    ) -> Result<Option<helmsmith_runtime::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(self.0.clone())
    }
}

/// A polish runner that only records the passes it is asked to start.
#[derive(Default)]
pub struct Recorder(pub Mutex<Vec<(IntentId, u8)>>);

impl PolishRunner for Recorder {
    fn start(&self, id: IntentId, pass: u8) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, pass));
    }
}

/// The service world of `intents.rs`' `build`, cut to what the tests of sets use: an
/// in-memory store, the bus, the folders of a scratch home, the agents over the tests' fake
/// harness, and the intents, whose polish runner only records.
pub struct SetFx {
    pub tmp: TempDir,
    pub store: Store,
    pub bus: EventBus,
    pub paths: Paths,
    pub agents: AgentService,
    pub intents: IntentService,
    /// The agents' harness: with its empty script, each turn records its request and then
    /// fails.
    pub harness: Arc<FakeHarness>,
    /// The polish passes the intents were asked to start.
    pub recorder: Arc<Recorder>,
}

impl SetFx {
    /// Calls [`daemon_git`] first.
    pub async fn new() -> SetFx {
        Self::build(false).await
    }

    /// As [`Self::new`], with the store in a file of the scratch folder, so that a test can
    /// write a row the store cannot read ([`Self::write_repo_unreadable`]).
    pub async fn on_disk() -> SetFx {
        Self::build(true).await
    }

    /// The store's file of a world made [`Self::on_disk`].
    fn db_file(tmp: &TempDir) -> PathBuf {
        tmp.path().join("smithagents.db")
    }

    /// As [`Self::new`], its agents given `env` as the agent environment of every turn.
    pub async fn with_env(env: AgentEnv) -> SetFx {
        Self::build_with(false, Some(Arc::new(FixedEnv(env)))).await
    }

    async fn build(on_disk: bool) -> SetFx {
        Self::build_with(on_disk, None).await
    }

    async fn build_with(on_disk: bool, agent_env: Option<Arc<dyn AgentEnvSource>>) -> SetFx {
        daemon_git();
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let store = if on_disk {
            Store::open(&Self::db_file(&tmp)).await
        } else {
            Store::open_in_memory().await
        }
        .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(256);
        let tasks = TaskScope::new();
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home folders: {e:?}"));
        let harness = Arc::new(FakeHarness::scripted(Vec::new()));
        let agents = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: DeltaHub::new(),
            harness: harness.clone(),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: tasks.clone(),
            repo_coord: RepoCoordinator::new(
                store.clone(),
                paths.clone(),
                repository_users(&store),
            ),
            limits: None,
            programs: None,
            agent_env,
        });
        let recorder = Arc::new(Recorder::default());
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness: harness.clone(),
            agents: agents.clone(),
            paths: paths.clone(),
            kicker: None,
            tasks,
        })
        .with_polish_runner(recorder.clone());
        SetFx {
            tmp,
            store,
            bus,
            paths,
            agents,
            intents,
            harness,
            recorder,
        }
    }

    /// The polish passes asked for so far: `(intent, pass)`.
    pub fn polished(&self) -> Vec<(IntentId, u8)> {
        self.recorder
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The first turn request the harness was given, waiting at most 10 s for one.
    pub async fn first_request(&self) -> TurnRequest {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(first) = self.harness.requests().into_iter().next() {
                    return first;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the harness was given no turn"))
    }

    /// Sends `"go"` to agent `id`, and returns the first turn request the harness was given.
    pub async fn first_turn(&self, id: AgentId) -> TurnRequest {
        self.agents
            .send_message(id, "go".into())
            .await
            .unwrap_or_else(|e| panic!("the message was not sent: {e:?}"));
        self.first_request().await
    }

    /// Agent `id`'s row written with no start copy, as an agent made before the start copy
    /// was stored, through a connection of its own to the store's file: for a world made
    /// [`Self::on_disk`].
    pub async fn as_made_before(&self, id: AgentId) {
        let raw = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(Self::db_file(&self.tmp)),
        )
        .await
        .unwrap_or_else(|e| panic!("no connection to the store's file: {e}"));
        let written = sqlx::query("UPDATE agents SET start_copy = NULL WHERE id = ?")
            .bind(id.to_string())
            .execute(&raw)
            .await
            .unwrap_or_else(|e| panic!("the row was not written: {e}"));
        assert_eq!(written.rows_affected(), 1, "no row of {id}");
        raw.close().await;
    }

    /// A repository named `name` with source control on `main`, made with `scratch_repo`.
    pub async fn repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        scratch_repo(&dir);
        self.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e:?}"))
    }

    /// A repository named `name` with source control on `main` and no commit yet (`git init`
    /// alone), added as [`Self::repo`] adds one.
    pub async fn repo_with_no_commit(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        scratch_git(&dir, &["init", "-q", "-b", "main"]);
        self.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e:?}"))
    }

    /// An open agent in a sandbox (Strands Box) that works in `folder`, saved as a row as a
    /// build of the daemon before the checks would have saved it; it belongs to a plain folder
    /// added for it, `boxed`.
    pub async fn sandboxed_folder_agent_in(&self, folder: &Path) -> Agent {
        let boxed = self.plain("boxed").await;
        let agent = Agent {
            id: AgentId::new(),
            name: "Mercury".into(),
            color: AgentColor {
                l: 0.5,
                c: 0.25,
                h: 180.0,
            },
            repo_id: boxed.id,
            worktree_path: folder.to_path_buf(),
            branch: None,
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: Isolation::Folder,
            delivery: None,
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            }),
            model: None,
            effort: None,
            work_session_id: None,
            working_copies: Vec::new(),
            has_set: false,
            in_cli: None,
            role: None,
        };
        self.store
            .insert_agent(&agent)
            .await
            .unwrap_or_else(|e| panic!("the agent was not saved: {e:?}"));
        agent
    }

    /// A plain folder named `name`, added without source control.
    pub async fn plain(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        self.agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("the folder was not added: {e:?}"))
    }

    /// `repo` chosen as the runtime's META repository in Feedback's setting.
    pub async fn set_meta(&self, repo: &Repo) {
        self.store
            .set_setting(
                "feedback",
                &FeedbackSettings {
                    meta_repo_id: Some(repo.id),
                },
            )
            .await
            .unwrap_or_else(|e| panic!("META was not set: {e:?}"));
    }

    /// The branch checked out in `copy` (`git branch --show-current`).
    pub fn branch_of(&self, copy: &Path) -> String {
        scratch_git(copy, &["branch", "--show-current"])
            .trim()
            .to_owned()
    }

    /// `intents.start(id)`, and its agent read back.
    pub async fn start(&self, id: IntentId) -> Agent {
        let started = self
            .intents
            .start(id)
            .await
            .unwrap_or_else(|e| panic!("the intent did not start: {e:?} {e}"));
        let agent = started
            .agent_id
            .unwrap_or_else(|| panic!("the intent started with no agent"));
        self.store
            .get_agent(agent)
            .await
            .unwrap_or_else(|e| panic!("the agent was not read: {e:?}"))
            .unwrap_or_else(|| panic!("no agent {agent}"))
    }

    /// Leaves things as a failed start leaves them, so the intent can be started again:
    /// `agent` closed with `close_agent` once its first turn is over, the intent saved
    /// `Complete` with no agent.
    pub async fn as_after_a_failed_start(&self, id: IntentId, agent: &Agent) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.agents.turn_in_flight(agent.id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the agent's turn did not end"));
        self.agents
            .close_agent(agent.id)
            .await
            .unwrap_or_else(|e| panic!("the agent was not closed: {e:?}"));
        let mut intent = self
            .store
            .get_intent(id)
            .await
            .unwrap_or_else(|e| panic!("the intent was not read: {e:?}"))
            .unwrap_or_else(|| panic!("no intent {id}"));
        intent.state = IntentState::Complete;
        intent.agent_id = None;
        intent.sent_at = None;
        self.store
            .save_intent(&intent)
            .await
            .unwrap_or_else(|e| panic!("the intent was not saved: {e:?}"));
    }

    /// The row of repository `id` written as a later build could, with a kind of source
    /// control this build does not read, through a connection of its own to the store's file:
    /// for a world made [`Self::on_disk`].
    pub async fn write_repo_unreadable(&self, id: RepoId) {
        let raw = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(Self::db_file(&self.tmp)),
        )
        .await
        .unwrap_or_else(|e| panic!("no connection to the store's file: {e}"));
        let written = sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(r#"{"jj":{"default_branch":"main"}}"#)
            .bind(id.to_string())
            .execute(&raw)
            .await
            .unwrap_or_else(|e| panic!("the row was not written: {e}"));
        assert_eq!(written.rows_affected(), 1, "no row of {id}");
        raw.close().await;
    }

    /// The live row of `repo` in the intent's unit.
    pub async fn live_row(&self, id: IntentId, repo: RepoId) -> CopyRow {
        self.store
            .live_copies(UnitKey::Intent(id))
            .await
            .unwrap_or_else(|e| panic!("the copies were not read: {e:?}"))
            .into_iter()
            .find(|row| row.repo_id == repo)
            .unwrap_or_else(|| panic!("no live copy of {repo}"))
    }

    /// Agent `id`'s chat rows, in order.
    async fn chat_of(&self, id: AgentId) -> Vec<ChatMessage> {
        self.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("the messages could not be read: {e:?}"))
    }

    /// The text of each of agent `id`'s own rows (`Role::Assistant`), in order.
    pub async fn replies_of(&self, id: AgentId) -> Vec<String> {
        self.chat_of(id)
            .await
            .into_iter()
            .filter(|message| message.role == Role::Assistant)
            .map(|message| message.text)
            .collect()
    }

    /// The title of each notice part in agent `id`'s chat, in order.
    pub async fn notices_of(&self, id: AgentId) -> Vec<String> {
        self.chat_of(id)
            .await
            .iter()
            .filter_map(ChatMessage::decoded_part)
            .filter_map(|part| match part {
                Ok(Part::Notice(notice)) => Some(notice.title),
                Ok(_) => None,
                Err(e) => panic!("a part could not be read: {e:?}"),
            })
            .collect()
    }

    /// The kind of each part stored after the person's first message in agent `id`'s chat
    /// (`"notice"`, `"text"` and so on, as the kinds serialize), in order; a row stored
    /// before parts is `"text"`.
    pub async fn part_kinds_after_message(&self, id: AgentId) -> Vec<String> {
        let chat = self.chat_of(id).await;
        let first = chat
            .iter()
            .position(|message| message.role == Role::User)
            .unwrap_or_else(|| panic!("the person said nothing"));
        chat[first + 1..]
            .iter()
            .map(|message| {
                let kind = message.kind.unwrap_or(PartKind::Text);
                match serde_json::to_value(kind) {
                    Ok(serde_json::Value::String(word)) => word,
                    other => panic!("a kind is not a word: {other:?}"),
                }
            })
            .collect()
    }
}

/// Writes `text` to `name` in the repository at `repo` (its parent folders made first) and
/// commits it there with `scratch_git`.
pub fn commit_file(repo: &Path, name: &str, text: &str) {
    write_file(&repo.join(name), text.as_bytes());
    scratch_git(repo, &["add", name]);
    scratch_git(repo, &["commit", "-q", "-m", &format!("add {name}")]);
}

/// Waits until `done` holds, looking every 50 ms; panics after 10 s.
pub async fn wait_until(done: impl Fn() -> bool) {
    let until = tokio::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            tokio::time::Instant::now() < until,
            "what was waited for did not happen within 10 s"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Commits, in the repository at `repo`, a `.gitignore` that names the local settings file
/// ([`LOCAL_SETTINGS`]), so git ignores it there and in every copy made after.
pub fn ignore_local_settings(repo: &Path) {
    std::fs::write(repo.join(".gitignore"), format!("{LOCAL_SETTINGS}\n"))
        .unwrap_or_else(|e| panic!("no .gitignore: {e}"));
    scratch_git(repo, &["add", ".gitignore"]);
    scratch_git(repo, &["commit", "-q", "-m", "ignore the local settings"]);
}

/// Writes `bytes` to the file `path`, its parent folders made first.
pub fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("no folder: {e}"));
    }
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("no file: {e}"));
}

/// A folder made read-only (mode 0o555) for a test, its mode put back when it drops.
pub struct ReadOnly(PathBuf);

impl ReadOnly {
    pub fn new(dir: PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
            .unwrap_or_else(|e| panic!("the folder was not made read-only: {e}"));
        Self(dir)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// A git that writes, for each command, the folder it ran in (resolved) and its arguments
/// on one line of a file, then runs the daemon's git ([`daemon_git`]): given to one task
/// with `git::with_git_program`, for a test that asks where git ran.
pub struct GitRuns {
    pub program: PathBuf,
    log: PathBuf,
}

impl GitRuns {
    /// Written in `dir`, a folder of the test's own; calls [`daemon_git`] first.
    pub fn new(dir: &Path) -> GitRuns {
        daemon_git();
        let daemon = git::program_file().unwrap_or_else(|| panic!("no daemon git"));
        let log = dir.join("git-runs");
        let body = format!(
            "printf '%s|%s\\n' \"$(pwd -P)\" \"$*\" >> '{log}'\nexec '{daemon}' \"$@\"",
            log = log.display(),
            daemon = daemon.display(),
        );
        let program = helmsmith_test_support::shell_script(&dir.join("git-recording"), &body);
        GitRuns { program, log }
    }

    /// The arguments of each command run in `folder` itself (not below it), in order.
    pub fn in_folder(&self, folder: &Path) -> Vec<String> {
        let folder = std::fs::canonicalize(folder)
            .unwrap_or_else(|e| panic!("the folder could not be resolved: {e}"));
        let prefix = format!("{}|", folder.display());
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.strip_prefix(&prefix))
            .map(str::to_owned)
            .collect()
    }
}

/// What a sandboxed agent's branch would run on this computer, were it checked out as the
/// repository's configuration says: each canary writes its own marker.
pub struct Canaries {
    /// Written by the repository's `post-checkout` hook.
    pub hook: PathBuf,
    /// Written by the repository's `canary` smudge filter, which the branch's
    /// `.gitattributes` chooses for every file.
    pub filter: PathBuf,
}

/// The file [`plant_canaries`] commits beside the `.gitattributes`.
pub const AGENT_FILE: &str = "agent-notes.txt";

/// As a sandboxed agent would, commits in `checkout` (a checkout of the branch) a
/// `.gitattributes` choosing the filter `canary` for every file, and [`AGENT_FILE`]; then, as
/// the person's own setup, gives the repository at `repo` a `post-checkout` hook and the
/// `canary` smudge filter in its configuration, each writing its marker in `markers`.
/// Nothing runs them here.
pub fn plant_canaries(repo: &Path, checkout: &Path, markers: &Path) -> Canaries {
    write_file(&checkout.join(".gitattributes"), b"* filter=canary\n");
    write_file(&checkout.join(AGENT_FILE), b"written in the sandbox\n");
    scratch_git(checkout, &["add", "-A"]);
    scratch_git(checkout, &["commit", "-q", "-m", "the agent's work"]);
    std::fs::create_dir_all(markers).unwrap_or_else(|e| panic!("no folder for the markers: {e}"));
    let canaries = Canaries {
        hook: markers.join("hook-ran"),
        filter: markers.join("filter-ran"),
    };
    let hooks = repo.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks).unwrap_or_else(|e| panic!("no hooks folder: {e}"));
    helmsmith_test_support::shell_script(
        &hooks.join("post-checkout"),
        &format!("echo ran > '{}'", canaries.hook.display()),
    );
    let smudge = format!("echo ran > '{}'; cat", canaries.filter.display());
    scratch_git(repo, &["config", "filter.canary.smudge", &smudge]);
    canaries
}

impl Canaries {
    /// Neither marker is there.
    pub fn assert_none_ran(&self) {
        assert!(
            !self.hook.exists(),
            "the repository's post-checkout hook ran"
        );
        assert!(!self.filter.exists(), "the canary smudge filter ran");
    }

    /// The positive control: a plain detached checkout of `branch` in `repo`, at `place`, as
    /// the person's own git makes one, runs both canaries. Its worktree is removed after.
    pub fn assert_a_plain_checkout_runs_both(&self, repo: &Path, branch: &str, place: &Path) {
        let at = place.to_string_lossy().into_owned();
        scratch_git(repo, &["worktree", "add", "-q", "--detach", &at, branch]);
        let ran = (self.hook.exists(), self.filter.exists());
        scratch_git(repo, &["worktree", "remove", "--force", &at]);
        assert_eq!(
            ran,
            (true, true),
            "a plain checkout did not run the canaries"
        );
    }
}
