#![allow(dead_code)]
//! The flows' routes' tests: the flows service's own test helpers (a scratch
//! META made with the test's own git, the service over it, flows to keep),
//! copied from its crate, and the daemon's router over them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request};
use axum::Router;
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_runtime::api::{router, AppState};
use helmsmith_runtime::events::DeltaHub;
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use http_body_util::BodyExt;
use tower::ServiceExt;

use helmsmith_flow_spec::run_table::{Program, Programs};
use helmsmith_flows_service::{FlowId, FlowsParts, FlowsService, NoPrograms, ProgramsHere};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::feedback::{FeedbackSettings, FEEDBACK_KEY};
use helmsmith_protocol::flow::{FlowList, FlowPlace};
use helmsmith_protocol::ids::RepoId;
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::{json, Value};
use tempfile::TempDir;

/// What a helper outside a test takes for granted: it panics with what went
/// wrong.
pub trait Must<T> {
    fn must(self) -> T;
}

impl<T, E: std::fmt::Display> Must<T> for Result<T, E> {
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(e) => panic!("{e}"),
        }
    }
}

impl<T> Must<T> for Option<T> {
    fn must(self) -> T {
        match self {
            Some(value) => value,
            None => panic!("nothing was there"),
        }
    }
}

/// The id rule's sentence.
pub const ID_SENTENCE: &str = "A flow's id is lowercase letters, digits and hyphens, at most 63.";
/// A branch named `flows`.
pub const BRANCH_BLOCKED: &str =
    "A branch named flows exists in META, so no branch can be made under flows/.";
/// The line of a META git cannot read.
pub const META_UNREADABLE: &str =
    "git could not read META. Check that its folder is still a git repository.";

/// Points `HOME` and `XDG_CONFIG_HOME` at an empty folder and turns the
/// system configuration off, once, before any git of this binary runs: the
/// service's own git drops `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_NOSYSTEM`, so
/// without this it would read the developer's configuration and identity.
pub fn isolate_git_config() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "runtime-flows-{}-empty-home",
            env!("CARGO_CRATE_NAME")
        ));
        std::fs::create_dir_all(&home).must();
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", &home);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    });
}

/// git as a test runs it itself: no system or global configuration, the C
/// locale, no optional locks (so its `git status` never rewrites the index a
/// test compares), and an invented identity.
fn git_cmd(program: &Path, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_AUTHOR_NAME", "Flow Tester")
        .env("GIT_AUTHOR_EMAIL", "flows@example.invalid")
        .env("GIT_COMMITTER_NAME", "Flow Tester")
        .env("GIT_COMMITTER_EMAIL", "flows@example.invalid")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    for (name, value) in env {
        cmd.env(name, value);
    }
    cmd
}

fn finish(mut cmd: Command, args: &[&str], input: Option<&str>) -> std::process::Output {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .unwrap_or_else(|e| panic!("git did not start: {e}"));
    if let Some(text) = input {
        use std::io::Write;
        child.stdin.take().must().write_all(text.as_bytes()).must();
    }
    let out = child.wait_with_output().must();
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.first().copied().unwrap_or_default(),
        out.status
    );
    out
}

/// The test's git in `cwd`; stdout, trimmed. Panics on a non-zero exit.
pub fn scratch_git(cwd: &Path, args: &[&str]) -> String {
    scratch_git_env(cwd, args, &[])
}

