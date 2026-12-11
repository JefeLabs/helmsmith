//! One folder of an agent's folder (`GET /v1/agents/{id}/files`): listed one folder at a time,
//! a link listed and never followed, git's own folder and what git ignores left out, and
//! refused for an agent in a container or a sandbox. Git runs only in the test's own
//! repositories: the test's calls run the real git with no configuration of this machine's,
//! and the daemon's run a stand-in that does the same.
mod common;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::Utc;
use common::hosts::{agent_with, api, intent_on, manager, Api};
use rustix::fs::{Mode, OFlags};
use serde_json::{json, Value};
use smithagents_core::agent::{Agent, Isolation, Repo, SourceControl};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::sandbox::{AgentSandbox, SandboxKind};
use smithagents_server::events::EventBus;
use smithagents_server::git::{
    installed_as_last_found, programs_to_test, with_git_program, with_git_timeout,
};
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

    /// `GET uri`, with `git` as the daemon's git.
    async fn get_with(&self, git: &Path, uri: &str) -> (u16, Value) {
        with_git_program(git.to_path_buf(), self.api.get(uri)).await
    }

    /// A stand-in that runs the real git as [`STAND_IN`] does, and the shell lines `before`
    /// and `after` around each `git <command>`: what the agent could do between two of the
    /// daemon's reads.
    fn stand_in_around(&self, command: &str, before: &str, after: &str) -> PathBuf {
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
        smithagents_test_support::shell_script(&path, &body)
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
fn write(dir: &Path, name: &str, text: impl AsRef<[u8]>) {
    std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("no file: {e}"));
}

/// The changes route of agent `id`.
fn changes(id: AgentId) -> String {
    format!("/v1/agents/{id}/changes")
}

/// The `path` of each changed file of an answer, in order.
fn paths(listing: &Value) -> Vec<String> {
    listing["files"]
        .as_array()
        .unwrap_or_else(|| panic!("the answer holds no files: {listing}"))
        .iter()
        .map(|file| file["path"].as_str().unwrap_or_default().to_owned())
        .collect()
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
        for uri in [files(agent.id, ""), changes(agent.id)] {
            assert_eq!(
                refusal(w.get(&uri).await),
                (409, "agent_files_unavailable".to_owned()),
                "{uri} {isolation:?} {sandbox:?}"
            );
        }
    }
}

#[tokio::test]
async fn an_unknown_agent_is_not_found_and_a_closed_one_is_closed() {
    let w = World::new().await;
    let dir = w.folder("work");
    let unknown = AgentId::new();
    for uri in [files(unknown, ""), changes(unknown)] {
        assert_eq!(
            refusal(w.get(&uri).await),
            (404, "agent_not_found".to_owned()),
            "{uri}"
        );
    }
    let agent = w.agent(&dir, false).await;
    w.store
        .close_agent(agent.id, Utc::now())
        .await
        .unwrap_or_else(|e| panic!("the agent was not closed: {e:?}"));
    for uri in [files(agent.id, ""), changes(agent.id)] {
        assert_eq!(
            refusal(w.get(&uri).await),
            (409, "agent_closed".to_owned()),
            "{uri}"
        );
    }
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

// ------------------------------------------------------- what the branch changes

#[tokio::test]
async fn changes_count_committed_uncommitted_and_untracked_files_since_the_branch_left_main() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, ".gitignore", "*.log\n");
    write(&dir, "a.txt", "1\n2\n3\n");
    write(&dir, "gone.txt", "g\n");
    let ten: String = (1..=10).map(|n| format!("{n}\n")).collect();
    write(&dir, "old.txt", ten);
    w.commit_all(&dir);
    w.git_in(&dir, &["checkout", "-q", "-b", "work"]);
    write(&dir, "a.txt", "1\n2\n3\n4\n");
    w.git_in(&dir, &["commit", "-q", "-am", "four"]);
    w.git_in(&dir, &["checkout", "-q", "main"]);
    write(&dir, "main-only.txt", "m\n");
    w.git_in(&dir, &["add", "main-only.txt"]);
    w.git_in(&dir, &["commit", "-q", "-m", "main only"]);
    w.git_in(&dir, &["checkout", "-q", "work"]);
    std::fs::remove_file(dir.join("gone.txt")).unwrap_or_else(|e| panic!("not removed: {e}"));
    w.git_in(&dir, &["mv", "old.txt", "new.txt"]);
    write(&dir, "fresh.txt", "x\ny\n");
    write(&dir, "skip.log", "s\n");
    let agent = w.agent(&dir, true).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        (&listing["git"], &listing["base"], &listing["truncated"]),
        (&json!(true), &json!("main"), &json!(false))
    );
    assert_eq!(
        listing["files"],
        json!([
            {"path": "a.txt", "status": "modified", "added": 1, "removed": 0, "binary": false},
            {"path": "fresh.txt", "status": "added", "added": 2, "removed": 0, "binary": false},
            {"path": "gone.txt", "status": "deleted", "added": 0, "removed": 1, "binary": false},
            {"path": "new.txt", "status": "renamed", "from": "old.txt", "added": 0, "removed": 0,
                "binary": false},
        ])
    );
}

