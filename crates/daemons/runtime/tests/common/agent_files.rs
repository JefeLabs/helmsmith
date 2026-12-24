//! The world of the agent's folder tests: a scratch folder, a stand-in for the daemon's git, a
//! store and the daemon's routes. Git runs only in the test's own repositories: the test's
//! calls run the real git with no configuration of this machine's, and the daemon's run a
//! stand-in that does the same. No daemon of the build is started.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::Utc;
use helmsmith_plugin_host::Secret;
use helmsmith_protocol::agent::{Agent, Repo, SourceControl};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_runtime::events::EventBus;
use helmsmith_runtime::git::{programs_to_test, with_git_program};
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::secrets::{AgentEnv, AgentEnvSource, GitCredential};
use helmsmith_runtime::store::Store;
use serde_json::Value;
use tempfile::TempDir;

use super::hosts::{agent_with, api_with_env, manager, Api};

/// The daemon's git in these tests. The daemon takes `GIT_CONFIG_*` out of what git is given,
/// so the stand-in keeps git from the system's and the user's configuration itself. It notes
/// each call in `<dir>/calls` and waits while `<dir>/slow` is there (20 s at most).
const STAND_IN: &str = r#"echo called >> '@DIR@/calls'
n=0
while [ -e '@DIR@/slow' ] && [ "$n" -lt 400 ]; do sleep 0.05; n=$((n + 1)); done
export HOME='@DIR@/home' XDG_CONFIG_HOME='@DIR@/home/.config' GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
exec '@REAL@' "$@""#;

/// The test's world: a scratch folder, the stand-in, a store and the daemon's routes.
pub struct World {
    _tmp: TempDir,
    /// The scratch folder, canonical: the system's temporary folder can sit behind a link.
    pub root: PathBuf,
    /// The stand-in's folder: its `calls`, its `slow` and its home.
    pub git_dir: PathBuf,
    /// The stand-in.
    pub git: PathBuf,
    /// The real git the stand-in runs, and the test's own calls.
    pub real: PathBuf,
    pub store: Store,
    pub api: Api,
}