/// [`scratch_git`] with more variables.
pub fn scratch_git_env(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = finish(git_cmd(Path::new("git"), cwd, args, env), args, None);
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// [`scratch_git`], stdout untrimmed.
pub fn scratch_git_raw(cwd: &Path, args: &[&str]) -> String {
    let out = finish(git_cmd(Path::new("git"), cwd, args, &[]), args, None);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// [`scratch_git`] with `input` on stdin.
pub fn scratch_git_stdin(cwd: &Path, args: &[&str], input: &str) -> String {
    let out = finish(git_cmd(Path::new("git"), cwd, args, &[]), args, Some(input));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// [`scratch_git`] run by `program`.
pub fn scratch_git_with(program: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = finish(git_cmd(program, cwd, args, &[]), args, None);
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// [`scratch_git_stdin`] run by `program`.
pub fn scratch_git_with_stdin(program: &Path, cwd: &Path, args: &[&str], input: &str) -> String {
    let out = finish(git_cmd(program, cwd, args, &[]), args, Some(input));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// The exit code of the test's git, for a test that checks git still works.
pub fn scratch_git_exit(cwd: &Path, args: &[&str]) -> i32 {
    git_cmd(Path::new("git"), cwd, args, &[])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .must()
        .code()
        .unwrap_or(-1)
}

static SCRATCH: AtomicUsize = AtomicUsize::new(0);

/// A name no other call of this binary gives.
fn fresh(prefix: &str) -> String {
    format!("{prefix}-{}", SCRATCH.fetch_add(1, Ordering::SeqCst))
}

/// A scratch META (`<dir>/shop-meta`, on `main`), named in feedback's
/// setting, with the runtime's home beside it.
pub struct Meta {
    pub dir: TempDir,
    pub root: PathBuf,
    pub origin: Option<PathBuf>,
    pub home: TempDir,
    pub store: Store,
    pub bus: EventBus,
    pub repo: RepoId,
}

/// A repository row for `path` on `main`, or a plain folder.
pub fn repo_row(path: &Path, git: bool) -> Repo {
    let source_control = if git {
        json!({"git": {"default_branch": "main"}})
    } else {
        Value::Null
    };
    serde_json::from_value(json!({
        "id": RepoId::new(), "path": path, "source_control": source_control,
        "created_at": "2026-12-20T00:00:00Z"}))
    .must()
}

impl Meta {
    /// META with one commit holding `shop.md`.
    pub async fn new() -> Meta {
        let meta = Meta::unborn().await;
        std::fs::write(meta.root.join("shop.md"), "META\n").must();
        scratch_git(&meta.root, &["add", "shop.md"]);
        scratch_git(&meta.root, &["commit", "-q", "-m", "first"]);
        meta
    }

    /// META with no commit: `main` is unborn.
    pub async fn unborn() -> Meta {
        let dir = tempfile::tempdir().must();
        scratch_git(dir.path(), &["init", "-q", "-b", "main", "shop-meta"]);
        let root = dir.path().join("shop-meta");
        scratch_git(&root, &["config", "user.name", "Flow Tester"]);
        scratch_git(&root, &["config", "user.email", "flows@example.invalid"]);
        scratch_git(&root, &["config", "credential.helper", ""]);
        let store = Store::open_in_memory().await.must();
        let row = repo_row(&root, true);
        store.insert_repo(&row).await.must();
        let meta = Meta {
            dir,
            root,
            origin: None,
            home: tempfile::tempdir().must(),
            store,
            bus: EventBus::new(256),
            repo: row.id,
        };
        meta.name().await;
        meta
    }

    /// [`Meta::new`] with a bare `<dir>/origin.git` as `origin`, pushed to and
    /// fetched, so `origin/main` exists.
    pub async fn with_origin() -> Meta {
        let mut meta = Meta::new().await;
        let origin = meta.dir.path().join("origin.git");
        scratch_git(
            meta.dir.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        scratch_git(
            &meta.root,
            &["remote", "add", "origin", origin.to_str().must()],
        );
        scratch_git(&meta.root, &["push", "-q", "origin", "main"]);
        scratch_git(&meta.root, &["fetch", "-q", "origin"]);
        meta.origin = Some(origin);
        meta
    }

    /// Names META in feedback's setting.
    pub async fn name(&self) {
        let settings = FeedbackSettings {
            meta_repo_id: Some(self.repo),
        };
        self.store.set_setting(FEEDBACK_KEY, &settings).await.must();
    }

    /// Clears feedback's setting and adds a second repository, so no META is
    /// implied.
    pub async fn unname(&self) {
        let settings = FeedbackSettings { meta_repo_id: None };
        self.store.set_setting(FEEDBACK_KEY, &settings).await.must();
        let other = self.dir.path().join(fresh("shop-web"));
        scratch_git(
            self.dir.path(),
            &["init", "-q", "-b", "main", other.to_str().must()],
        );
        self.store.insert_repo(&repo_row(&other, true)).await.must();
    }

    pub fn paths(&self) -> Paths {
        Paths {
            home: self.home.path().to_owned(),
        }
    }

    pub fn service(&self) -> FlowsService {
        self.service_with(Arc::new(NoPrograms))
    }

    pub fn service_with(&self, programs: Arc<dyn ProgramsHere>) -> FlowsService {
        FlowsService::new(FlowsParts {
            store: self.store.clone(),
            paths: self.paths(),
            bus: self.bus.clone(),
            tasks: TaskScope::new(),
            feedback: None,
            programs,
        })
    }

    /// The commit `rev` names.
    pub fn tip(&self, rev: &str) -> String {
        scratch_git(&self.root, &["rev-parse", rev])
    }

    /// The test's own commit on `branch` of `files` (a path, and its text or
    /// `None` to remove it), parented on the branch's tip, else `main`'s,
    /// made through an index of its own so the checkout stays as a person
    /// left it. Answers the new commit.
    pub fn commit(&self, branch: &str, files: &[(&str, Option<&str>)], message: &str) -> String {
        self.commit_with(branch, message, |index| {
            for (path, text) in files {
                match text {
                    Some(text) => {
                        let blob = self.blob(text);
                        let entry = format!("100644,{blob},{path}");
                        scratch_git_env(
                            &self.root,
                            &["update-index", "--add", "--cacheinfo", &entry],
                            &[("GIT_INDEX_FILE", index)],
                        );
                    }
                    None => {
                        scratch_git_env(
                            &self.root,
                            &["update-index", "--force-remove", path],
                            &[("GIT_INDEX_FILE", index)],
                        );
                    }
                }
            }
        })
    }

    /// Entries of `mode` (`120000`, a link; `160000`, a submodule) at each
    /// path, on `branch`, through the test's own index.
    pub fn commit_entries(&self, branch: &str, entries: &[(&str, &str)]) -> String {
        let main = self.tip("refs/heads/main");
        self.commit_with(branch, "entries", |index| {
            for (mode, path) in entries {
                let object = if *mode == "160000" {
                    main.clone()
                } else {
                    self.blob("target")
                };
                let entry = format!("{mode},{object},{path}");
                scratch_git_env(
                    &self.root,
                    &["update-index", "--add", "--cacheinfo", &entry],
                    &[("GIT_INDEX_FILE", index)],
                );
            }
        })
    }

    /// A blob of `text`.
    pub fn blob(&self, text: &str) -> String {
        scratch_git_stdin(&self.root, &["hash-object", "-w", "--stdin"], text)
    }

    fn commit_with(&self, branch: &str, message: &str, fill: impl FnOnce(&str)) -> String {
        let full = format!("refs/heads/{branch}");
        let exists =
            scratch_git_exit(&self.root, &["rev-parse", "--verify", "--quiet", &full]) == 0;
        let parent = self.tip(if exists { &full } else { "refs/heads/main" });
        let index = self.dir.path().join(fresh("index"));
        let index = index.to_str().must();
        scratch_git_env(
            &self.root,
            &["read-tree", &parent],
            &[("GIT_INDEX_FILE", index)],
        );
        fill(index);
        let tree = scratch_git_env(&self.root, &["write-tree"], &[("GIT_INDEX_FILE", index)]);
        let commit = scratch_git(
            &self.root,
            &["commit-tree", &tree, "-p", &parent, "-m", message],
        );
        scratch_git(&self.root, &["update-ref", &full, &commit]);
        std::fs::remove_file(index).must();
        commit
    }
}

/// A service over a runtime with no repository at all.
pub async fn service_without_meta(home: &Path) -> FlowsService {
    service_without_meta_and_bus(home).await.0
}

/// [`service_without_meta`], and its event bus.
pub async fn service_without_meta_and_bus(home: &Path) -> (FlowsService, EventBus) {
    let bus = EventBus::new(256);
    let service = FlowsService::new(FlowsParts {
        store: Store::open_in_memory().await.must(),
        paths: Paths {
            home: home.to_owned(),
        },
        bus: bus.clone(),
        tasks: TaskScope::new(),
        feedback: None,
        programs: Arc::new(NoPrograms),
    });
    (service, bus)
}

/// A service whose one repository is a plain folder, which is never META.
pub async fn service_with_plain_folder(home: &Path) -> FlowsService {
    let store = Store::open_in_memory().await.must();
    let folder = home.join("shop-docs");
    std::fs::create_dir_all(&folder).must();
    store.insert_repo(&repo_row(&folder, false)).await.must();
    FlowsService::new(FlowsParts {
        store,
        paths: Paths {
            home: home.to_owned(),
        },
        bus: EventBus::new(256),
        tasks: TaskScope::new(),
        feedback: None,
        programs: Arc::new(NoPrograms),
    })
}

/// Clones `origin` beside META, commits `path` there and pushes `main`.
/// META's own refs do not move.
pub fn push_from_another_clone(meta: &Meta, path: &str, text: &str) {
    let origin = meta.origin.as_ref().must();
    let other = meta.dir.path().join(fresh("other"));
    scratch_git(
        meta.dir.path(),
        &["clone", "-q", origin.to_str().must(), other.to_str().must()],
    );
    let file = other.join(path);
    std::fs::create_dir_all(file.parent().must()).must();
    std::fs::write(&file, text).must();
    scratch_git(&other, &["add", path]);
    scratch_git(&other, &["commit", "-q", "-m", "from another clone"]);
    scratch_git(&other, &["push", "-q", "origin", "main"]);
}

/// A `ProgramsHere` answering a fixed list.
pub struct Fixed(pub Vec<Program>);

#[async_trait::async_trait]
impl ProgramsHere for Fixed {
    async fn programs(&self) -> Programs {
        Programs {
            on_this_runtime: self.0.clone(),
        }
    }
}

/// flow-spec's `VALID_FLOW` with `id`: trigger `t` (manual), transform `a`
/// (literal 1), and `t -> a`.
pub fn demo(id: &str) -> Value {
    json!({
        "id": id,
        "nodes": [
            {"id": "t", "kind": "trigger", "config": {"kind": "manual"}},
            {"id": "a", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 1}}}
        ],
        "edges": [{"from": "t", "to": "a", "type": "sequence"}]
    })
}

/// [`demo`] with `a` an agent step on `adapter`.
pub fn agent_flow(id: &str, adapter: &str) -> Value {
    let mut flow = demo(id);
    flow["nodes"][1] = json!({"id": "a", "kind": "agent",
        "config": {"agent": {"id": "a", "role": "Builder", "adapter": adapter}}});
    flow
}

/// `flow` with `n` steps: the trigger, then transforms `s1…` in a chain.
pub fn with_steps(mut flow: Value, n: usize) -> Value {
    let mut nodes = vec![json!({"id": "t", "kind": "trigger", "config": {"kind": "manual"}})];
    let mut edges = Vec::new();
    let mut from = "t".to_owned();
    for i in 1..n {
        let id = format!("s{i}");
        nodes.push(json!({"id": id, "kind": "transform",
            "config": {"expression": {"kind": "literal", "value": 1}}}));
        edges.push(json!({"from": from, "to": id, "type": "sequence"}));
        from = id;
    }
    flow["nodes"] = Value::Array(nodes);
    flow["edges"] = Value::Array(edges);
    flow
}

/// Two-space JSON and a final newline, as a flow's file is written.
pub fn pretty(flow: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(flow).must())
}

pub fn id(text: &str) -> FlowId {
    FlowId::parse(text).must()
}

pub fn ids(list: &FlowList) -> Vec<String> {
    list.flows.iter().map(|f| f.id.clone()).collect()
}

/// Each flow's id, where, branch and revision.
pub fn places(list: &FlowList) -> Vec<(String, FlowPlace, Option<String>, String)> {
    list.flows
        .iter()
        .map(|f| (f.id.clone(), f.place, f.branch.clone(), f.revision.clone()))
        .collect()
}

pub fn unreadable(list: &FlowList) -> Vec<(String, String)> {
    list.unreadable
        .iter()
        .map(|u| (u.file.clone(), u.reason.clone()))
        .collect()
}

/// `lines`, which must not be empty: a check that none holds a value would
/// pass on nothing.
pub fn floored(lines: Vec<String>) -> Vec<String> {
    assert!(
        !lines.is_empty(),
        "the log holds no line to check, so a check that none holds a value would pass on nothing"
    );
    lines
}

/// What a person's checkout is: `HEAD`'s commit, `git status`, the bytes
/// of `.git/index`, and every working-tree file with its digest, sorted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub head: String,
    pub status: String,
    pub index: String,
    pub files: Vec<(String, String)>,
}

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn fingerprint(root: &Path) -> Fingerprint {
    let mut files = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).must() {
            let path = entry.must().path();
            if path.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).must().display().to_string();
                files.push((name, digest(&std::fs::read(&path).must())));
            }
        }
    }
    files.sort();
    Fingerprint {
        head: scratch_git(root, &["rev-parse", "HEAD"]),
        status: scratch_git(root, &["status", "--porcelain=v1", "--untracked-files=all"]),
        index: digest(&std::fs::read(root.join(".git/index")).must()),
        files,
    }
}