#[tokio::test]
async fn a_binary_file_says_binary_and_has_no_counts() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "img.bin", b"a\0b");
    w.commit_all(&dir);
    w.git_in(&dir, &["checkout", "-q", "-b", "work"]);
    write(&dir, "img.bin", b"c\0d\0e");
    w.git_in(&dir, &["commit", "-q", "-am", "image"]);
    write(&dir, "new.bin", b"some text first\n\0then more\n");
    let agent = w.agent(&dir, true).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        listing["files"],
        json!([
            {"path": "img.bin", "status": "modified", "binary": true},
            {"path": "new.bin", "status": "added", "binary": true},
        ])
    );
}

#[tokio::test]
async fn the_intent_s_base_branch_is_the_base() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "a.txt", "a\n");
    w.commit_all(&dir);
    w.git_in(&dir, &["branch", "release"]);
    w.git_in(&dir, &["checkout", "-q", "-b", "work"]);
    let repo = w.repo(&dir, true).await;
    let intent = intent_on(&w.store, &repo, "Ship it", vec![], Some("release"), None).await;
    let on_intent = agent_with(&w.store, &repo, &dir, Some("work"), Some(intent.id), |_| {}).await;
    let on_none = agent_with(&w.store, &repo, &dir, Some("work"), None, |_| {}).await;

    let (status, listing) = w.get(&changes(on_intent.id)).await;
    assert_eq!((status, &listing["base"]), (200, &json!("release")));
    let (status, listing) = w.get(&changes(on_none.id)).await;
    assert_eq!((status, &listing["base"]), (200, &json!("main")));
}

#[tokio::test]
async fn a_base_that_does_not_resolve_counts_from_head() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "a.txt", "1\n");
    write(&dir, "b.txt", "b\n");
    w.commit_all(&dir);
    w.git_in(&dir, &["checkout", "-q", "-b", "work"]);
    write(&dir, "a.txt", "1\n2\n");
    w.git_in(&dir, &["commit", "-q", "-am", "two"]);
    write(&dir, "b.txt", "b\nc\n");
    write(&dir, "fresh.txt", "f\n");
    let repo = w.repo(&dir, true).await;
    let intent = intent_on(&w.store, &repo, "Gone", vec![], Some("gone-branch"), None).await;
    let agent = agent_with(&w.store, &repo, &dir, Some("work"), Some(intent.id), |_| {}).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(listing["base"], "gone-branch");
    assert_eq!(
        listing["files"],
        json!([
            {"path": "b.txt", "status": "modified", "added": 1, "removed": 0, "binary": false},
            {"path": "fresh.txt", "status": "added", "added": 1, "removed": 0, "binary": false},
        ])
    );
}

#[tokio::test]
async fn a_plain_folder_answers_no_git_and_runs_none() {
    let w = World::new().await;
    let dir = w.folder("work");
    // A repository on disk with a change, added without source control: nothing is read.
    write(&dir, "a.txt", "a\n");
    w.commit_all(&dir);
    write(&dir, "fresh.txt", "f\n");
    let agent = w.agent(&dir, false).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        listing,
        json!({"git": false, "base": null, "files": [], "truncated": false})
    );
    assert!(
        !w.git_dir.join("calls").exists(),
        "git ran for a plain folder"
    );
}

#[tokio::test]
async fn more_than_1000_changed_files_answers_the_first_1000() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    for n in 0..=1000 {
        write(&dir, &format!("u{n:04}"), "u\n");
    }
    let agent = w.agent(&dir, true).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200);
    let paths = paths(&listing);
    assert_eq!(paths.len(), 1000);
    assert_eq!(paths.last().map(String::as_str), Some("u0999"));
    assert_eq!(listing["truncated"], true);
    assert_eq!(listing["files"][999]["added"], 1);
}

