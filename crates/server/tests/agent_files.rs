//! One folder of an agent's folder (`GET /v1/agents/{id}/files`): listed one folder at a time,
//! a link listed and never followed, git's own folder and what git ignores left out, and
//! refused for an agent in a container or a sandbox. Git runs only in the test's own
//! repositories: the test's calls run the real git with no configuration of this machine's,
//! and the daemon's run a stand-in that does the same.
mod common;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use chrono::Utc;
use common::hosts::{agent_with, api, manager, Api};
use serde_json::Value;
use smithagents_core::agent::{Agent, Isolation, Repo, SourceControl};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::sandbox::{AgentSandbox, SandboxKind};
use smithagents_server::events::EventBus;
use smithagents_server::git::{programs_to_test, with_git_program, with_git_timeout};
use smithagents_server::store::Store;
use tempfile::TempDir;

/// The daemon's git in these tests. The daemon takes `GIT_CONFIG_*` out of what git is given,
/// so the stand-in keeps git from the system's and the user's configuration itself. It notes
/// each call in `<dir>/calls` and waits while `<dir>/slow` is there (20 s at most).
const STAND_IN: &str = r#"echo called >> '@DIR@/calls'
n=0
while [ -e '@DIR@/slow' ] && [ "$n" -lt 400 ]; do sleep 0.05; n=$((n + 1)); done
export HOME='@DIR@/home' XDG_CONFIG_HOME='@DIR@/home/.config' GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
exec '@REAL@' "$@""#;

/// A made-up mark, in a folder's name and a path asked for: never in the log.
const MARK: &str = "zq7-marked-folder";

/// The test's world: a scratch folder, the stand-in, a store and the daemon's routes.
struct World {
    _tmp: TempDir,
    /// The scratch folder, canonical: the system's temporary folder can sit behind a link.
    root: PathBuf,
    /// The stand-in's folder: its `calls`, its `slow` and its home.
    git_dir: PathBuf,
    /// The stand-in.
    git: PathBuf,
    /// The real git the stand-in runs, and the test's own calls.
    real: PathBuf,
    store: Store,
    api: Api,
}

impl World {
    async fn new() -> World {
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
        let git = smithagents_test_support::shell_script(&git_dir.join("git"), &body);
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(64);
        let manager = manager(&store, &bus, &root.join("finder"), Vec::new()).await;
        let api = api(&store, &bus, &manager);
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
    async fn get(&self, uri: &str) -> (u16, Value) {
        with_git_program(self.git.clone(), self.api.get(uri)).await
    }

    /// The folder `<root>/<name>`, made.
    fn folder(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        dir
    }

    /// Runs the real git in `dir` with no configuration of this machine's, an invented
    /// identity and the C locale; panics when it fails, naming no path.
    fn git_in(&self, dir: &Path, args: &[&str]) {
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
    }

    /// A git repository in `dir` on `main`, with everything in it committed except what it
    /// ignores.
    fn commit_all(&self, dir: &Path) {
        self.git_in(dir, &["init", "-q", "-b", "main"]);
        self.git_in(dir, &["add", "-A"]);
        self.git_in(dir, &["commit", "-q", "--allow-empty", "-m", "first"]);
    }

    /// `dir` stored as a repository: under git on `main`, or a plain folder.
    async fn repo(&self, dir: &Path, git: bool) -> Repo {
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
    async fn agent(&self, dir: &Path, git: bool) -> Agent {
        let repo = self.repo(dir, git).await;
        let branch = git.then_some("agent/test");
        agent_with(&self.store, &repo, dir, branch, None, |_| {}).await
    }
}

/// The files route of agent `id`, with `?path=<path>` (already encoded) when it is not empty.
fn files(id: AgentId, path: &str) -> String {
    if path.is_empty() {
        format!("/v1/agents/{id}/files")
    } else {
        format!("/v1/agents/{id}/files?path={path}")
    }
}

/// Writes `text` to `<dir>/<name>`.
fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("no file: {e}"));
}

/// The folder `<dir>/<name>`, made.
fn mkdir(dir: &Path, name: &str) -> PathBuf {
    let made = dir.join(name);
    std::fs::create_dir_all(&made).unwrap_or_else(|e| panic!("no folder: {e}"));
    made
}

/// The `name` of each entry of a listing, in order.
fn names(listing: &Value) -> Vec<String> {
    each(listing, "name")
}