/// `git count-objects -v`: what objects the repository holds.
pub fn objects(root: &Path) -> String {
    scratch_git(root, &["count-objects", "-v"])
}

/// A file's or folder's permission bits.
pub fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).must().permissions().mode() & 0o777
}

/// A runtime-only flow's revision, worked out here from `sha2`, not from
/// the crate: `runtime:` and the first 12 hex digits of the SHA-256.
pub fn runtime_rev(bytes: &[u8]) -> String {
    format!("runtime:{}", &digest(bytes)[..12])
}

// ------------------------------------------------------------ the router

/// The daemon's token in these tests.
pub const TOKEN: &str = "flows-test-token";

/// The daemon's state with nothing in it but the flows: over `meta` (its
/// store and its runtime home), or none (`flows: None`).
pub async fn state(meta: Option<&Meta>, home: &Path) -> AppState {
    state_with(meta, home, None).await
}

/// The plugin manager: with `commands`, the embedded plugins, which find
/// their commands there; else none.
pub async fn plugins_for(
    store: &Store,
    bus: &EventBus,
    commands: Option<CommandFinder>,
) -> PluginManager {
    let (loaded, config) = match commands {
        Some(finder) => (
            embedded_plugins(),
            ManagerConfig {
                commands: finder,
                ..ManagerConfig::default()
            },
        ),
        None => (vec![], ManagerConfig::default()),
    };
    PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        loaded,
        config,
    )
    .await
    .must()
}