#[tokio::test]
async fn the_changes_read_takes_no_lock_and_leaves_the_index_as_it_was() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "same.txt", "s\n");
    w.commit_all(&dir);
    // The same text again, with another modified time: its stat no longer matches the
    // index's, and only its text says it did not change.
    write(&dir, "same.txt", "s\n");
    std::fs::File::options()
        .write(true)
        .open(dir.join("same.txt"))
        .and_then(|file| {
            file.set_modified(
                std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000),
            )
        })
        .unwrap_or_else(|e| panic!("no modified time: {e}"));
    let agent = w.agent(&dir, true).await;
    let index = dir.join(".git/index");
    let read_index = || {
        let bytes = std::fs::read(&index).unwrap_or_else(|e| panic!("no index: {e}"));
        let modified = std::fs::metadata(&index)
            .and_then(|meta| meta.modified())
            .unwrap_or_else(|e| panic!("no index time: {e}"));
        (bytes, modified)
    };
    let before = read_index();

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        listing["files"],
        json!([]),
        "a file with its same text is no change"
    );
    assert!(read_index() == before, "the index was written");
    assert!(
        !dir.join(".git/index.lock").exists(),
        "a lock was left on the index"
    );
}

#[tokio::test]
async fn odd_names_keep_their_paths_in_the_changes() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "-dash.txt", "d\n");
    w.commit_all(&dir);
    w.git_in(&dir, &["checkout", "-q", "-b", "work"]);
    write(&dir, "-dash.txt", "d\ne\n");
    w.git_in(&dir, &["commit", "-q", "-am", "dash"]);
    for name in ["with space.txt", "ünï.txt", "line\nbreak.txt"] {
        write(&dir, name, "x\n");
    }
    let agent = w.agent(&dir, true).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        paths(&listing),
        ["-dash.txt", "line\nbreak.txt", "with space.txt", "ünï.txt"]
    );
}

#[tokio::test]
async fn a_nested_repository_is_a_folder_with_its_own_ignores_and_one_change() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    // A repository of its own inside the agent's folder, never added to the outer one.
    let sub = mkdir(&dir, "sub");
    w.git_in(&sub, &["init", "-q", "-b", "main"]);
    write(&sub, ".gitignore", "*.tmp\n");
    write(&sub, "a.tmp", "");
    write(&sub, "b.rs", "");
    let agent = w.agent(&dir, true).await;

    let (status, root) = w.get(&files(agent.id, "")).await;
    assert_eq!(status, 200, "{root}");
    assert_eq!(entry(&root, "sub")["kind"], "folder");
    let (status, inside) = w.get(&files(agent.id, "sub")).await;
    assert_eq!(
        (status, names(&inside)),
        (200, vec![".gitignore".to_owned(), "b.rs".to_owned()])
    );
    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        listing["files"],
        json!([{"path": "sub", "status": "added", "binary": false}])
    );
}

#[tokio::test]
async fn changes_past_git_s_time_answer_agent_files_timeout() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;
    write(&w.git_dir, "slow", "");

    let answer = with_git_timeout(Duration::from_millis(500), w.get(&changes(agent.id))).await;
    assert_eq!(refusal(answer), (504, "agent_files_timeout".to_owned()));
}

// ------------------------------------------------------- the folder read through its own handle

/// Flips `<dir>/d` between the folder it is and a link to a folder outside, on a thread of
/// its own until dropped: what the agent could do while the daemon reads.
struct Flipper {
    stop: Arc<AtomicBool>,
    flips: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Flipper {
    fn start(dir: &Path, outside: &Path) -> Flipper {
        let (d, link) = (dir.join("d"), dir.join("d.link"));
        symlink(outside, &link).unwrap_or_else(|e| panic!("no link: {e}"));
        let stop = Arc::new(AtomicBool::new(false));
        let flips = Arc::new(AtomicUsize::new(0));
        let thread = std::thread::spawn({
            let (stop, flips) = (Arc::clone(&stop), Arc::clone(&flips));
            move || {
                while !stop.load(Ordering::Relaxed) {
                    // The two names trade places at once: `d` is never missing.
                    let swapped = rustix::fs::renameat_with(
                        rustix::fs::CWD,
                        &d,
                        rustix::fs::CWD,
                        &link,
                        rustix::fs::RenameFlags::EXCHANGE,
                    );
                    if swapped.is_err() {
                        break;
                    }
                    flips.fetch_add(1, Ordering::Relaxed);
                    // Each stays a little while, as long as a read takes to check and open.
                    std::thread::sleep(Duration::from_micros(50));
                }
            }
        });
        Flipper {
            stop,
            flips,
            thread: Some(thread),
        }
    }

    /// Stops flipping, and says how many times the folder was flipped.
    fn stop(mut self) -> usize {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .unwrap_or_else(|_| panic!("the flipping thread panicked"));
        }
        self.flips.load(Ordering::Relaxed)
    }
}