/// The `kind` of each entry of a listing, in order.
fn kinds(listing: &Value) -> Vec<String> {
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
fn entry<'a>(listing: &'a Value, name: &str) -> &'a Value {
    listing["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["name"] == name))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// The status and the `error` code of an answer.
fn refusal(answer: (u16, Value)) -> (u16, String) {
    let code = answer.1["error"].as_str().unwrap_or_default().to_owned();
    (answer.0, code)
}

#[tokio::test]
async fn the_root_lists_folders_then_files_each_by_name() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "b.txt", "abc");
    write(&dir, "A.txt", "");
    write(&dir, "C.txt", "");
    symlink("b.txt", dir.join("l.txt")).unwrap_or_else(|e| panic!("no link: {e}"));
    write(&mkdir(&dir, "src"), "main.rs", "");
    mkdir(&dir, "Docs");
    let agent = w.agent(&dir, false).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    // By name in lower case: a byte order would put `C.txt` before `b.txt`.
    assert_eq!(
        names(&root),
        ["Docs", "src", "A.txt", "b.txt", "C.txt", "l.txt"]
    );
    assert_eq!(
        kinds(&root),
        ["folder", "folder", "file", "file", "file", "link"]
    );
    assert_eq!(entry(&root, "b.txt")["size"], 3);
    assert_eq!(entry(&root, "A.txt")["size"], 0);
    assert!(entry(&root, "Docs").get("size").is_none());
    assert!(entry(&root, "l.txt").get("size").is_none());
    assert_eq!(root["truncated"], false);

    let (status, src) = w.get(&files(agent.id, "src")).await;
    assert_eq!((status, names(&src)), (200, vec!["main.rs".to_owned()]));
}

#[tokio::test]
async fn a_link_is_listed_and_never_followed() {
    let w = World::new().await;
    let outside = w.folder("outside");
    write(&outside, "secret.txt", "");
    let dir = w.folder("work");
    write(&mkdir(&dir, "src"), "x", "");
    symlink(&outside, dir.join("out")).unwrap_or_else(|e| panic!("no link: {e}"));
    symlink("src", dir.join("inner")).unwrap_or_else(|e| panic!("no link: {e}"));
    let agent = w.agent(&dir, false).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    assert_eq!(names(&root), ["src", "inner", "out"]);
    assert_eq!(kinds(&root), ["folder", "link", "link"]);
    for path in ["out", "inner", "inner%2Fx"] {
        assert_eq!(
            refusal(w.get(&files(agent.id, path)).await),
            (400, "invalid_path".to_owned()),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_path_that_is_not_plain_and_relative_is_refused() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "b.txt", "abc");
    write(&mkdir(&dir, "src"), "x", "");
    // Each folder a refused path names is there, so only its own rule refuses it. `.GIT` is
    // `.git` itself on a disk that does not tell cases apart.
    for name in [".git", ".GIT", "a\\b", "src/.git"] {
        mkdir(&dir, name);
    }
    let agent = w.agent(&dir, false).await;
    let mut answered = Vec::new();
    for path in [
        "%2Fetc",
        "..",
        "src%2F..%2F..",
        "a%5Cb",
        "src%00",
        ".%2Fsrc",
        "src%2F%2Fx",
        "src%2F",
        ".git",
        ".GIT",
        "src%2F.git",
        "nope",
        "b.txt",
    ] {
        let answer = refusal(w.get(&files(agent.id, path)).await);
        if answer != (400, "invalid_path".to_owned()) {
            answered.push(format!("{path}: {answer:?}"));
        }
    }
    assert!(answered.is_empty(), "not refused: {answered:?}");
}

#[tokio::test]
async fn git_and_ignored_paths_are_left_out_under_source_control() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, ".gitignore", "target/\n*.log\n");
    write(&dir, "keep.rs", "");
    write(&dir, "a.log", "");
    write(&mkdir(&dir, "target"), "x", "");
    write(&dir, "forced.log", "");
    w.commit_all(&dir);
    w.git_in(&dir, &["add", "-f", "forced.log"]);
    w.git_in(&dir, &["commit", "-q", "-m", "forced"]);
    let agent = w.agent(&dir, true).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    assert_eq!(names(&root), [".gitignore", "forced.log", "keep.rs"]);
    assert!(
        w.git_dir.join("calls").exists(),
        "the daemon's git never ran"
    );
}

/// Removes a variable of the test process's when dropped, also when an assertion fails first.
struct Unset(&'static str);

impl Drop for Unset {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[tokio::test]
async fn a_pathspec_setting_the_daemon_inherits_does_not_stop_a_listing() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, ".gitignore", "*.log\n");
    write(&dir, "keep.rs", "");
    write(&dir, "a.log", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;

    // Each one alone makes `check-ignore` refuse to run.
    for name in [
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
    ] {
        std::env::set_var(name, "1");
        let _unset = Unset(name);
        let (status, root) = w.get(&files(agent.id, "")).await;
        assert_eq!(status, 200, "{name}: {root}");
        assert_eq!(names(&root), [".gitignore", "keep.rs"], "{name}");
    }
}

#[tokio::test]
async fn a_plain_folder_leaves_out_only_git_and_runs_no_git() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&mkdir(&dir, ".git"), "HEAD", "ref: refs/heads/main\n");
    write(&dir, ".gitignore", "*.log\n");
    write(&dir, "a.log", "");
    let sub = mkdir(&dir, "sub");
    write(&sub, ".git", "gitdir: ../elsewhere\n");
    write(&sub, "x", "");
    let agent = w.agent(&dir, false).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    assert_eq!(names(&root), ["sub", ".gitignore", "a.log"]);
    let (status, inside) = w.get(&files(agent.id, "sub")).await;
    assert_eq!((status, names(&inside)), (200, vec!["x".to_owned()]));
    assert!(
        !w.git_dir.join("calls").exists(),
        "git ran for a plain folder"
    );
}