/// [`state`]; with `commands`, the daemon's embedded plugins find their
/// commands (the fake `gh`) there, and the flows use its feedback service
/// for their pull requests.
pub async fn state_with(
    meta: Option<&Meta>,
    home: &Path,
    commands: Option<CommandFinder>,
) -> AppState {
    let store = match meta {
        Some(meta) => meta.store.clone(),
        None => Store::open_in_memory().await.must(),
    };
    let bus = meta.map_or_else(|| EventBus::new(64), |m| m.bus.clone());
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: home.join("daemon-home"),
    };
    paths.ensure_dirs().must();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
    let harness = FakeHarness::scripted(vec![]);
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
        agent_env: None,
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
    let plugins = plugins_for(&store, &bus, commands.clone()).await;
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
        paths,
        tasks.clone(),
    );
    let flows = meta.map(|meta| {
        FlowsService::new(FlowsParts {
            store: meta.store.clone(),
            paths: meta.paths(),
            bus: meta.bus.clone(),
            tasks: tasks.clone(),
            feedback: commands.is_some().then(|| feedback.clone()),
            programs: Arc::new(NoPrograms),
        })
    });
    AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        flows,
        flow_runs: None,
        terminals: None,
        live: None,
        skill_packs: None,
        artifacts: None,
        routines: None,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    }
}

/// The router over [`state`] with the flows over `meta`; the daemon's own
/// home is in META's scratch folder.
pub async fn app(meta: &Meta) -> Router {
    router(state(Some(meta), &meta.dir.path().join("daemon")).await)
}

/// The router with no flows service, its home in `home`.
pub async fn app_without_flows(home: &Path) -> Router {
    router(state(None, home).await)
}

/// `method path` with the token and `body` as JSON: the status and the
/// answer's JSON (`Null` for none).
pub async fn call(app: &Router, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .must();
    let resp = app.clone().oneshot(req).await.must();
    let status = resp.status().as_u16();
    let bytes = resp.into_body().collect().await.must().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).must()
    };
    (status, json)
}

/// Each `request failed: ` line of `lines`, from that text on, whatever its
/// level, so what it says is compared; and each must be logged at `ERROR`,
/// so a line at another level fails here. The level is the layout's word
/// after the timestamp, so a message that says `ERROR` does not pass for it.
pub fn request_failed_lines(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| line.split_once("request failed: "))
        .map(|(before, logged)| {
            assert!(
                before.split_whitespace().nth(1) == Some("ERROR"),
                "a `request failed: ` line is logged at another level than ERROR"
            );
            logged.to_owned()
        })
        .collect()
}