impl Drop for Flipper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[tokio::test]
async fn a_folder_swapped_for_a_link_is_never_listed() {
    let w = World::new().await;
    // A folder, as a folder's size is never read: a file read through the link would be
    // left out of the listing as gone once the link is gone.
    let outside = w.folder("outside");
    mkdir(&outside, "zq7-outside");
    let dir = w.folder("work");
    write(&mkdir(&dir, "d"), "inside.txt", "");
    let agent = w.agent(&dir, false).await;
    let flipper = Flipper::start(&dir, &outside);

    let (mut listed, mut wrong, mut other) = (0, Vec::new(), Vec::new());
    for _ in 0..2000 {
        match w.get(&files(agent.id, "d")).await {
            (200, listing) if names(&listing) == ["inside.txt"] => listed += 1,
            (200, listing) => wrong.push(names(&listing)),
            (400, _) => {}
            (status, body) => other.push(format!("{status} {body}")),
        }
    }
    let flips = flipper.stop();
    let leaked = wrong
        .iter()
        .filter(|names| names.iter().any(|name| name == "zq7-outside"))
        .count();
    assert_eq!(leaked, 0, "a folder outside was listed {leaked} times");
    assert!(wrong.is_empty(), "listed otherwise: {wrong:?}");
    assert!(other.is_empty(), "answered otherwise: {other:?}");
    assert!(flips > 0, "the folder was never flipped");
    assert!(listed > 0, "the folder was never listed while it flipped");
}

#[tokio::test]
async fn a_folder_swapped_for_a_link_after_its_names_are_read_never_gives_a_size() {
    let w = World::new().await;
    let outside = w.folder("outside");
    write(&outside, "a.txt", "outside text");
    let dir = w.folder("work");
    write(&mkdir(&dir, "d"), "a.txt", "abc");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;
    let d = dir.join("d");
    let swap = format!(
        "mv '{}' '{}' && ln -s '{}' '{}'",
        d.display(),
        dir.join("d.real").display(),
        outside.display(),
        d.display()
    );
    let git = w.stand_in_around("check-ignore", "", &swap);

    let (status, listing) = w.get_with(&git, &files(agent.id, "d")).await;
    assert_eq!(status, 200, "{listing}");
    assert!(d.is_symlink(), "the folder was not swapped");
    assert_eq!(
        entry(&listing, "a.txt")["size"],
        3,
        "the size of a file outside was read"
    );
}

#[tokio::test]
async fn a_parent_folder_swapped_for_a_link_is_never_read() {
    let w = World::new().await;
    let outside = w.folder("outside");
    let seven: String = (1..=7).map(|n| format!("{n}\n")).collect();
    write(&outside, "x.txt", seven);
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    let d = mkdir(&dir, "d");
    write(&d, "x.txt", "one\n");
    let agent = w.agent(&dir, true).await;
    let swap = format!(
        "mv '{}' '{}' && ln -s '{}' '{}'",
        d.display(),
        dir.join("d.real").display(),
        outside.display(),
        d.display()
    );
    let git = w.stand_in_around("ls-files", "", &swap);

    let (status, listing) = w.get_with(&git, &changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert!(d.is_symlink(), "the folder was not swapped");
    assert_eq!(
        listing["files"],
        json!([{"path": "d/x.txt", "status": "added", "binary": false}]),
        "a file outside was read"
    );
}

/// Opens the pipe at its path for writing when dropped, so that a read left waiting on it
/// ends and the test's runtime can stop.
struct Release(PathBuf);

impl Drop for Release {
    fn drop(&mut self) {
        let _ = rustix::fs::open(
            &self.0,
            OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        );
    }
}

#[tokio::test]
async fn a_named_pipe_answers_at_once_twice_in_a_row() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    write(&dir, "p.txt", "x\n");
    let agent = w.agent(&dir, true).await;
    // Git lists no pipe: the file is there while git lists it, and a pipe in its place after.
    let pipe = dir.join("p.txt");
    let git = w.stand_in_around(
        "ls-files",
        &format!("rm -f '{0}' && printf 'x\\n' > '{0}'", pipe.display()),
        &format!("rm -f '{0}' && mkfifo '{0}'", pipe.display()),
    );
    let _release = Release(pipe.clone());

    for read in ["first", "second"] {
        let (status, listing) =
            with_git_timeout(Duration::from_secs(5), w.get_with(&git, &changes(agent.id))).await;
        assert_eq!(status, 200, "{read}: {listing}");
        assert_eq!(
            listing["files"],
            json!([{"path": "p.txt", "status": "added", "binary": false}]),
            "{read}"
        );
    }
}

