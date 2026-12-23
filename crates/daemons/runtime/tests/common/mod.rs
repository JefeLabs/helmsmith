#![allow(dead_code)]
pub mod agent_files;
pub mod clone;
pub mod feedback;
pub mod hosts;
pub mod logs;
pub mod sandbox;
pub mod sets;
pub mod state;
pub mod vault;

use std::path::Path;
use std::process::Command;

use chrono::Utc;
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Isolation, Repo};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::palette::palette;

/// Runs git with a fixed identity and C locale, and no system or global configuration,
/// panicking on failure.
pub fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Creates a git repo on `main` with one empty commit.
pub fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["commit", "--allow-empty", "-m", "init"]);
}

/// git in a scratch repository with no system or global configuration
/// (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`), an invented identity, no
/// signing and the C locale, without `GIT_DIR` and `GIT_WORK_TREE`; answers its stdout;
/// panics naming no path.
pub fn scratch_git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap_or_else(|e| panic!("git did not start: {e}"));
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.first().copied().unwrap_or_default(),
        out.status
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `dir` made a repository on `main` with one empty commit, through [`scratch_git`].
pub fn scratch_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("no folder for a repository: {e}"));
    scratch_git(dir, &["init", "-q", "-b", "main"]);
    scratch_git(dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
}

/// An agent row of `repo` for a test to store: open, idle, worktree isolation (a folder
/// agent's for a plain repository), no set, its folder the repository's, branch
/// `agent/mercury-1a2b3c4d` (none for a plain repository).
pub fn agent_row(repo: &Repo, intent: Option<IntentId>) -> Agent {
    let plain = repo.is_plain();
    Agent {
        id: AgentId::new(),
        name: "Mercury".into(),
        color: palette()[0],
        repo_id: repo.id,
        worktree_path: repo.path.clone(),
        branch: (!plain).then(|| "agent/mercury-1a2b3c4d".to_owned()),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: intent,
        program: AgentProgram::ClaudeCode,
        isolation: if plain {
            Isolation::Folder
        } else {
            Isolation::Worktree
        },
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        in_cli: None,
        role: None,
    }
}