/// An environment that answers one fixed set of variables, or a refusal, and counts how many
/// times it was asked.
pub struct FixedEnv {
    vars: Vec<(&'static str, String)>,
    /// The sentence it refuses with, when it refuses.
    refusal: Option<String>,
    pub reads: Arc<AtomicUsize>,
}

impl FixedEnv {
    pub fn new(vars: Vec<(&'static str, String)>) -> Arc<FixedEnv> {
        Arc::new(FixedEnv {
            vars,
            refusal: None,
            reads: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// An environment that never resolves: each ask answers a refusal.
    pub fn failing() -> Arc<FixedEnv> {
        Self::failing_with("the agent's environment could not be put together: TOKEN (made up).")
    }

    /// An environment that never resolves, with `sentence` as its refusal.
    pub fn failing_with(sentence: &str) -> Arc<FixedEnv> {
        Arc::new(FixedEnv {
            vars: Vec::new(),
            refusal: Some(sentence.to_owned()),
            reads: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// How many times the environment was asked.
    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl AgentEnvSource for FixedEnv {
    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if let Some(refusal) = &self.refusal {
            return Err(refusal.clone());
        }
        Ok(AgentEnv::new(
            self.vars
                .iter()
                .map(|(name, value)| ((*name).to_owned(), Secret::new(value.clone())))
                .collect(),
        ))
    }
}

impl World {
    pub async fn new() -> World {
        Self::with(None).await
    }

    /// The world, with `env` as the agents' environment.
    pub async fn with_env(env: Arc<dyn AgentEnvSource>) -> World {
        Self::with(Some(env)).await
    }

    async fn with(env: Option<Arc<dyn AgentEnvSource>>) -> World {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let root = tmp
            .path()
            .canonicalize()
            .unwrap_or_else(|e| panic!("no canonical scratch folder: {e}"));
        let git_dir = root.join("git");
        for dir in [git_dir.join("home/.config"), root.join("finder")] {
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        }
        let real = programs_to_test()
            .into_iter()
            .next()
            .map(|(program, _)| program)
            .unwrap_or_else(|| panic!("no git to test with"));
        let body = STAND_IN
            .replace("@DIR@", &git_dir.display().to_string())
            .replace("@REAL@", &real.display().to_string());
        let git = helmsmith_test_support::shell_script(&git_dir.join("git"), &body);
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(64);
        let manager = manager(&store, &bus, &root.join("finder"), Vec::new()).await;
        let api = api_with_env(&store, &bus, &manager, env);
        World {
            _tmp: tmp,
            root,
            git_dir,
            git,
            real,
            store,
            api,
        }
    }

    /// `GET uri`, with the stand-in as the daemon's git.
    pub async fn get(&self, uri: &str) -> (u16, Value) {
        with_git_program(self.git.clone(), self.api.get(uri)).await
    }

    /// `GET uri`, with `git` as the daemon's git.
    pub async fn get_with(&self, git: &Path, uri: &str) -> (u16, Value) {
        with_git_program(git.to_path_buf(), self.api.get(uri)).await
    }

    /// A stand-in that runs the real git as [`STAND_IN`] does, and the shell lines `before`
    /// and `after` around each `git <command>`: what the agent could do between two of the
    /// daemon's reads.
    pub fn stand_in_around(&self, command: &str, before: &str, after: &str) -> PathBuf {
        let dir = self.git_dir.display();
        let body = format!(
            "export HOME='{dir}/home' XDG_CONFIG_HOME='{dir}/home/.config' \
             GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null\n\
             case \" $* \" in *' {command} '*) {before} ;; esac\n\
             '{real}' \"$@\"\n\
             status=$?\n\
             case \" $* \" in *' {command} '*) {after} ;; esac\n\
             exit $status",
            real = self.real.display()
        );
        let path = self.git_dir.join(format!("git-around-{command}"));
        helmsmith_test_support::shell_script(&path, &body)
    }

    /// The folder `<root>/<name>`, made.
    pub fn folder(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        dir
    }

    /// Runs the real git in `dir` with no configuration of this machine's, an invented
    /// identity and the C locale, and answers what it printed; panics when it fails, naming
    /// no path.
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new(&self.real)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.git_dir.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"));
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            out.status
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }

    /// A git repository in `dir` on `main`, with everything in it committed except what it
    /// ignores.
    pub fn commit_all(&self, dir: &Path) {
        self.git_in(dir, &["init", "-q", "-b", "main"]);
        self.git_in(dir, &["add", "-A"]);
        self.git_in(dir, &["commit", "-q", "--allow-empty", "-m", "first"]);
    }

    /// `dir` stored as a repository: under git on `main`, or a plain folder.
    pub async fn repo(&self, dir: &Path, git: bool) -> Repo {
        let repo = Repo {
            id: RepoId::new(),
            path: dir.to_path_buf(),
            source_control: git.then(|| SourceControl::Git {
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

    /// An open agent working in `dir`: a worktree agent under git, a folder agent in a plain
    /// folder.
    pub async fn agent(&self, dir: &Path, git: bool) -> Agent {
        let repo = self.repo(dir, git).await;
        let branch = git.then_some("agent/test");
        agent_with(&self.store, &repo, dir, branch, None, |_| {}).await
    }
}

/// The files route of agent `id`, with `?path=<path>` (already encoded) when it is not empty.
pub fn files(id: AgentId, path: &str) -> String {
    if path.is_empty() {
        format!("/v1/agents/{id}/files")
    } else {
        format!("/v1/agents/{id}/files?path={path}")
    }
}

/// The file route of agent `id`, with `?path=<path>` (already encoded).
pub fn file(id: AgentId, path: &str) -> String {
    format!("/v1/agents/{id}/file?path={path}")
}

/// The diff route of agent `id`: `path` in copy `copy`, read from `from` before a rename.
pub fn diff(id: AgentId, copy: &str, path: &str, from: Option<&str>) -> String {
    let from = from.map(|from| format!("&from={from}")).unwrap_or_default();
    format!("/v1/agents/{id}/diff?copy={copy}&path={path}{from}")
}

/// The changes route of agent `id`.
pub fn changes(id: AgentId) -> String {
    format!("/v1/agents/{id}/changes")
}

/// A changes answer with its first copy's listing in place of its body (the one copy of an
/// agent with no set); any answer but a 200 as it is.
pub fn first_copy(answer: (u16, Value)) -> (u16, Value) {
    match answer {
        (200, body) => (200, body["copies"][0].clone()),
        other => other,
    }
}

/// Writes `text` to `<dir>/<name>`.
pub fn write(dir: &Path, name: &str, text: impl AsRef<[u8]>) {
    std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("no file: {e}"));
}

/// Writes `bytes` to `<dir>/<name>`, making its folders.
pub fn write_bytes(dir: &Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("no folder: {e}"));
    }
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("no file: {e}"));
}

/// The folder `<dir>/<name>`, made.
pub fn mkdir(dir: &Path, name: &str) -> PathBuf {
    let made = dir.join(name);
    std::fs::create_dir_all(&made).unwrap_or_else(|e| panic!("no folder: {e}"));
    made
}

/// The `path` of each changed file of an answer, in order.
pub fn paths(listing: &Value) -> Vec<String> {
    listing["files"]
        .as_array()
        .unwrap_or_else(|| panic!("the answer holds no files: {listing}"))
        .iter()
        .map(|file| file["path"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The `name` of each entry of a listing, in order.
pub fn names(listing: &Value) -> Vec<String> {
    each(listing, "name")
}

/// The `kind` of each entry of a listing, in order.
pub fn kinds(listing: &Value) -> Vec<String> {
    each(listing, "kind")
}

fn each(listing: &Value, key: &str) -> Vec<String> {
    listing["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("the answer holds no entries: {listing}"))
        .iter()
        .map(|entry| entry[key].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The entry named `name`.
pub fn entry<'a>(listing: &'a Value, name: &str) -> &'a Value {
    listing["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["name"] == name))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// The status and the `error` code of an answer.
pub fn refusal(answer: (u16, Value)) -> (u16, String) {
    let code = answer.1["error"].as_str().unwrap_or_default().to_owned();
    (answer.0, code)
}