const MIB: u64 = 1024 * 1024;

/// What [`long_text`] counts to: its lines of text, then its NULs as one last line.
const LONG_TEXT_LINES: u64 = 1_640;

/// Writes `<dir>/<name>`, `len` bytes long: lines of text over its first 8 KiB, so it is text
/// by its first bytes, then NULs (a hole, hardly on disk).
fn long_text(dir: &Path, name: &str, len: u64) {
    let path = dir.join(name);
    std::fs::write(&path, "line\n".repeat(1_639)).unwrap_or_else(|e| panic!("no file: {e}"));
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_len(len))
        .unwrap_or_else(|e| panic!("not lengthened: {e}"));
}

#[tokio::test]
async fn a_file_over_16_mib_has_no_counts() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    long_text(&dir, "big.txt", 16 * MIB + 1);
    long_text(&dir, "edge.txt", 16 * MIB);
    // Its first bytes are still read: it says binary however long it is.
    write(&dir, "big.bin", b"a\0b");
    std::fs::File::options()
        .write(true)
        .open(dir.join("big.bin"))
        .and_then(|file| file.set_len(16 * MIB + 1))
        .unwrap_or_else(|e| panic!("not lengthened: {e}"));
    let agent = w.agent(&dir, true).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(
        listing["files"],
        json!([
            {"path": "big.bin", "status": "added", "binary": true},
            {"path": "big.txt", "status": "added", "binary": false},
            {"path": "edge.txt", "status": "added", "added": LONG_TEXT_LINES, "removed": 0,
                "binary": false},
        ])
    );
}

#[tokio::test]
async fn files_past_64_mib_in_one_answer_have_no_counts() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    // Four files of 16 MiB are read whole: 64 MiB, all one answer reads.
    for n in 0..4 {
        long_text(&dir, &format!("r{n}.txt"), 16 * MIB);
    }
    write(&dir, "r4.txt", "x\n");
    let agent = w.agent(&dir, true).await;

    let (status, listing) = w.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{listing}");
    let counted =
        json!({"status": "added", "added": LONG_TEXT_LINES, "removed": 0, "binary": false});
    let mut expected: Vec<Value> = (0..4)
        .map(|n| {
            let mut file = counted.clone();
            file["path"] = json!(format!("r{n}.txt"));
            file
        })
        .collect();
    expected.push(json!({"path": "r4.txt", "status": "added", "binary": false}));
    assert_eq!(listing["files"], json!(expected));
}

/// The agent's folder, under git, made a file once the agent is stored: `route` answers
/// `invalid_path`, git never starts there, and git is never recorded as missing.
async fn a_file_where_the_folder_was_is_refused(route: impl Fn(AgentId) -> String) {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, "keep.rs", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;
    std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("not removed: {e}"));
    write(&w.root, "work", "a file now\n");

    assert_eq!(
        refusal(w.get(&route(agent.id)).await),
        (400, "invalid_path".to_owned())
    );
    assert!(
        !w.git_dir.join("calls").exists(),
        "the daemon's git started"
    );
    assert_ne!(
        installed_as_last_found(),
        Some(false),
        "git was recorded as missing"
    );
}

#[tokio::test]
async fn a_file_where_the_agent_s_folder_was_is_refused_by_the_files_route() {
    a_file_where_the_folder_was_is_refused(|id| files(id, "")).await;
}

#[tokio::test]
async fn a_file_where_the_agent_s_folder_was_is_refused_by_the_changes_route() {
    a_file_where_the_folder_was_is_refused(changes).await;
}