#[tokio::test]
async fn a_folder_of_more_than_2000_entries_answers_its_first_2000() {
    let w = World::new().await;
    let dir = w.folder("work");
    for n in 0..=2000 {
        write(&dir, &format!("f{n:04}"), "");
    }
    let agent = w.agent(&dir, false).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200);
    let names = names(&root);
    assert_eq!(names.len(), 2000);
    assert_eq!(names.last().map(String::as_str), Some("f1999"));
    assert_eq!(root["truncated"], true);
}

#[tokio::test]
async fn ignored_entries_are_left_out_before_the_cut() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, ".gitignore", "*.log\n");
    // Ten ignored names sort before every other file: cut first, they would take ten places.
    for n in 0..10 {
        write(&dir, &format!("a{n}.log"), "");
    }
    for n in 0..2000 {
        write(&dir, &format!("f{n:04}"), "");
    }
    w.git_in(&dir, &["init", "-q", "-b", "main"]);
    let agent = w.agent(&dir, true).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    let names = names(&root);
    assert_eq!(names.len(), 2000);
    assert_eq!(names.first().map(String::as_str), Some(".gitignore"));
    assert_eq!(names.last().map(String::as_str), Some("f1998"));
    assert_eq!(root["truncated"], true);
}

#[tokio::test]
async fn odd_names_are_listed_as_they_are() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, ".gitignore", "*.log\n");
    for name in [
        "with space.txt",
        "ünï.txt",
        "line\nbreak.txt",
        "-dash.txt",
        ":(exclude)colon.txt",
    ] {
        write(&dir, name, "");
    }
    write(&dir, "odd\nignored.log", "");
    write(&mkdir(&dir, "with space"), "inside.txt", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    assert_eq!(
        names(&root),
        [
            "with space",
            "-dash.txt",
            ".gitignore",
            ":(exclude)colon.txt",
            "line\nbreak.txt",
            "with space.txt",
            "ünï.txt"
        ]
    );
    let (status, inside) = w.get(&files(agent.id, "with%20space")).await;
    assert_eq!(
        (status, names(&inside)),
        (200, vec!["inside.txt".to_owned()])
    );
}

#[tokio::test]
async fn an_agent_in_a_container_or_a_sandbox_is_refused() {
    let w = World::new().await;
    let dir = w.folder("work");
    let repo = w.repo(&dir, false).await;
    let sandbox = |provider| AgentSandbox {
        provider,
        policy: None,
    };
    let refused = [
        (Isolation::Container, None),
        (
            Isolation::Worktree,
            Some(sandbox(SandboxKind::DockerSandboxes)),
        ),
        (Isolation::Folder, Some(sandbox(SandboxKind::StrandsBox))),
    ];
    for (isolation, sandbox) in refused {
        let agent = agent_with(&w.store, &repo, &dir, None, None, |agent| {
            agent.isolation = isolation;
            agent.sandbox = sandbox;
        })
        .await;
        assert_eq!(
            refusal(w.get(&files(agent.id, "")).await),
            (409, "agent_files_unavailable".to_owned()),
            "{isolation:?} {sandbox:?}"
        );
    }
}

#[tokio::test]
async fn an_unknown_agent_is_not_found_and_a_closed_one_is_closed() {
    let w = World::new().await;
    let dir = w.folder("work");
    assert_eq!(
        refusal(w.get(&files(AgentId::new(), "")).await),
        (404, "agent_not_found".to_owned())
    );
    let agent = w.agent(&dir, false).await;
    w.store
        .close_agent(agent.id, Utc::now())
        .await
        .unwrap_or_else(|e| panic!("the agent was not closed: {e:?}"));
    assert_eq!(
        refusal(w.get(&files(agent.id, "")).await),
        (409, "agent_closed".to_owned())
    );
}

#[tokio::test]
async fn a_read_past_git_s_time_answers_agent_files_timeout() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;
    write(&w.git_dir, "slow", "");

    let answer = with_git_timeout(Duration::from_millis(500), w.get(&files(agent.id, ""))).await;
    assert_eq!(refusal(answer), (504, "agent_files_timeout".to_owned()));
}

#[tokio::test]
async fn a_timeout_is_logged_as_its_code_and_names_nothing() {
    let logs = common::logs::logs();
    let w = World::new().await;
    let dir = w.folder(&format!("work-{MARK}"));
    write(&mkdir(&dir, MARK), "keep.rs", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;
    write(&w.git_dir, "slow", "");

    let answer = with_git_timeout(Duration::from_millis(500), w.get(&files(agent.id, MARK))).await;
    assert_eq!(refusal(answer), (504, "agent_files_timeout".to_owned()));
    assert!(
        !logs
            .lines_with(&["refused: agent_files_timeout"])
            .is_empty(),
        "the timeout was not logged by its code"
    );
    assert!(
        logs.lines_with(&[MARK]).is_empty(),
        "a line of the log names the folder"
    );
}
