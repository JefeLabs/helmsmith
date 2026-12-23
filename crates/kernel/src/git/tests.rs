use super::*;
use tempfile::TempDir;

/// Synchronous git helper for building fixtures, independent of user config.
fn g(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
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
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_repo(dir: &Path, branch: &str) {
    std::fs::create_dir_all(dir).unwrap();
    g(dir, &["init", "-b", branch]);
    g(dir, &["commit", "--allow-empty", "-m", "init"]);
}

#[tokio::test]
async fn changes_since_lists_what_a_merge_commit_adds_of_its_own() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    let write = |path: &str| {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, path).unwrap();
        g(&dir, &["add", "-A"]);
    };
    write("f/a");
    g(&dir, &["commit", "-q", "-m", "base"]);
    let base = g(&dir, &["rev-parse", "HEAD"]);
    g(&dir, &["checkout", "-q", "-b", "side"]);
    write("f/s");
    g(&dir, &["commit", "-q", "-m", "side"]);
    g(&dir, &["checkout", "-q", "main"]);
    write("f/m");
    g(&dir, &["commit", "-q", "-m", "main"]);
    // The merge commit itself brings a file no parent has.
    g(&dir, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
    write("evil");
    g(&dir, &["commit", "-q", "-m", "merge"]);
    let head = g(&dir, &["rev-parse", "HEAD"]);

    let Changes::Paths(paths) = changes_since(&dir, &base, &head, 10).await.unwrap() else {
        panic!("paths expected");
    };
    assert!(paths.iter().any(|p| p == "evil"), "{paths:?}");
    assert!(
        paths.iter().all(|p| p == "evil" || p.starts_with("f/")),
        "{paths:?}"
    );
}

#[tokio::test]
async fn changes_since_lists_every_commits_paths_against_each_parent() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    let commit = |path: &str, rm: bool| {
        if rm {
            g(&dir, &["rm", "-q", path]);
        } else {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, path).unwrap();
            g(&dir, &["add", "-A"]);
        }
        g(&dir, &["commit", "-q", "-m", path]);
        g(&dir, &["rev-parse", "HEAD"])
    };
    let base = commit("f/a", false);
    // Changed and changed back: still there.
    commit("b", false);
    commit("b", true);
    g(&dir, &["checkout", "-q", "-b", "side", &base]);
    commit("s", false);
    g(&dir, &["checkout", "-q", "main"]);
    g(&dir, &["merge", "-q", "--no-edit", "side"]);
    let head = g(&dir, &["rev-parse", "HEAD"]);

    let Changes::Paths(mut paths) = changes_since(&dir, &base, &head, 10).await.unwrap() else {
        panic!("paths expected");
    };
    paths.sort();
    paths.dedup();
    assert_eq!(paths, ["b", "s"], "the base's own change is not listed");
    assert_eq!(
        changes_since(&dir, &head, &head, 10).await.unwrap(),
        Changes::Paths(Vec::new())
    );
    assert_eq!(
        changes_since(&dir, &base, &head, 3).await.unwrap(),
        Changes::TooMany
    );
    // A head without the base in its history.
    g(&dir, &["checkout", "-q", "--orphan", "other"]);
    g(&dir, &["commit", "-q", "--allow-empty", "-m", "other"]);
    let other = g(&dir, &["rev-parse", "HEAD"]);
    assert_eq!(
        changes_since(&dir, &base, &other, 10).await.unwrap(),
        Changes::NotOnBase
    );
    assert!(matches!(
        changes_since(&dir, "main", &head, 10).await,
        Err(GitError::UnsafeArgument)
    ));
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap()
}

#[test]
fn git_command_pins_locale_and_clears_git_env() {
    let cmd = git_command(Path::new("."), &["status"]);
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    let val = |k: &str| envs.get(std::ffi::OsStr::new(k)).copied();
    assert_eq!(val("LC_ALL"), Some(Some(std::ffi::OsStr::new("C"))));
    assert_eq!(val("LANGUAGE"), Some(Some(std::ffi::OsStr::new("C"))));
    assert_eq!(val("GIT_DIR"), Some(None));
    assert_eq!(val("GIT_WORK_TREE"), Some(None));
}

#[test]
fn git_command_does_not_inherit_plugin_secrets() {
    // Set once and never removed: a name no other test uses.
    std::env::set_var("HELMSMITH_SECRET_GIT_TEST__TOKEN", "not-for-git");
    let cmd = git_command(Path::new("."), &["status"]);
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    let name = std::ffi::OsStr::new("HELMSMITH_SECRET_GIT_TEST__TOKEN");
    assert_eq!(envs.get(name).copied(), Some(None));
}

fn args_of(cmd: &Command) -> Vec<String> {
    cmd.as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn isolated_commands_run_no_hook_monitor_signer_editor_or_askpass() {
    let cmd = isolated_command(Path::new("."), &["commit"]);
    let args = args_of(&cmd);
    for setting in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "commit.gpgSign=false",
        "gc.auto=0",
        "maintenance.auto=false",
        "core.sparseCheckout=false",
        "index.sparse=false",
    ] {
        let at = args.iter().position(|a| a == setting).expect(setting);
        assert_eq!(args[at - 1], "-c");
    }
    // No hook defined in configuration either, for any event.
    for event in HOOK_EVENTS {
        let setting = format!("hook.{event}.enabled=false");
        let at = args.iter().position(|a| *a == setting).expect(&setting);
        assert_eq!(args[at - 1], "-c");
    }
    assert_eq!(args.last().map(String::as_str), Some("commit"));
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    let val = |k: &str| envs.get(std::ffi::OsStr::new(k)).copied();
    let set = |v: &'static str| Some(Some(std::ffi::OsStr::new(v)));
    assert_eq!(val("GIT_EDITOR"), set(":"));
    assert_eq!(val("GIT_ASKPASS"), set(""));
    assert_eq!(val("GCM_INTERACTIVE"), set("never"));
    assert_eq!(val("GIT_TERMINAL_PROMPT"), set("0"));
    assert_eq!(val("GIT_LITERAL_PATHSPECS"), set("1"));
    assert_eq!(val("GIT_NO_REPLACE_OBJECTS"), set("1"));
    assert_eq!(val("LC_ALL"), set("C"));
    for name in [
        "SSH_ASKPASS",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_CEILING_DIRECTORIES",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_AUTHOR_DATE",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "GIT_COMMITTER_DATE",
    ] {
        assert_eq!(val(name), Some(None), "{name} is removed");
    }
}

#[test]
fn isolated_commands_inherit_no_configuration_from_the_environment() {
    // Set once and never removed: names no other test uses, and without
    // `GIT_CONFIG_COUNT` git ignores them.
    std::env::set_var("GIT_CONFIG_KEY_93", "user.name");
    std::env::set_var("GIT_CONFIG_VALUE_93", "Injected");
    let cmd = isolated_command(Path::new("."), &["commit"]);
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    for name in [
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_93",
        "GIT_CONFIG_VALUE_93",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
    ] {
        assert_eq!(
            envs.get(std::ffi::OsStr::new(name)).copied(),
            Some(None),
            "{name} is removed"
        );
    }
}

#[test]
fn credentials_are_removed_from_a_url() {
    for (url, expected) in [
        (
            "https://user:LEAK@github.com/o/r.git",
            "https://github.com/o/r.git",
        ),
        (
            "https://LEAK@github.com/o/r.git",
            "https://github.com/o/r.git",
        ),
        ("ssh://git@github.com/o/r.git", "ssh://github.com/o/r.git"),
        ("https://github.com/o/r.git", "https://github.com/o/r.git"),
        ("https://u:p@host", "https://host"),
        ("git@github.com:o/r.git", "github.com:o/r.git"),
        ("github.com:o/r.git", "github.com:o/r.git"),
        ("/srv/repos/a@b/r.git", "/srv/repos/a@b/r.git"),
        ("./a@b:c", "./a@b:c"),
    ] {
        assert_eq!(without_userinfo(url), expected, "{url}");
    }
}

#[test]
fn a_rev_is_a_commit_id_or_a_local_branch() {
    let id = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(branch_or_commit(id).unwrap(), id);
    assert_eq!(branch_or_commit("main").unwrap(), "refs/heads/main");
    assert_eq!(
        branch_or_commit("feedback/x").unwrap(),
        "refs/heads/feedback/x"
    );
    assert_eq!(branch_or_commit("refs/heads/x").unwrap(), "refs/heads/x");
    assert_eq!(
        branch_or_commit("refs/tags/v1").unwrap(),
        "refs/heads/refs/tags/v1"
    );
    assert!(matches!(
        branch_or_commit("-x"),
        Err(GitError::UnsafeArgument)
    ));
}

#[tokio::test]
async fn files_are_committed_byte_for_byte_whatever_the_attributes() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let ran = tmp.path().join("filter-ran");
    let filter = tmp.path().join("filter");
    std::fs::write(
        &filter,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ran.display()),
    )
    .unwrap();
    std::fs::set_permissions(&filter, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        repo.join(".gitattributes"),
        "*.png filter=lfs\n*.md filter=custom ident working-tree-encoding=UTF-16\n",
    )
    .unwrap();
    g(&repo, &["add", ".gitattributes"]);
    g(&repo, &["commit", "-q", "-m", "attributes"]);
    std::fs::write(repo.join(".git/info/attributes"), "* filter=info ident\n").unwrap();
    for driver in ["lfs", "custom", "info"] {
        for key in ["clean", "smudge", "process"] {
            g(
                &repo,
                &[
                    "config",
                    &format!("filter.{driver}.{key}"),
                    filter.to_str().unwrap(),
                ],
            );
        }
        g(
            &repo,
            &["config", &format!("filter.{driver}.required"), "true"],
        );
    }
    g(&repo, &["config", "user.name", "Test User"]);
    g(&repo, &["config", "user.email", "test@example.invalid"]);
    let dir = tmp.path().join("wt");
    let tip = g(&repo, &["rev-parse", "main"]);
    add_detached_worktree(&repo, &dir, &tip, "a test", &HooksOff::default())
        .await
        .unwrap();
    std::fs::create_dir_all(dir.join("d")).unwrap();
    let text = "a $Id: 0 $\r\nb\n";
    std::fs::write(dir.join("d/i.md"), text).unwrap();
    std::fs::write(dir.join("d/s.png"), b"\x89PNG\r\n").unwrap();
    let commit = commit_paths(&dir, &["d/i.md", "d/s.png"], "m", &HooksOff::default())
        .await
        .unwrap();
    assert_eq!(
        g(&repo, &["cat-file", "-p", &format!("{commit}:d/i.md")]),
        text.trim()
    );
    let out = std::process::Command::new("git")
        .args(["cat-file", "blob", &format!("{commit}:d/s.png")])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert_eq!(out.stdout, b"\x89PNG\r\n");
    assert_eq!(
        g(&repo, &["show", "--name-only", "--format=", &commit]),
        "d/i.md\nd/s.png"
    );
    assert!(!ran.exists(), "a filter of the repository ran");
}

/// A repository on `main` whose `origin` is a new bare repository; both.
fn repo_with_bare_origin(tmp: &Path) -> (PathBuf, PathBuf) {
    let repo = tmp.join("repo");
    init_repo(&repo, "main");
    let bare = tmp.join("origin.git");
    g(
        tmp,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    g(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
    (repo, bare)
}

#[tokio::test]
async fn a_push_refuses_option_like_names_before_git_runs() {
    let tmp = TempDir::new().unwrap();
    let (repo, bare) = repo_with_bare_origin(tmp.path());
    let tip = g(&repo, &["rev-parse", "main"]);
    for (commit, remote) in [
        (tip.as_str(), "--force"),
        (tip.as_str(), "+main"),
        (tip.as_str(), "-f"),
        ("-f", "main"),
        ("main", "main"),
    ] {
        let err = push_commit(&repo, commit, remote, Duration::from_secs(30))
            .await
            .unwrap_err();
        assert_eq!(err, PushError::Failed { status: None }, "{commit} {remote}");
    }
    assert_eq!(g(&bare, &["for-each-ref"]), "", "nothing was pushed");
}

#[tokio::test]
async fn a_push_that_does_not_finish_is_stopped() {
    let tmp = TempDir::new().unwrap();
    let (repo, bare) = repo_with_bare_origin(tmp.path());
    // The remote accepts the branch once its hook has slept for 2 seconds.
    let hook = bare.join("hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\nsleep 2\n").unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let tip = g(&repo, &["rev-parse", "main"]);
    let started = std::time::Instant::now();
    let err = push_commit(&repo, &tip, "feedback/x", Duration::from_secs(1))
        .await
        .unwrap_err();
    assert_eq!(err, PushError::Timeout);
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    // The whole push was killed, the remote side included: the branch
    // never arrives, even after the hook would have finished.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(g(&bare, &["for-each-ref"]), "");
}

#[tokio::test]
async fn an_lfs_pointer_in_any_commit_on_top_of_the_base_is_found() {
    const FOLDER: &str = "docs/issues/x";
    let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nsize 12345\n";
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    // Writes each file and commits; the commit.
    let commit = |files: &[(&str, &[u8])], message: &str| {
        for (path, bytes) in files {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        g(&dir, &["add", "-A"]);
        g(&dir, &["commit", "-q", "--allow-empty", "-m", message]);
        g(&dir, &["rev-parse", "HEAD"])
    };
    let base = commit(&[("docs/issues/x/issue.md", b"# x\n")], "base");
    let check = |head: String, max_commits: usize| {
        let (dir, base) = (dir.clone(), base.clone());
        async move { lfs_pointer_since(&dir, &base, &head, FOLDER, max_commits).await }
    };
    let branch = |name: &str| g(&dir, &["checkout", "-q", "-b", name, &base]);

    // A pointer added in one commit and replaced by the real file in
    // the next is still published with the branch's history.
    branch("history");
    commit(
        &[("docs/issues/x/demo.mp4", pointer)],
        "the demo, through LFS",
    );
    let replaced = commit(
        &[("docs/issues/x/demo.mp4", b"\0\0\0\x18ftypmp42")],
        "the demo",
    );
    assert_eq!(check(replaced, 10).await.unwrap(), LfsCheck::Pointer);

    // A pointer in the tip, in a subfolder, whatever the file is called.
    branch("tip");
    commit(&[("docs/issues/x/notes.md", b"notes\n")], "notes");
    let tip = commit(&[("docs/issues/x/sub/clip", pointer)], "a clip");
    assert_eq!(check(tip, 10).await.unwrap(), LfsCheck::Pointer);

    // No pointer in any commit under the folder: a large file that
    // starts like one (no pointer is over 1024 bytes), a small file that
    // only mentions the line later, a pointer outside the folder.
    branch("clean");
    let mut large = pointer.to_vec();
    large.resize(4096, b'v');
    commit(&[("docs/issues/x/big.bin", large.as_slice())], "large");
    commit(
        &[(
            "docs/issues/x/explainer.md",
            b"How LFS files look:\n\nversion https://git-lfs.github.com/spec/v1\n",
        )],
        "explainer",
    );
    commit(&[("elsewhere/demo.mp4", pointer)], "elsewhere");
    let clean = commit(&[("docs/issues/x/explainer.md", b"# Explainer\n")], "again");
    assert_eq!(check(clean.clone(), 10).await.unwrap(), LfsCheck::Clean);
    // Nothing on top of the base.
    assert_eq!(check(base.clone(), 10).await.unwrap(), LfsCheck::Clean);

    // Bounded as `changes_since` is.
    assert_eq!(check(clean, 3).await.unwrap(), LfsCheck::TooMany);
    g(&dir, &["checkout", "-q", "--orphan", "other"]);
    let other = commit(&[], "other");
    assert_eq!(check(other, 10).await.unwrap(), LfsCheck::NotOnBase);
    assert!(matches!(
        lfs_pointer_since(&dir, &base, "main", FOLDER, 10).await,
        Err(GitError::UnsafeArgument)
    ));
}

#[test]
fn a_push_is_never_forced_and_never_prompts() {
    let cmd = push_command(
        Path::new("."),
        &HooksOff::default(),
        "refs/heads/a:refs/heads/b",
    );
    let args = args_of(&cmd);
    let push = args.iter().position(|a| a == "push").unwrap();
    assert_eq!(
        args[push..],
        [
            "push",
            "--no-verify",
            "--no-signed",
            "--no-follow-tags",
            "--recurse-submodules=no",
            "--",
            "origin",
            "refs/heads/a:refs/heads/b",
        ]
    );
    assert!(args.contains(&"core.hooksPath=/dev/null".to_string()));
    assert!(!args
        .iter()
        .any(|a| a.contains("force") || a.starts_with('+')));
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    assert_eq!(
        envs.get(std::ffi::OsStr::new("GIT_TERMINAL_PROMPT"))
            .copied(),
        Some(Some(std::ffi::OsStr::new("0")))
    );
}

/// Writes an executable `pre-receive` hook into `bare` with this body.
fn pre_receive(bare: &Path, script: &str) {
    let hook = bare.join("hooks/pre-receive");
    std::fs::write(&hook, format!("#!/bin/sh\n{script}")).unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn a_branch_origin_has_with_other_commits_is_not_a_fast_forward() {
    let tmp = TempDir::new().unwrap();
    let (repo, bare) = repo_with_bare_origin(tmp.path());
    let push = |commit: String, branch: &'static str| {
        let repo = repo.clone();
        async move { push_commit(&repo, &commit, branch, Duration::from_secs(30)).await }
    };
    let first = g(&repo, &["rev-parse", "main"]);
    push(first.clone(), "idea/x").await.unwrap();

    // The earlier commit is here: git says "non-fast-forward".
    g(
        &repo,
        &["commit", "-q", "--amend", "--allow-empty", "-m", "amended"],
    );
    let amended = g(&repo, &["rev-parse", "main"]);
    assert_eq!(
        push(amended.clone(), "idea/x").await,
        Err(PushError::NotFastForward)
    );
    assert_eq!(g(&bare, &["rev-parse", "refs/heads/idea/x"]), first);

    // It is not (another clone pushed it): git says "fetch first".
    let other = tmp.path().join("other");
    init_repo(&other, "main");
    g(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
    let theirs = g(&other, &["rev-parse", "main"]);
    g(
        &other,
        &[
            "push",
            "-q",
            bare.to_str().unwrap(),
            "main:refs/heads/idea/y",
        ],
    );
    assert!(
        std::process::Command::new("git")
            .args(["cat-file", "-e", &format!("{theirs}^{{commit}}")])
            .current_dir(&repo)
            .output()
            .is_ok_and(|out| !out.status.success()),
        "not in this repository"
    );
    assert_eq!(
        push(amended.clone(), "idea/y").await,
        Err(PushError::NotFastForward)
    );
    assert_eq!(g(&bare, &["rev-parse", "refs/heads/idea/y"]), theirs);

    // A hook that declines a fast-forward (and prints what looks like
    // git's own line) is a rejection like any other.
    push(amended.clone(), "idea/z").await.unwrap();
    pre_receive(
        &bare,
        "echo ' ! [rejected] main -> x (non-fast-forward)' >&2\nexit 1\n",
    );
    g(&repo, &["commit", "-q", "--allow-empty", "-m", "on top"]);
    let on_top = g(&repo, &["rev-parse", "main"]);
    assert_eq!(push(on_top, "idea/z").await, Err(PushError::Rejected));
    assert_eq!(g(&bare, &["rev-parse", "refs/heads/idea/z"]), amended);
}

#[test]
fn push_failures_are_classified_from_gits_messages() {
    let cases = [
            (
                " ! [rejected]        main -> x (non-fast-forward)",
                PushError::NotFastForward,
            ),
            (
                "To ../bare.git\n ! [rejected]        0123abc -> x (fetch first)\nerror: failed to push some refs",
                PushError::NotFastForward,
            ),
            (" ! [rejected]        v1 -> v1 (already exists)", PushError::Rejected),
            (
                " ! [remote rejected] main -> x (pre-receive hook declined)",
                PushError::Rejected,
            ),
            (
                "remote:  ! [rejected] main -> x (non-fast-forward)        \n ! [remote rejected] main -> x (pre-receive hook declined)",
                PushError::Rejected,
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                PushError::Auth,
            ),
            ("remote: Invalid username or password.", PushError::Auth),
            ("fatal: Authentication failed for 'https://github.com/o/r.git/'", PushError::Auth),
            ("git@github.com: Permission denied (publickey).", PushError::Auth),
            (
                "fatal: unable to access 'https://x/': The requested URL returned error: 403",
                PushError::Auth,
            ),
            (
                "fatal: 'origin' does not appear to be a git repository",
                PushError::NoRemote,
            ),
            (
                "fatal: '/x/LEAK' does not appear to be a git repository",
                PushError::Failed { status: Some(128) },
            ),
        ];
    for (output, expected) in cases {
        assert_eq!(
            classify_push_failure(output, Some(128)),
            expected,
            "{output}"
        );
    }
}

#[test]
fn git_errors_of_the_feedback_tool_hold_no_output() {
    assert_eq!(
        GitError::Failed { status: Some(128) }.to_string(),
        "git failed (exit status 128)"
    );
    assert_eq!(
        CommitError::Failed { status: None }.to_string(),
        "git could not commit (no exit status)"
    );
}

#[tokio::test]
async fn validate_repo_returns_root_and_default_branch() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path(), "main");
    let sub = tmp.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let info = validate_repo(&sub).await.unwrap();
    assert_eq!(canon(&info.root), canon(tmp.path()));
    assert_eq!(info.default_branch, "main");
}

#[tokio::test]
async fn validate_repo_uses_origin_head_when_present() {
    let tmp = TempDir::new().unwrap();
    let upstream = tmp.path().join("up");
    init_repo(&upstream, "trunk");
    let clone = tmp.path().join("clone");
    g(
        tmp.path(),
        &["clone", upstream.to_str().unwrap(), clone.to_str().unwrap()],
    );
    g(&clone, &["checkout", "-b", "feature"]);
    let info = validate_repo(&clone).await.unwrap();
    assert_eq!(info.default_branch, "trunk");
}

#[tokio::test]
async fn validate_repo_handles_spaces_and_unicode_paths() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("répo é 1");
    init_repo(&repo, "main");
    let info = validate_repo(&repo).await.unwrap();
    assert_eq!(canon(&info.root), canon(&repo));
    assert_eq!(info.default_branch, "main");
}

#[tokio::test]
async fn validate_repo_rejects_non_git_dir() {
    let tmp = TempDir::new().unwrap();
    let err = validate_repo(tmp.path()).await.unwrap_err();
    assert!(matches!(err, GitError::NotAGitRepo), "{err:?}");
}

#[tokio::test]
async fn validate_repo_rejects_a_path_that_is_not_a_directory() {
    let tmp = TempDir::new().unwrap();
    let missing = tmp.path().join("nope");
    let err = validate_repo(&missing).await.unwrap_err();
    assert!(
        matches!(&err, GitError::PathNotFound(p) if *p == missing),
        "{err:?}"
    );
    let file = tmp.path().join("file.txt");
    std::fs::write(&file, "x").unwrap();
    let err = validate_repo(&file).await.unwrap_err();
    assert!(
        matches!(&err, GitError::PathNotFound(p) if *p == file),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_new_repository_is_not_made_at_a_path_with_dot_dot() {
    // `missing/..` names `tmp` to git once `missing` is made, so the
    // checks and git would see different folders: nothing runs.
    let tmp = TempDir::new().unwrap();
    let full = tmp.path().join("full");
    std::fs::create_dir(&full).unwrap();
    std::fs::write(full.join("notes.txt"), "keep me").unwrap();
    let missing = tmp.path().join("missing");
    let err = super::init_repo(&missing.join("..").join("full"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, GitError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput),
        "{err:?}"
    );
    assert!(!missing.exists());
    assert!(!full.join(".git").exists());
}

#[tokio::test]
async fn validate_repo_rejects_bare_repo() {
    let tmp = TempDir::new().unwrap();
    g(tmp.path(), &["init", "--bare", "-b", "main"]);
    let err = validate_repo(tmp.path()).await.unwrap_err();
    assert!(matches!(err, GitError::BareRepo), "{err:?}");
}

#[tokio::test]
async fn validate_repo_detached_head_without_main_errors() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path(), "trunk");
    g(tmp.path(), &["checkout", "--detach"]);
    let err = validate_repo(tmp.path()).await.unwrap_err();
    assert!(matches!(err, GitError::NoDefaultBranch), "{err:?}");
}

#[tokio::test]
async fn validate_repo_detached_head_with_local_main_returns_main() {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path(), "main");
    g(tmp.path(), &["checkout", "--detach"]);
    let info = validate_repo(tmp.path()).await.unwrap();
    assert_eq!(info.default_branch, "main");
}

#[tokio::test]
async fn create_worktree_checks_out_new_branch_from_base() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let wts = tmp.path().join("wts").join("nested");
    let dir = create_worktree(&repo, &wts, "agent/x", "main")
        .await
        .unwrap();
    assert_eq!(dir, wts.join("agent-x"));
    assert!(dir.is_dir());
    assert_eq!(g(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/x");
    // The main checkout is untouched.
    assert_eq!(g(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
}

#[tokio::test]
async fn create_worktree_existing_branch_errors() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let wts = tmp.path().join("wts");
    create_worktree(&repo, &wts, "agent/x", "main")
        .await
        .unwrap();
    let err = create_worktree(&repo, &wts, "agent/x", "main")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, GitError::BranchExists(b) if b == "agent/x"),
        "{err:?}"
    );
}

#[tokio::test]
async fn remove_worktree_deletes_directory() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let dir = create_worktree(&repo, &tmp.path().join("wts"), "agent/y", "main")
        .await
        .unwrap();
    std::fs::write(dir.join("dirty.txt"), "uncommitted").unwrap();
    remove_worktree(&repo, &dir).await.unwrap();
    assert!(!dir.exists());
}

#[tokio::test]
async fn create_worktree_refuses_a_taken_folder_before_git_makes_a_branch() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let wts = tmp.path().join("wts");
    let taken = wts.join("intent-x");
    std::fs::create_dir_all(&taken).unwrap();
    std::fs::write(taken.join("theirs.txt"), "in the way").unwrap();

    let err = create_worktree(&repo, &wts, "intent/x", "main")
        .await
        .unwrap_err();

    assert!(
        matches!(&err, GitError::WorktreeExists(dir) if dir == &taken),
        "{err:?}"
    );
    // git never ran: it would have made the branch before failing.
    assert_eq!(g(&repo, &["branch", "--list", "intent/x"]), "");
    assert_eq!(
        std::fs::read_to_string(taken.join("theirs.txt")).unwrap(),
        "in the way"
    );
}

#[tokio::test]
async fn create_worktree_uses_a_folder_that_is_empty() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let wts = tmp.path().join("wts");
    std::fs::create_dir_all(wts.join("agent-x")).unwrap();

    let dir = create_worktree(&repo, &wts, "agent/x", "main")
        .await
        .unwrap();

    assert_eq!(g(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/x");
}

#[test]
fn worktree_add_failures_are_classified_from_gits_messages() {
    let dir = Path::new("/home/worktrees/app/intent-x");
    let classify = |stderr: &str| worktree_add_failure(stderr.to_owned(), "intent/x", dir);
    // git names the branch it is about to make before it finds the
    // folder taken: that alone must not read as a taken branch.
    let folder_taken = "Preparing worktree (new branch 'intent/x')\n\
                            fatal: '/home/worktrees/app/intent-x' already exists";
    assert!(
        matches!(classify(folder_taken), GitError::WorktreeExists(d) if d == dir),
        "{:?}",
        classify(folder_taken)
    );
    let branch_taken = "Preparing worktree (new branch 'intent/x')\n\
                            fatal: a branch named 'intent/x' already exists";
    assert!(
        matches!(classify(branch_taken), GitError::BranchExists(b) if b == "intent/x"),
        "{:?}",
        classify(branch_taken)
    );
    // Older gits start the sentence with a capital.
    assert!(matches!(
        classify("fatal: A branch named 'intent/x' already exists."),
        GitError::BranchExists(_)
    ));
    // A folder that is gone but still registered as a worktree is taken too.
    let registered = "Preparing worktree (new branch 'intent/x')\n\
                          fatal: '/home/worktrees/app/intent-x' is a missing but already \
                          registered worktree;\nuse 'add -f' to override, or 'prune' or 'remove' to clear";
    assert!(
        matches!(classify(registered), GitError::WorktreeExists(d) if d == dir),
        "{:?}",
        classify(registered)
    );
    assert!(matches!(
        classify("fatal: not a git repository (or any of the parent directories): .git"),
        GitError::NotAGitRepo
    ));
    assert!(matches!(
        classify("fatal: invalid reference: nope"),
        GitError::Command { stderr } if stderr == "fatal: invalid reference: nope"
    ));
}

/// The pid a hook wrote to `file`, once it is there.
async fn pid_in(file: &Path) -> String {
    for _ in 0..100 {
        if let Ok(pid) = std::fs::read_to_string(file) {
            if !pid.trim().is_empty() {
                return pid.trim().to_owned();
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} was never written", file.display());
}

/// The process id written in `file`, waiting up to `patience` for it.
async fn pid_within(file: &Path, patience: Duration) -> String {
    let began = std::time::Instant::now();
    loop {
        if let Ok(pid) = std::fs::read_to_string(file) {
            if !pid.trim().is_empty() {
                return pid.trim().to_owned();
            }
        }
        assert!(
            began.elapsed() < patience,
            "{} was never written",
            file.display()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Makes `script` the repository's hook `name`, in a hooks folder of the
/// test's own (whatever the user's git is configured to use).
fn hook(tmp: &Path, repo: &Path, name: &str, script: &str) {
    let hooks = tmp.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let file = hooks.join(name);
    std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    g(repo, &["config", "core.hooksPath", hooks.to_str().unwrap()]);
}

#[tokio::test]
async fn discarding_an_unfinished_worktree_leaves_other_registrations_alone() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    // A worktree of the user's whose folder is missing (moved, or on a
    // volume that is not mounted): git would prune it, with what was
    // staged there.
    let theirs = tmp.path().join("elsewhere").join("theirs");
    g(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "theirs",
            theirs.to_str().unwrap(),
        ],
    );
    std::fs::remove_dir_all(&theirs).unwrap();
    // What a checkout that was stopped before git knew the folder left.
    let wts = tmp.path().join("wts");
    let ours = wts.join("agent-x");
    std::fs::create_dir_all(&ours).unwrap();
    std::fs::write(ours.join("half.txt"), "half a checkout").unwrap();

    discard_unfinished_worktree(&repo, &ours, "agent/x", "main").await;

    assert!(!ours.exists());
    let listed = g(&repo, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains("branch refs/heads/theirs"), "{listed}");
}

#[tokio::test]
async fn a_process_a_hook_left_holding_the_pipes_does_not_hold_up_the_checkout() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    // The hook returns at once, but what it started keeps git's stderr.
    let pid_file = tmp.path().join("left.pid");
    hook(
        tmp.path(),
        &repo,
        "post-checkout",
        &format!("sleep 120 &\necho $! > '{}'", pid_file.display()),
    );
    let wts = tmp.path().join("wts");

    // With the checkout's own time: how soon a loaded machine gets git to
    // its hook is not what is proved.
    let started = std::time::Instant::now();
    let made = create_worktree(&repo, &wts, "agent/x", "main").await;
    let took = started.elapsed();
    let left = pid_in(&pid_file).await;
    // What git left running is left alone; the test stops it itself.
    let was_alive = alive(&left);
    let _ = std::process::Command::new("kill").arg(&left).status();

    let dir = made.expect("git itself had finished");
    // Far less than the 120 s of what the hook left: it was not waited for.
    assert!(took < Duration::from_secs(60), "{took:?}");
    assert_eq!(g(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/x");
    assert!(was_alive, "the process git left was stopped");
}

#[tokio::test]
async fn a_git_that_is_stopped_gets_to_remove_its_lock_files() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    // git holds `refs/heads/agent/x.lock` while this hook runs.
    hook(
        tmp.path(),
        &repo,
        "reference-transaction",
        "if [ \"$1\" = prepared ]; then sleep 30; fi",
    );
    let wts = tmp.path().join("wts");

    let err = TIMEOUT_OVERRIDE
        .scope(
            Duration::from_secs(3),
            create_worktree(&repo, &wts, "agent/x", "main"),
        )
        .await
        .unwrap_err();

    assert!(matches!(err, GitError::TimedOut), "{err:?}");
    let lock = repo.join(".git/refs/heads/agent/x.lock");
    assert!(!lock.exists(), "git was killed holding its lock");
    // So the same branch can be made once the hook is out of the way.
    g(&repo, &["config", "--unset", "core.hooksPath"]);
    create_worktree(&repo, &wts, "agent/x", "main")
        .await
        .unwrap();
}

#[tokio::test]
async fn create_worktree_refuses_a_dangling_link_before_git_makes_a_branch() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    let wts = tmp.path().join("wts");
    std::fs::create_dir_all(&wts).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("nowhere"), wts.join("intent-x")).unwrap();

    let err = create_worktree(&repo, &wts, "intent/x", "main")
        .await
        .unwrap_err();

    assert!(matches!(err, GitError::WorktreeExists(_)), "{err:?}");
    assert_eq!(g(&repo, &["branch", "--list", "intent/x"]), "");
}

/// Whether a process with this id exists.
fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[tokio::test]
async fn a_checkout_that_does_not_finish_is_stopped_with_what_it_started() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    // The repository's checkout hook outlives anything the test waits for.
    let hooks = tmp.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    let pid_file = tmp.path().join("hook.pid");
    let hook = hooks.join("post-checkout");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\necho $$ > '{}'\nsleep 300\n", pid_file.display()),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    g(
        &repo,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let wts = tmp.path().join("wts");

    // The checkout's time is up once its hook has started, however long a
    // loaded machine takes to get git there: the same stop as at its
    // timeout, said by the test instead of a guessed number of seconds. The
    // commands that take back what it made keep their whole time.
    let time_up = std::sync::Arc::new(tokio::sync::Notify::new());
    let started = std::time::Instant::now();
    let checkout = TIME_UP.scope(
        time_up.clone(),
        create_worktree(&repo, &wts, "agent/x", "main"),
    );
    let hook_started = async {
        let pid = pid_within(&pid_file, Duration::from_secs(60)).await;
        time_up.notify_one();
        pid
    };
    let (made, pid) = tokio::join!(checkout, hook_started);
    let err = made.unwrap_err();

    assert!(matches!(err, GitError::TimedOut), "{err:?}");
    // Far less than the hook's own 300 s: it was not waited for.
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "{:?}",
        started.elapsed()
    );
    // The hook was stopped with git, not left running on its own.
    let pid = pid.as_str();
    for _ in 0..300 {
        if !alive(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!alive(pid), "the checkout hook is still running");
    // Nothing of the unfinished worktree is left: no folder, no
    // registration, no branch.
    assert!(!wts.join("agent-x").exists());
    let listed = g(&repo, &["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
    assert_eq!(g(&repo, &["branch", "--list", "agent/x"]), "");
    // The same branch can be made once the hook is out of the way.
    g(&repo, &["config", "--unset", "core.hooksPath"]);
    let dir = create_worktree(&repo, &wts, "agent/x", "main")
        .await
        .unwrap();
    assert!(dir.is_dir());
}

#[tokio::test]
async fn a_local_branch_is_its_exact_spelling_whether_its_ref_is_loose_or_packed() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "main");
    g(&repo, &["checkout", "-q", "-b", "feat/x"]);
    g(&repo, &["commit", "-q", "--allow-empty", "-m", "feat x"]);
    g(&repo, &["checkout", "-q", "main"]);
    g(&repo, &["branch", "feat/xy"]);
    g(&repo, &["tag", "only-a-tag"]);
    let main = g(&repo, &["rev-parse", "refs/heads/main"]);
    let feat = g(&repo, &["rev-parse", "refs/heads/feat/x"]);
    assert_ne!(main, feat);
    for packed in [false, true] {
        if packed {
            g(&repo, &["pack-refs", "--all"]);
            assert!(!repo.join(".git/refs/heads/feat/x").exists());
        }
        for (name, want) in [
            ("main", Some(&main)),
            ("feat/x", Some(&feat)),
            ("feat/xy", Some(&main)),
            // Another spelling of a branch: on a file system that
            // ignores case, a loose ref's file answers for it.
            ("MAIN", None),
            ("Main", None),
            ("FEAT/X", None),
            ("FEAT/x", None),
            ("feat/X", None),
            // Part of a branch's name, or more than it.
            ("feat", None),
            ("x", None),
            ("feat/x/y", None),
            // Not a branch.
            ("only-a-tag", None),
            ("gone", None),
        ] {
            assert_eq!(
                local_branch_commit(&repo, name).await.unwrap().as_ref(),
                want,
                "{name}, packed: {packed}"
            );
        }
    }
}

#[test]
fn an_untrusted_checkout_runs_no_hook_monitor_or_fetch() {
    let args = ["worktree", "add", "--", "dir", "commit"];
    let cmd = Checkout::Untrusted.command(Path::new("."), &args);
    let mut want: Vec<String> = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
    ]
    .map(String::from)
    .into();
    for event in HOOK_EVENTS {
        want.extend(["-c".to_owned(), format!("hook.{event}.enabled=false")]);
    }
    want.extend(args.map(String::from));
    assert_eq!(args_of(&cmd), want);
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    let val = |k: &str| envs.get(std::ffi::OsStr::new(k)).copied();
    let set = |v: &'static str| Some(Some(std::ffi::OsStr::new(v)));
    assert_eq!(val("GIT_LFS_SKIP_SMUDGE"), set("1"));
    assert_eq!(val("GIT_NO_LAZY_FETCH"), set("1"));
    assert_eq!(val("GIT_TERMINAL_PROMPT"), set("0"));
    // Every other checkout is the command it always was.
    let envs_of = |cmd: &Command| -> Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned)))
            .collect()
    };
    let configured = Checkout::Configured.command(Path::new("."), &args);
    let plain = git_command(Path::new("."), &args);
    assert_eq!(args_of(&configured), args.map(String::from));
    assert_eq!(envs_of(&configured), envs_of(&plain));
    // The list of githooks(5): each event once, the checkout's among them.
    let events: std::collections::HashSet<&str> = HOOK_EVENTS.into_iter().collect();
    assert_eq!(events.len(), HOOK_EVENTS.len());
    for event in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        assert!(events.contains(event), "{event}");
    }
}

#[tokio::test]
async fn the_feedback_tools_commit_runs_no_hook_defined_in_configuration() {
    on_each_git(
        "the_feedback_tools_commit_runs_no_hook_defined_in_configuration",
        |program, version| async move {
            let tmp = TempDir::new().unwrap();
            let repo = tmp.path().join("repo");
            init_repo(&repo, "main");
            g(&repo, &["config", "user.name", "Test User"]);
            g(&repo, &["config", "user.email", "test@example.invalid"]);
            // Hooks defined in the repository's own configuration, each
            // noting that it ran. `--no-verify` already keeps
            // `pre-commit` and `commit-msg` from the tool's commit; the
            // others it does not.
            let events = [
                "pre-commit",
                "prepare-commit-msg",
                "commit-msg",
                "post-commit",
                "reference-transaction",
                "post-index-change",
            ];
            let ran = |event: &str| tmp.path().join(format!("{event}-ran"));
            for event in events {
                g(
                    &repo,
                    &["config", &format!("hook.note-{event}.event"), event],
                );
                g(
                    &repo,
                    &[
                        "config",
                        &format!("hook.note-{event}.command"),
                        &format!("touch '{}'; :", ran(event).display()),
                    ],
                );
            }
            // The tool's sequence: the names read once, then the
            // worktree, its index, the files and the commit.
            let hooks = HooksOff::read(&repo).await;
            let dir = tmp.path().join("wt");
            let tip = g(&repo, &["rev-parse", "main"]);
            add_detached_worktree(&repo, &dir, &tip, "a test", &hooks)
                .await
                .unwrap();
            std::fs::write(dir.join("f.txt"), "f\n").unwrap();
            let commit = commit_paths(&dir, &["f.txt"], "m", &hooks).await.unwrap();
            create_branch(&repo, "docs/f", &commit, &hooks)
                .await
                .unwrap();
            let by_the_tool: Vec<&str> = events.into_iter().filter(|e| ran(e).exists()).collect();
            assert!(by_the_tool.is_empty(), "{version}: {by_the_tool:?} ran");
            // A commit made by hand there, with the same git, runs them
            // where that git runs hooks defined in configuration at all.
            let by_hand = std::process::Command::new(&program)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(["commit", "-q", "--allow-empty", "-m", "by hand"])
                .current_dir(&dir)
                .env_remove("GIT_DIR")
                .status()
                .unwrap();
            assert!(by_hand.success());
            if runs_hooks_from_configuration(&version) {
                for event in [
                    "pre-commit",
                    "prepare-commit-msg",
                    "commit-msg",
                    "post-commit",
                    "reference-transaction",
                ] {
                    assert!(
                        ran(event).exists(),
                        "{version}: {event} did not run on a commit by hand"
                    );
                }
            } else {
                assert!(!ran("post-commit").exists(), "{version}");
                println!("{version} runs no hook defined in configuration");
            }
        },
    )
    .await;
}

#[tokio::test]
async fn the_feedback_tools_push_runs_no_hook_defined_in_configuration() {
    on_each_git(
        "the_feedback_tools_push_runs_no_hook_defined_in_configuration",
        |program, version| async move {
            let tmp = TempDir::new().unwrap();
            let (repo, bare) = repo_with_bare_origin(tmp.path());
            // Hooks defined in the repository's own configuration, each
            // noting that it ran. `--no-verify` keeps `pre-push` from
            // the push; a push also updates the repository's own
            // remote-tracking branch, which `reference-transaction` sees.
            let events = ["pre-push", "reference-transaction"];
            let ran = |event: &str| tmp.path().join(format!("{event}-ran"));
            for event in events {
                g(
                    &repo,
                    &["config", &format!("hook.note-{event}.event"), event],
                );
                g(
                    &repo,
                    &[
                        "config",
                        &format!("hook.note-{event}.command"),
                        &format!("touch '{}'; :", ran(event).display()),
                    ],
                );
            }
            let tip = g(&repo, &["rev-parse", "main"]);
            push_commit(&repo, &tip, "feedback/x", Duration::from_secs(30))
                .await
                .unwrap();
            assert_eq!(
                g(&bare, &["rev-parse", "refs/heads/feedback/x"]),
                tip,
                "{version}"
            );
            let by_the_tool: Vec<&str> = events.into_iter().filter(|e| ran(e).exists()).collect();
            assert!(by_the_tool.is_empty(), "{version}: {by_the_tool:?} ran");
            // A push made by hand with the same git runs them where that
            // git runs hooks defined in configuration at all.
            let by_hand = std::process::Command::new(&program)
                .args(["push", "-q", "origin", "main:refs/heads/by-hand"])
                .current_dir(&repo)
                .env_remove("GIT_DIR")
                .status()
                .unwrap();
            assert!(by_hand.success(), "{version}");
            for event in events {
                assert_eq!(
                    ran(event).exists(),
                    runs_hooks_from_configuration(&version),
                    "{version}: {event}"
                );
            }
        },
    )
    .await;
}

/// Runs `test` with each git program [`programs_to_test`] finds, its
/// version beside it, and says which versions it ran on.
async fn on_each_git<F, Fut>(name: &str, test: F)
where
    F: Fn(PathBuf, String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let mut ran_on = Vec::new();
    for (program, version) in programs_to_test() {
        with_git_program(program.clone(), test(program, version.clone())).await;
        ran_on.push(version);
    }
    println!("{name} ran on: {}", ran_on.join("; "));
}

/// The names of the files in `marks` whose lines (folders, from `pwd`)
/// name `dir`.
fn ran_in(marks: &Path, dir: &Path) -> Vec<String> {
    let dir = canon(dir);
    let mut names: Vec<String> = std::fs::read_dir(marks)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|file| {
            std::fs::read_to_string(file)
                .unwrap()
                .lines()
                .any(|line| std::fs::canonicalize(line).ok().as_deref() == Some(dir.as_path()))
        })
        .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A repository on `main` with files (one in a folder, one that may be
/// run, a link), and the commit that holds them.
fn repo_with_files(tmp: &Path) -> (PathBuf, String) {
    let repo = tmp.join("repo");
    init_repo(&repo, "main");
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    std::fs::create_dir(repo.join("d")).unwrap();
    std::fs::write(repo.join("d/b.txt"), "b\n").unwrap();
    std::fs::write(repo.join("run.sh"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(
        repo.join("run.sh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    std::os::unix::fs::symlink("a.txt", repo.join("link")).unwrap();
    g(&repo, &["add", "a.txt", "d/b.txt", "run.sh", "link"]);
    g(&repo, &["commit", "-q", "-m", "files"]);
    let commit = g(&repo, &["rev-parse", "HEAD"]);
    (repo, commit)
}

#[tokio::test]
async fn an_untrusted_checkout_runs_no_hook_on_the_branchs_files() {
    on_each_git(
        "an_untrusted_checkout_runs_no_hook_on_the_branchs_files",
        |_program, version| async move {
            let tmp = TempDir::new().unwrap();
            let (repo, commit) = repo_with_files(tmp.path());
            let marks = tmp.path().join("marks");
            std::fs::create_dir(&marks).unwrap();
            // Each hook notes the folder it ran in.
            let note = |name: &str| format!("pwd >> '{}'; :", marks.join(name).display());
            // Hooks of the repository's configuration for each event the
            // filling fires, and the same through an include that
            // applies only on an agent's branch, so only in the new
            // worktree.
            let include = tmp.path().join("on-agent-branches.inc");
            let mut included = String::new();
            for event in FILL_EVENTS {
                g(
                    &repo,
                    &["config", &format!("hook.repo-{event}.event"), event],
                );
                g(
                    &repo,
                    &[
                        "config",
                        &format!("hook.repo-{event}.command"),
                        &note(&format!("repo-{event}")),
                    ],
                );
                included += &format!(
                    "[hook \"branch-{event}\"]\n\tevent = {event}\n\tcommand = \"{}\"\n",
                    note(&format!("branch-{event}"))
                );
            }
            std::fs::write(&include, included).unwrap();
            g(
                &repo,
                &[
                    "config",
                    "includeIf.onbranch:agent/**.path",
                    include.to_str().unwrap(),
                ],
            );
            // And the hooks folder.
            hook(
                tmp.path(),
                &repo,
                "post-checkout",
                &format!("pwd >> '{}'", marks.join("folder-post-checkout").display()),
            );

            let wts = tmp.path().join("wts");
            let dir = create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
                .await
                .unwrap();
            assert_eq!(std::fs::read_to_string(dir.join("d/b.txt")).unwrap(), "b\n");
            assert_eq!(
                ran_in(&marks, &dir),
                Vec::<String>::new(),
                "{version}: a hook ran on the branch's files"
            );
            // Only now: a `git status` of the test's own refreshes the
            // index, which runs `post-index-change` hooks there.
            assert_eq!(g(&dir, &["status", "--porcelain"]), "");

            // An ordinary checkout runs them in its worktree.
            let other = create_worktree(&repo, &wts, "agent/y", &commit)
                .await
                .unwrap();
            let mut want = vec!["folder-post-checkout".to_owned()];
            if runs_hooks_from_configuration(&version) {
                for event in FILL_EVENTS {
                    want.push(format!("branch-{event}"));
                    want.push(format!("repo-{event}"));
                }
            } else {
                println!("{version} runs no hook defined in configuration");
            }
            want.sort();
            assert_eq!(ran_in(&marks, &other), want, "{version}");
        },
    )
    .await;
}

#[tokio::test]
async fn an_untrusted_checkout_leaves_the_worktree_the_old_command_left() {
    on_each_git(
        "an_untrusted_checkout_leaves_the_worktree_the_old_command_left",
        |_program, version| async move {
            let tmp = TempDir::new().unwrap();
            let (repo, commit) = repo_with_files(tmp.path());
            let wts = tmp.path().join("wts");
            let new = create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
                .await
                .unwrap();
            let old = create_worktree(&repo, &wts, "agent/y", &commit)
                .await
                .unwrap();
            let state = |dir: &Path, branch: &str| {
                assert_eq!(
                    g(dir, &["symbolic-ref", "HEAD"]),
                    format!("refs/heads/{branch}")
                );
                let reflog = |rev: &str| g(dir, &["reflog", "show", "--format=%gs", rev]);
                let mut files: Vec<(String, u32, String)> = Vec::new();
                for line in g(dir, &["ls-files"]).lines() {
                    let path = dir.join(line);
                    let meta = std::fs::symlink_metadata(&path).unwrap();
                    let content = if meta.file_type().is_symlink() {
                        format!("-> {}", std::fs::read_link(&path).unwrap().display())
                    } else {
                        std::fs::read_to_string(&path).unwrap()
                    };
                    let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
                    files.push((line.to_owned(), mode & 0o111, content));
                }
                (
                    g(dir, &["rev-parse", "HEAD"]),
                    g(dir, &["status", "--porcelain", "--ignored"]),
                    g(dir, &["ls-files", "--stage"]),
                    files,
                    g(dir, &["rev-parse", "ORIG_HEAD"]),
                    reflog(&format!("refs/heads/{branch}")),
                    reflog("HEAD"),
                )
            };
            assert_eq!(state(&new, "agent/x"), state(&old, "agent/y"), "{version}");
            assert_eq!(g(&new, &["rev-parse", "HEAD"]), commit);
        },
    )
    .await;
}

/// A git program that is the one on `PATH` but says it is `version`
/// and answers `hook …` with `hook_answer`, a shell command.
pub(super) fn fake_git(tmp: &Path, version: &str, hook_answer: &str) -> PathBuf {
    let path = tmp.join("fake-git");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
                 [ \"$1\" = --version ] && {{ echo '{version}'; exit 0; }}\n\
                 for arg in \"$@\"; do [ \"$arg\" = hook ] && {{ {hook_answer}; }}; done\n\
                 exec git \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn an_untrusted_checkout_that_cannot_be_made_safe_leaves_nothing() {
    for (case, version, hook_answer, name) in [
        (
            "a hook is still on",
            "git version 2.99.0",
            "printf 'on-anyway\\000'; exit 0",
            "plain",
        ),
        (
            "the question cannot be asked",
            "git version 2.99.0",
            "exit 3",
            "plain",
        ),
        (
            "the answer cannot be read",
            "git version 2.99.0",
            "printf 'disabled'; exit 0",
            "plain",
        ),
        (
            "a name breaks the rule",
            "git version 2.99.0",
            "exit 1",
            "bad name",
        ),
        (
            "the version cannot be read",
            "a git of some kind",
            "exit 1",
            "plain",
        ),
    ] {
        let tmp = TempDir::new().unwrap();
        let (repo, commit) = repo_with_files(tmp.path());
        g(
            &repo,
            &["config", &format!("hook.{name}.event"), "post-index-change"],
        );
        g(&repo, &["config", &format!("hook.{name}.command"), "true"]);
        let program = fake_git(tmp.path(), version, hook_answer);
        let wts = tmp.path().join("wts");
        let made = with_git_program(
            program,
            create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted),
        )
        .await;
        assert!(matches!(made, Err(GitError::NotSafe)), "{case}: {made:?}");
        // Nothing is left: no folder, no registration, no branch.
        assert!(!wts.join("agent-x").exists(), "{case}");
        let listed = g(&repo, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 1, "{case}: {listed}");
        assert_eq!(g(&repo, &["branch", "--list", "agent/x"]), "", "{case}");
    }
}

/// A git program that is `real`, but answers the first `--version` it
/// is asked with `old`: a git that was changed at its path after it was
/// first asked. Beside it, the file where it notes each command it is
/// given, a line of arguments each.
fn git_that_was_older(tmp: &Path, real: &Path, old: &str) -> (PathBuf, PathBuf) {
    let path = tmp.join("git-that-was-older");
    let asked = tmp.join("asked");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
                 printf '%s\\n' \"$*\" >> '{asked}'\n\
                 if [ \"$1\" = --version ] && [ ! -e '{answered}' ]; then\n\
                 \t: > '{answered}'; echo '{old}'; exit 0\n\
                 fi\n\
                 exec '{real}' \"$@\"\n",
            asked = asked.display(),
            answered = tmp.join("answered-as-older").display(),
            real = real.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    (path, asked)
}

// The git at a path can change while the daemon runs (on macOS
// `/usr/bin/git` is the selected developer tools' git, and an update of
// them changes it): what it said at an earlier checkout decides nothing.
#[tokio::test]
async fn an_untrusted_checkout_reads_the_gits_version_every_time() {
    on_each_git(
        "an_untrusted_checkout_reads_the_gits_version_every_time",
        |real, version| async move {
            let tmp = TempDir::new().unwrap();
            let (repo, commit) = repo_with_files(tmp.path());
            let marks = tmp.path().join("marks");
            std::fs::create_dir(&marks).unwrap();
            // A hook of the repository's configuration for each event
            // the filling fires, noting the folder it ran in.
            let mut hooks = Vec::new();
            for event in FILL_EVENTS {
                let name = format!("repo-{event}");
                g(&repo, &["config", &format!("hook.{name}.event"), event]);
                g(
                    &repo,
                    &[
                        "config",
                        &format!("hook.{name}.command"),
                        &format!("pwd >> '{}'; :", marks.join(&name).display()),
                    ],
                );
                hooks.push(name);
            }
            hooks.sort();
            let (program, asked) = git_that_was_older(tmp.path(), &real, "git version 2.50.1");
            let asked = || -> Vec<String> {
                let noted = std::fs::read_to_string(&asked).unwrap();
                noted.lines().map(str::to_owned).collect()
            };
            let wts = tmp.path().join("wts");
            with_git_program(program, async {
                // The first checkout is told the older version.
                create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
                    .await
                    .unwrap();
                let before = asked().len();
                let dir =
                    create_worktree_with(&repo, &wts, "agent/y", &commit, Checkout::Untrusted)
                        .await
                        .unwrap();
                assert_eq!(std::fs::read_to_string(dir.join("d/b.txt")).unwrap(), "b\n");
                // The second asked again, and so was told the truth.
                let second = asked().split_off(before);
                let ran = |command: &str| second.iter().any(|line| line.ends_with(command));
                assert!(
                    ran("--version"),
                    "{version}: the version was not asked again: {second:#?}"
                );
                if !runs_hooks_from_configuration(&version) {
                    println!("{version} runs no hook defined in configuration");
                    return;
                }
                // So it made the check: the names read, and the
                // question asked for each event the filling fires.
                let names = format!(" {} {HOOK_KEYS_PATTERN}", HOOK_KEYS.join(" "));
                assert!(ran(&names), "{version}: no name was read: {second:#?}");
                for event in FILL_EVENTS {
                    assert!(
                        ran(&format!(" hook list -z {event}")),
                        "{version}: git was not asked about {event}: {second:#?}"
                    );
                }
                assert_eq!(
                    ran_in(&marks, &dir),
                    Vec::<String>::new(),
                    "{version}: a hook ran on the branch's files"
                );
                // An ordinary checkout runs them in its worktree.
                let other = create_worktree(&repo, &wts, "agent/z", &commit)
                    .await
                    .unwrap();
                assert_eq!(ran_in(&marks, &other), hooks, "{version}");
            })
            .await;
        },
    )
    .await;
}

#[test]
fn a_git_version_is_read_in_every_form() {
    for (text, want) in [
        ("git version 2.56.1", Some((2, 56, 1))),
        ("git version 2.54.0 (Apple Git-157)", Some((2, 54, 0))),
        ("git version 2.50.1 (Apple Git-155)\n", Some((2, 50, 1))),
        ("git version 2.45.1.windows.1", Some((2, 45, 1))),
        ("git version 2.36", Some((2, 36, 0))),
        ("git version 3.0.0-rc1", Some((3, 0, 0))),
        ("git version x.y", None),
        ("version 2.56.1", None),
        ("", None),
    ] {
        assert_eq!(parse_version(text), want, "{text:?}");
    }
    assert!(Some((2, 54, 0)) >= Some(HOOKS_FROM_CONFIGURATION));
    assert!(Some((2, 53, 9)) < Some(HOOKS_FROM_CONFIGURATION));
}

#[test]
fn a_hook_name_goes_into_an_argument_only_by_the_rule() {
    for name in ["plain", "my.dotted", "pre_commit-2", "A1", &"a".repeat(128)] {
        assert!(is_hook_name(name), "{name}");
    }
    for name in [
        "",
        "bad name",
        "a=b",
        "a\nb",
        "a\"b",
        "ünï",
        "a;b",
        "a/b",
        &"a".repeat(129),
    ] {
        assert!(!is_hook_name(name), "{name:?}");
    }
}

/// A git program whose `rev-parse` echoes any `--path-format` flag as an old
/// git does, then prints `answer`.
fn echoing_git(tmp: &Path, answer: &str) -> PathBuf {
    let path = tmp.join("echoing-git");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
             for arg in \"$@\"; do case \"$arg\" in --path-format=*) echo \"$arg\";; esac; done\n\
             printf '{answer}'\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn the_common_dir_is_one_existing_folder_and_a_relative_answer_is_joined() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    let same = |got: PathBuf| {
        assert_eq!(
            std::fs::canonicalize(got).unwrap(),
            std::fs::canonicalize(dir.join(".git")).unwrap()
        );
    };
    same(common_dir(&dir).await.unwrap());

    // An old git echoes the flag it does not know and answers `.git`.
    let program = echoing_git(tmp.path(), ".git\\n");
    same(with_git_program(program, common_dir(&dir)).await.unwrap());

    // More than one line, or a folder that is not there, is an error.
    for answer in [
        ".git\\nextra\\n",
        "missing\\n",
        "\\n",
        // What a git older than 2.5 echoes for the option it does not know.
        "--git-common-dir\\n",
    ] {
        let program = echoing_git(tmp.path(), answer);
        let got = with_git_program(program, common_dir(&dir)).await;
        assert!(got.is_err(), "{answer:?}: {got:?}");
    }
}

#[tokio::test]
async fn the_common_dir_of_a_linked_worktree_is_the_main_repository_s() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    let linked = tmp.path().join("w");
    g(
        &dir,
        &["worktree", "add", "-b", "w", &linked.to_string_lossy()],
    );
    let got = common_dir(&linked).await.unwrap();
    assert_eq!(
        std::fs::canonicalize(got).unwrap(),
        std::fs::canonicalize(dir.join(".git")).unwrap()
    );
}

#[tokio::test]
async fn the_commit_identity_is_the_repository_s_first() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    g(&dir, &["config", "user.name", "Octo Repo"]);
    let (name, _email) = commit_identity(&dir).await.unwrap();
    assert_eq!(name.as_deref(), Some("Octo Repo"));
    // Not a repository (any more): an error, as `origin_url` gives one.
    let outside = tmp.path().join("not-a-repository");
    std::fs::create_dir_all(&outside).unwrap();
    assert!(commit_identity(&outside).await.is_err());
}

/// git for a fixture with neither the system's nor the user's configuration.
fn plain_git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Flow Tester",
            "-c",
            "user.email=flows@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {} failed",
        args.first().copied().unwrap_or_default()
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository `repo` with one file, and a copy of it at `copy` on its new branch
/// `intent/x`, as the daemon records it.
fn repo_with_copy(tmp: &Path) -> (PathBuf, PathBuf, CopyRecord) {
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    plain_git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    plain_git(&repo, &["add", "a.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "first"]);
    let copy = tmp.join("unit").join("copy");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "intent/x",
            copy.to_str().unwrap(),
        ],
    );
    let record = CopyRecord {
        repository: Some(repo.clone()),
        entry: Some("copy".into()),
        work_tree: copy.clone(),
    };
    (repo, copy, record)
}

fn listed(repo: &Path) -> (String, String) {
    (
        plain_git(repo, &["worktree", "list", "--porcelain"]),
        plain_git(
            repo,
            &["branch", "--list", "--format=%(refname:short)", "intent/x"],
        ),
    )
}

#[tokio::test]
async fn a_clean_worktree_is_removed_and_its_branch_kept() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::Removed
    );
    assert!(!copy.exists());
    let (worktrees, branch) = listed(&repo);
    assert!(!worktrees.contains("copy"), "the copy is still a worktree");
    assert_eq!(branch, "intent/x");
    assert!(tmp.path().join("unit").is_dir());
}

#[tokio::test]
async fn a_worktree_with_an_untracked_file_is_not_clean() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    std::fs::write(copy.join("new.txt"), "new\n").unwrap();
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::NotClean
    );
    assert!(copy.join("new.txt").is_file());
    let (worktrees, branch) = listed(&repo);
    assert!(
        worktrees.contains("copy"),
        "the copy is no longer a worktree"
    );
    assert_eq!(branch, "intent/x");
}

#[tokio::test]
async fn a_worktree_with_a_staged_change_is_not_clean() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    std::fs::write(copy.join("a.txt"), "changed\n").unwrap();
    plain_git(&copy, &["add", "a.txt"]);
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::NotClean
    );
    let (worktrees, branch) = listed(&repo);
    assert!(
        worktrees.contains("copy"),
        "the copy is no longer a worktree"
    );
    assert_eq!(branch, "intent/x");
}

#[tokio::test]
async fn a_worktree_whose_folder_is_gone_is_gone() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    std::fs::remove_dir_all(&copy).unwrap();
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::Gone
    );
    let (worktrees, branch) = listed(&repo);
    assert!(
        worktrees.contains("copy"),
        "the copy is no longer a worktree"
    );
    assert_eq!(branch, "intent/x");
}

/// The names of the marks in `marks`.
fn marks_in(marks: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(marks)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn clear(marks: &Path) {
    for name in marks_in(marks) {
        std::fs::remove_file(marks.join(name)).unwrap();
    }
}

/// An executable script at `path`.
pub(super) fn script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

/// Moves `file`'s time to now, so git must read it again to know it is unchanged.
fn make_racy(file: &Path) {
    let text = std::fs::read(file).unwrap();
    std::fs::write(file, text).unwrap();
}

#[tokio::test]
async fn removing_a_clean_worktree_runs_no_hook_and_no_filter() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    plain_git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitattributes"), "* filter=planted\n").unwrap();
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    plain_git(&repo, &["add", ".gitattributes", "a.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "first"]);
    let filter = tmp.path().join("clean-filter");
    script(
        &filter,
        &format!("echo x >> '{}'\ncat", marks.join("filter").display()),
    );
    plain_git(
        &repo,
        &["config", "filter.planted.clean", filter.to_str().unwrap()],
    );
    for hook in ["post-checkout", "reference-transaction"] {
        script(
            &repo.join(".git/hooks").join(hook),
            &format!("echo x >> '{}'", marks.join(hook).display()),
        );
    }
    // The positive control: the test's own git runs every plant.
    let copy = tmp.path().join("unit").join("copy");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "intent/x",
            copy.to_str().unwrap(),
        ],
    );
    make_racy(&copy.join("a.txt"));
    plain_git(&copy, &["status", "--porcelain"]);
    assert_eq!(
        marks_in(&marks),
        ["filter", "post-checkout", "reference-transaction"]
    );
    clear(&marks);
    make_racy(&copy.join("a.txt"));
    let record = CopyRecord {
        repository: Some(repo.clone()),
        entry: Some("copy".into()),
        work_tree: copy.clone(),
    };
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::Removed
    );
    assert_eq!(marks_in(&marks), Vec::<String>::new());
    assert!(!copy.exists());
}

#[tokio::test]
async fn a_planted_info_attributes_keeps_the_copy_unchecked() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    std::fs::write(repo.join(".git/info/attributes"), "* filter=planted2\n").unwrap();
    let filter = tmp.path().join("clean-filter");
    script(
        &filter,
        &format!("echo x >> '{}'\ncat", marks.join("filter").display()),
    );
    plain_git(
        &repo,
        &["config", "filter.planted2.clean", filter.to_str().unwrap()],
    );
    // The positive control: the test's own git runs the filter on an add.
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    plain_git(&repo, &["add", "b.txt"]);
    assert_eq!(marks_in(&marks), ["filter"]);
    clear(&marks);
    make_racy(&copy.join("a.txt"));
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::NotChecked
    );
    assert!(copy.join("a.txt").is_file());
    assert_eq!(marks_in(&marks), Vec::<String>::new());
}

#[tokio::test]
async fn a_copy_the_guard_refuses_is_not_checked() {
    for case in ["worktree config", "another entry"] {
        let tmp = TempDir::new().unwrap();
        let (repo, copy, record) = repo_with_copy(tmp.path());
        match case {
            "worktree config" => {
                plain_git(&repo, &["config", "extensions.worktreeConfig", "true"]);
            }
            _ => {
                let other = tmp.path().join("other");
                plain_git(
                    &repo,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "-b",
                        "intent/y",
                        other.to_str().unwrap(),
                    ],
                );
                let named = std::fs::read_to_string(other.join(".git")).unwrap();
                std::fs::write(copy.join(".git"), named).unwrap();
            }
        }
        assert_eq!(
            remove_worktree_if_clean(&record).await.unwrap(),
            CleanRemoval::NotChecked,
            "{case}"
        );
        assert!(copy.join("a.txt").is_file(), "{case}");
    }
}

#[tokio::test]
async fn a_copy_with_a_nested_repository_is_kept_and_runs_nothing_of_it() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    // A repository nested in the copy, committed as a gitlink, whose own
    // configuration and `info/attributes` choose a clean filter.
    let nested = copy.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    plain_git(&nested, &["init", "-q", "-b", "main"]);
    std::fs::write(nested.join("b.txt"), "b\n").unwrap();
    plain_git(&nested, &["add", "b.txt"]);
    plain_git(&nested, &["commit", "-q", "-m", "nested"]);
    plain_git(&copy, &["add", "nested"]);
    plain_git(&copy, &["commit", "-q", "-m", "a nested repository"]);
    let filter = tmp.path().join("clean-filter");
    script(
        &filter,
        &format!("echo x >> '{}'\ncat", marks.join("filter").display()),
    );
    plain_git(
        &nested,
        &["config", "filter.nested.clean", filter.to_str().unwrap()],
    );
    let info = nested.join(".git").join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), "* filter=nested\n").unwrap();
    // The positive control: the test's own status looks into it and runs it.
    make_racy(&nested.join("b.txt"));
    plain_git(
        &copy,
        &["status", "--porcelain", "--ignore-submodules=none"],
    );
    assert_eq!(marks_in(&marks), ["filter"]);
    clear(&marks);
    make_racy(&nested.join("b.txt"));
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::NotChecked
    );
    assert!(nested.join("b.txt").is_file());
    assert_eq!(marks_in(&marks), Vec::<String>::new());
    let (worktrees, _) = listed(&repo);
    assert!(
        worktrees.contains("copy"),
        "the copy is no longer a worktree"
    );
}

#[tokio::test]
async fn a_rewritten_entry_keeps_the_copy_and_runs_nothing() {
    for case in ["commondir", "commondir link", "gitdir"] {
        let tmp = TempDir::new().unwrap();
        let marks = tmp.path().join("marks");
        std::fs::create_dir(&marks).unwrap();
        let (repo, copy, record) = repo_with_copy(tmp.path());
        let entry = repo.join(".git").join("worktrees").join("copy");
        // A copy of the repository's git folder whose configuration and
        // `info/attributes` choose a clean filter for every file.
        let planted = tmp.path().join("planted");
        let copied = std::process::Command::new("cp")
            .args([
                "-R",
                repo.join(".git").to_str().unwrap(),
                planted.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(copied.success());
        let filter = tmp.path().join("clean-filter");
        script(
            &filter,
            &format!("echo x >> '{}'\ncat", marks.join("filter").display()),
        );
        let planted_config = planted.join("config");
        plain_git(
            tmp.path(),
            &[
                "config",
                "--file",
                planted_config.to_str().unwrap(),
                "filter.planted.clean",
                filter.to_str().unwrap(),
            ],
        );
        std::fs::create_dir_all(planted.join("info")).unwrap();
        std::fs::write(
            planted.join("info").join("attributes"),
            "* filter=planted\n",
        )
        .unwrap();
        match case {
            "commondir" => {
                std::fs::write(entry.join("commondir"), format!("{}\n", planted.display()))
                    .unwrap();
            }
            "commondir link" => {
                std::fs::remove_file(entry.join("commondir")).unwrap();
                let target = tmp.path().join("commondir-target");
                std::fs::write(&target, format!("{}\n", planted.display())).unwrap();
                std::os::unix::fs::symlink(&target, entry.join("commondir")).unwrap();
            }
            _ => {
                let other = tmp.path().join("other");
                std::fs::create_dir_all(&other).unwrap();
                std::fs::write(
                    entry.join("gitdir"),
                    format!("{}\n", other.join(".git").display()),
                )
                .unwrap();
            }
        }
        // The positive control: the test's own status in the copy, through
        // the entry, runs the planted filter (once the entry leads there).
        if case != "gitdir" {
            make_racy(&copy.join("a.txt"));
            plain_git(&copy, &["status", "--porcelain"]);
            assert_eq!(marks_in(&marks), ["filter"], "{case}");
            clear(&marks);
        }
        make_racy(&copy.join("a.txt"));
        assert_eq!(
            remove_worktree_if_clean(&record).await.unwrap(),
            CleanRemoval::NotChecked,
            "{case}"
        );
        assert!(copy.join("a.txt").is_file(), "{case}");
        assert_eq!(marks_in(&marks), Vec::<String>::new(), "{case}");
    }
}

#[tokio::test]
async fn the_clean_removal_is_forced_pinned_and_fetches_nothing() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, _) = repo_with_copy(tmp.path());
    plain_git(&repo, &["config", "hook.marker.event", "post-index-change"]);
    plain_git(&repo, &["config", "hook.marker.command", "true"]);
    let hooks = HooksOff::read_strictly(&repo).await.unwrap();
    let folders = GitFolders {
        git_dir: repo.join(".git/worktrees/copy"),
        common_dir: repo.join(".git"),
        work_tree: copy.clone(),
    };
    let attr_source = "--attr-source=4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    let cmd = super::agent_folder::remove_command(&repo, &hooks, attr_source, &folders);
    let args: Vec<String> = cmd
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let place = copy.to_string_lossy().into_owned();
    let tail = ["worktree", "remove", "--force", "--", place.as_str()];
    assert!(
        args.ends_with(&tail.map(str::to_owned)),
        "the removal does not end with its forced remove of the copy"
    );
    for wanted in [
        attr_source,
        "core.attributesFile=/dev/null",
        "core.hooksPath=/dev/null",
        "hook.marker.enabled=false",
        "hook.post-index-change.enabled=false",
    ] {
        assert!(args.iter().any(|a| a == wanted), "{wanted} is missing");
    }
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    let val = |name: &str| envs.get(std::ffi::OsStr::new(name)).copied().flatten();
    let os = std::ffi::OsStr::new;
    let common = repo.join(".git");
    assert_eq!(val("GIT_COMMON_DIR"), Some(common.as_os_str()));
    assert_eq!(val("GIT_NO_LAZY_FETCH"), Some(os("1")));
    // Set, and empty: no transport is allowed.
    assert_eq!(val("GIT_ALLOW_PROTOCOL"), Some(os("")));
    assert_eq!(val("GIT_ATTR_NOSYSTEM"), Some(os("1")));
    assert_eq!(val("GIT_OPTIONAL_LOCKS"), Some(os("0")));
}

#[tokio::test]
async fn a_configured_hook_that_cannot_be_switched_off_keeps_the_copy() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    let note = format!("echo x >> '{}'", marks.join("hook").display());
    for event in ["post-index-change", "reference-transaction"] {
        let key = format!("hook.marker {event}");
        plain_git(&repo, &["config", &format!("{key}.event"), event]);
        plain_git(&repo, &["config", &format!("{key}.command"), &note]);
    }
    // The positive control, where git runs hooks from its configuration:
    // the test's own status writes the index again and runs it.
    make_racy(&copy.join("a.txt"));
    plain_git(&copy, &["status", "--porcelain"]);
    let fired = !marks_in(&marks).is_empty();
    clear(&marks);
    make_racy(&copy.join("a.txt"));
    assert_eq!(
        remove_worktree_if_clean(&record).await.unwrap(),
        CleanRemoval::NotChecked
    );
    assert!(copy.join("a.txt").is_file());
    assert_eq!(
        marks_in(&marks),
        Vec::<String>::new(),
        "a configured hook ran (the test's own git ran it: {fired})"
    );
}

#[tokio::test]
async fn removing_a_clean_worktree_runs_no_hook_of_the_configuration() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    let note = format!("echo x >> '{}'", marks.join("hook").display());
    for event in [
        "post-index-change",
        "reference-transaction",
        "post-checkout",
    ] {
        let name = format!("marker-{event}");
        plain_git(&repo, &["config", &format!("hook.{name}.event"), event]);
        plain_git(&repo, &["config", &format!("hook.{name}.command"), &note]);
    }
    // The positive control: the test's own git runs the configured hook
    // when its status writes the index again (git that runs hooks from its
    // configuration).
    make_racy(&copy.join("a.txt"));
    plain_git(&copy, &["status", "--porcelain"]);
    let fired = !marks_in(&marks).is_empty();
    clear(&marks);
    make_racy(&copy.join("a.txt"));
    let answer = remove_worktree_if_clean(&record).await.unwrap();
    assert!(
        matches!(answer, CleanRemoval::Removed | CleanRemoval::NotChecked),
        "{answer:?}"
    );
    assert_eq!(
        marks_in(&marks),
        Vec::<String>::new(),
        "a configured hook ran (the test's own git ran it: {fired})"
    );
}

/// A repository `repo` with one commit on `main`, pushed to a bare
/// `origin` and fetched, then the run's branch `intent/x` with a commit of
/// its own: its tip.
fn repo_with_origin_and_run_branch(tmp: &Path) -> (PathBuf, String) {
    let origin = tmp.join("origin.git");
    plain_git(
        tmp,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    plain_git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    plain_git(&repo, &["add", "a.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "first"]);
    plain_git(
        &repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    plain_git(&repo, &["push", "-q", "origin", "main"]);
    plain_git(&repo, &["fetch", "-q", "origin"]);
    plain_git(&repo, &["switch", "-q", "-c", "intent/x"]);
    std::fs::write(repo.join("run.txt"), "run\n").unwrap();
    plain_git(&repo, &["add", "run.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "the run's work"]);
    let tip = plain_git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    (repo, tip)
}

#[tokio::test]
async fn a_tip_of_its_own_work_shares_nothing_with_other_branches() {
    let tmp = TempDir::new().unwrap();
    let (repo, tip) = repo_with_origin_and_run_branch(tmp.path());
    plain_git(&repo, &["branch", "other", "main"]);
    assert!(!not_own(&repo, &tip, None, &["intent/x"]).await.unwrap());
}

#[tokio::test]
async fn a_tip_holding_another_branch_s_unpushed_commit_shares_it() {
    let tmp = TempDir::new().unwrap();
    let (repo, _) = repo_with_origin_and_run_branch(tmp.path());
    plain_git(&repo, &["switch", "-q", "-c", "side", "main"]);
    std::fs::write(repo.join("side.txt"), "side\n").unwrap();
    plain_git(&repo, &["add", "side.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "side"]);
    // The merge is the run's, made in its own copy as a run makes it.
    let copy = tmp.path().join("run-copy");
    plain_git(
        &repo,
        &["worktree", "add", "-q", copy.to_str().unwrap(), "intent/x"],
    );
    plain_git(&copy, &["merge", "-q", "--no-edit", "side"]);
    let tip = plain_git(&copy, &["rev-parse", "HEAD"]).trim().to_owned();
    assert!(not_own(&repo, &tip, None, &["intent/x"]).await.unwrap());
    // Once `side` is on `origin`, nothing unpushed is shared.
    plain_git(&repo, &["push", "-q", "origin", "side"]);
    assert!(!not_own(&repo, &tip, None, &["intent/x"]).await.unwrap());
}

#[tokio::test]
async fn the_other_branches_check_refuses_what_it_cannot_say_safely() {
    let tmp = TempDir::new().unwrap();
    let (repo, tip) = repo_with_origin_and_run_branch(tmp.path());
    for own in ["", "-x", "intent/*", "intent/[x]", "intent/x?"] {
        assert!(
            matches!(
                not_own(&repo, &tip, None, &[own]).await,
                Err(GitError::UnsafeArgument)
            ),
            "{own}"
        );
    }
    for copy in ["", "..", "a/b", "/abs"] {
        assert!(
            matches!(
                unpublished_not_own(&repo, &tip, None, &["intent/x"], &[(copy, tmp.path())]).await,
                Err(GitError::UnsafeArgument)
            ),
            "{copy}"
        );
    }
    assert!(matches!(
        not_own(&repo, "HEAD", None, &["intent/x"]).await,
        Err(GitError::UnsafeArgument)
    ));
}

#[tokio::test]
async fn a_gitlink_in_the_copy_s_index_is_found() {
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record) = repo_with_copy(tmp.path());
    assert!(!has_gitlinks(&record).await.unwrap());
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{},nested", head.trim());
    plain_git(&copy, &["update-index", "--add", "--cacheinfo", &entry]);
    assert!(has_gitlinks(&record).await.unwrap());
    // A copy the guard will not read is taken as holding one.
    let unguarded = CopyRecord {
        entry: Some("not-its-entry".into()),
        ..record
    };
    assert!(has_gitlinks(&unguarded).await.unwrap());
}

/// [`repo_with_copy`] whose repository has an identity, and a branch `step` from `main`
/// with one commit adding `file` holding `text`: the repository, the copy, its record and
/// the step's tip.
fn merge_world(tmp: &Path, file: &str, text: &str) -> (PathBuf, PathBuf, CopyRecord, String) {
    let (repo, copy, record) = repo_with_copy(tmp);
    plain_git(&repo, &["config", "user.name", "Flow Tester"]);
    plain_git(&repo, &["config", "user.email", "flows@example.invalid"]);
    let tip = commit_on(&repo, "step", "main", file, text);
    (repo, copy, record, tip)
}

/// A commit on `branch` (made from `from` when new) adding `file` holding `text`, made in
/// a scratch worktree so no checkout of the repository moves: its id.
fn commit_on(repo: &Path, branch: &str, from: &str, file: &str, text: &str) -> String {
    let place = repo
        .parent()
        .unwrap()
        .join(format!("wt-{}", branch.replace('/', "-")));
    let exists = !plain_git(repo, &["branch", "--list", branch]).is_empty();
    if place.exists() {
    } else if exists {
        plain_git(
            repo,
            &["worktree", "add", "-q", place.to_str().unwrap(), branch],
        );
    } else {
        plain_git(
            repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                place.to_str().unwrap(),
                from,
            ],
        );
    }
    std::fs::write(place.join(file), text).unwrap();
    plain_git(&place, &["add", "--", file]);
    plain_git(&place, &["commit", "-q", "-m", file]);
    plain_git(&place, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn a_merge_makes_one_merge_commit_with_its_message() {
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    let before = plain_git(&copy, &["rev-parse", "HEAD"]);
    let merged = merge_into_copy(&record, &tip, "flow demo: merge step a")
        .await
        .unwrap();
    let MergeOutcome::Merged { commit } = merged else {
        panic!("not merged: {merged:?}");
    };
    assert_eq!(commit, plain_git(&copy, &["rev-parse", "HEAD"]));
    assert_eq!(
        plain_git(&copy, &["log", "-1", "--format=%s"]),
        "flow demo: merge step a"
    );
    let parents = plain_git(&copy, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(
        parents.split_whitespace().collect::<Vec<_>>(),
        [commit.as_str(), before.as_str(), tip.as_str()]
    );
    assert!(copy.join("a.txt").is_file() && copy.join("b.txt").is_file());
    assert_eq!(
        merge_into_copy(&record, &tip, "flow demo: merge step a")
            .await
            .unwrap(),
        MergeOutcome::AlreadyIn
    );
}

#[tokio::test]
async fn every_guarded_command_names_the_text_merge() {
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record) = repo_with_copy(tmp.path());
    let unguarded = args_of(&guarded_command(&copy, None, &["status"]));
    let content = ContentGit::Guarded(record);
    let guard = content.guard(&copy, &copy).await.unwrap().unwrap();
    let guarded = args_of(&guarded_command(&copy, Some(&guard), &["status"]));
    for args in [unguarded, guarded] {
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-c" && w[1] == "merge.default=text"),
            "{args:?}"
        );
    }
}

#[tokio::test]
async fn the_merge_tree_holds_only_the_merge_attribute() {
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record) = repo_with_copy(tmp.path());
    let content = ContentGit::Guarded(record.clone());
    let guard = content.guard(&copy, &copy).await.unwrap().unwrap();
    let tree = merge_tree(&record, &guard).await.unwrap().unwrap();
    let listed = plain_git(&copy, &["ls-tree", &tree]);
    let entries: Vec<&str> = listed.lines().collect();
    assert_eq!(entries.len(), 1, "{listed}");
    let (mode_kind_id, name) = entries[0].split_once('\t').unwrap();
    assert_eq!(name, ".gitattributes");
    let parts: Vec<&str> = mode_kind_id.split(' ').collect();
    assert_eq!((parts[0], parts[1]), ("100644", "blob"));
    let content = std::process::Command::new("git")
        .args(["cat-file", "blob", parts[2]])
        .current_dir(&copy)
        .output()
        .unwrap()
        .stdout;
    assert_eq!(content, b"* merge\n");
}

/// The marks the plants of `marks` wrote, then cleared.
fn taken(marks: &Path) -> Vec<String> {
    let found = marks_in(marks);
    clear(marks);
    found
}

/// The merge's hooks planted in `repo`, each writing its mark in `marks`: in its
/// hooks folder, and the same events as hooks its configuration names. The folder.
fn plant_merge_hooks(tmp: &Path, repo: &Path, marks: &Path) -> PathBuf {
    let mark = |name: &str| format!("touch '{}'", marks.join(name).display());
    let hooks = repo.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in [
        "pre-merge-commit",
        "commit-msg",
        "post-merge",
        "reference-transaction",
    ] {
        script(&hooks.join(hook), &mark(hook));
        let configured = tmp.join(format!("configured-{hook}"));
        script(&configured, &mark(&format!("configured-{hook}")));
        plain_git(
            repo,
            &["config", &format!("hook.planted-{hook}.event"), hook],
        );
        plain_git(
            repo,
            &[
                "config",
                &format!("hook.planted-{hook}.command"),
                configured.to_str().unwrap(),
            ],
        );
    }
    hooks
}

#[tokio::test]
async fn a_merge_runs_no_hook_no_filter_and_no_merge_driver() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    plain_git(&repo, &["config", "user.name", "Flow Tester"]);
    plain_git(&repo, &["config", "user.email", "flows@example.invalid"]);
    let mark = |name: &str| format!("touch '{}'", marks.join(name).display());
    let hooks = plant_merge_hooks(tmp.path(), &repo, &marks);
    let filter = tmp.path().join("filter");
    script(&filter, &format!("{}\ncat", mark("filter")));
    let driver = tmp.path().join("driver");
    script(&driver, &format!("{}\nexit 0", mark("driver")));
    plain_git(
        &repo,
        &["config", "filter.planted.clean", filter.to_str().unwrap()],
    );
    plain_git(
        &repo,
        &["config", "filter.planted.smudge", filter.to_str().unwrap()],
    );
    let driver_line = format!("{} %O %A %B", driver.display());
    plain_git(&repo, &["config", "merge.planted.driver", &driver_line]);
    // Both sides change one file, on different lines, under attributes that choose
    // the plants: git's own merge takes both, so a merge commit is made.
    let attributes = "* filter=planted merge=planted\n";
    commit_on(&repo, "base-attrs", "main", ".gitattributes", attributes);
    let lines = "one\ntwo\nthree\nfour\nfive\n";
    commit_on(&repo, "base-attrs", "main", "a.txt", lines);
    plain_git(&copy, &["merge", "-q", "--ff-only", "base-attrs"]);
    std::fs::write(copy.join("a.txt"), lines.replace("one", "ONE")).unwrap();
    plain_git(&copy, &["commit", "-q", "-am", "ours"]);
    let theirs = commit_on(
        &repo,
        "base-attrs",
        "main",
        "a.txt",
        &lines.replace("five", "FIVE"),
    );
    clear(&marks);
    // The positive control: the same merge by the test's own git in a scratch clone.
    let clone = tmp.path().join("clone");
    plain_git(
        tmp.path(),
        &[
            "clone",
            "-q",
            repo.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    for key in ["filter.planted.clean", "filter.planted.smudge"] {
        plain_git(&clone, &["config", key, filter.to_str().unwrap()]);
    }
    plain_git(&clone, &["config", "merge.planted.driver", &driver_line]);
    plain_git(
        &clone,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    plain_git(&clone, &["fetch", "-q", "origin", "intent/x:intent/x"]);
    plain_git(&clone, &["switch", "-q", "intent/x"]);
    plain_git(&clone, &["merge", "--no-edit", "-q", &theirs]);
    let fired = taken(&marks);
    for plant in [
        "driver",
        "filter",
        "pre-merge-commit",
        "commit-msg",
        "post-merge",
        "reference-transaction",
    ] {
        assert!(
            fired.contains(&plant.to_owned()),
            "{plant} did not fire: {fired:?}"
        );
    }
    let merged = merge_into_copy(&record, &theirs, "flow demo: merge step a")
        .await
        .unwrap();
    assert!(matches!(merged, MergeOutcome::Merged { .. }), "{merged:?}");
    assert_eq!(taken(&marks), Vec::<String>::new());
    let text = std::fs::read_to_string(copy.join("a.txt")).unwrap();
    assert_eq!(
        text, "ONE\ntwo\nthree\nfour\nFIVE\n",
        "git's own merge took both"
    );
}

#[tokio::test]
async fn a_merge_driver_in_the_repository_s_config_never_runs() {
    for plant in ["default", "text", "both"] {
        let tmp = TempDir::new().unwrap();
        let marks = tmp.path().join("marks");
        std::fs::create_dir(&marks).unwrap();
        let (repo, copy, record) = repo_with_copy(tmp.path());
        plain_git(&repo, &["config", "user.name", "Flow Tester"]);
        plain_git(&repo, &["config", "user.email", "flows@example.invalid"]);
        let driver = tmp.path().join("driver");
        script(
            &driver,
            &format!("touch '{}'\nexit 0", marks.join("driver").display()),
        );
        let line = format!("{} %O %A %B", driver.display());
        if plant != "text" {
            plain_git(&repo, &["config", "merge.default", "planted"]);
            plain_git(&repo, &["config", "merge.planted.driver", &line]);
        }
        if plant != "default" {
            plain_git(&repo, &["config", "merge.text.driver", &line]);
        }
        std::fs::write(copy.join("a.txt"), "ours\n").unwrap();
        plain_git(&copy, &["commit", "-q", "-am", "ours"]);
        let theirs = commit_on(&repo, "step", "main", "a.txt", "theirs\n");
        // The positive control: the test's own git, hooks off alone, runs the plant. A
        // `merge.text.driver` is looked up only under a default named `text`, which the
        // guarded commands give, so its control is given that knob too.
        let control = tmp.path().join("control");
        plain_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                control.to_str().unwrap(),
                "intent/x",
            ],
        );
        let knob: &[&str] = if plant == "text" {
            &["-c", "merge.default=text"]
        } else {
            &[]
        };
        let ran = std::process::Command::new("git")
            .args(knob)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "merge",
                "--no-edit",
                "-q",
                &theirs,
            ])
            .current_dir(&control)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap();
        assert!(ran.success(), "{plant}: the control's merge failed");
        assert_eq!(taken(&marks), ["driver"], "{plant}: the plant did not fire");
        let head = plain_git(&copy, &["rev-parse", "HEAD"]);
        assert_eq!(
            merge_into_copy(&record, &theirs, "flow demo: merge step a")
                .await
                .unwrap(),
            MergeOutcome::Conflict,
            "{plant}"
        );
        assert_eq!(taken(&marks), Vec::<String>::new(), "{plant}");
        assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
        assert_eq!(plain_git(&copy, &["status", "--porcelain"]), "");
    }
}

#[tokio::test]
async fn a_planted_info_attributes_refuses_the_merge() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    let info = repo.join(".git").join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), "* merge=planted\n").unwrap();
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::NotGuarded
    );
    assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
    // The positive control: the test's own git reads the planted file.
    let checked = plain_git(&copy, &["check-attr", "merge", "--", "b.txt"]);
    assert!(checked.ends_with("planted"), "{checked}");
}

#[tokio::test]
async fn a_hook_name_that_cannot_be_switched_off_refuses_the_merge() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    plain_git(&repo, &["config", "hook.has space.event", "post-merge"]);
    plain_git(&repo, &["config", "hook.has space.command", "true"]);
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::NotGuarded
    );
    assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
}

/// The events a merge, or its abort, may fire a hook on, planted through an include.
const INCLUDED_EVENTS: [&str; 6] = [
    "pre-merge-commit",
    "commit-msg",
    "post-merge",
    "reference-transaction",
    "post-index-change",
    "post-checkout",
];

/// Hooks for [`INCLUDED_EVENTS`], each writing its mark in `marks`, in a file of their own
/// that `repo`'s configuration includes only where `how` applies: on a run's branch
/// (`onbranch`), in a linked worktree's git folder (`gitdir`), or through a plain include of
/// a file that holds the conditional one (`nested`).
fn plant_included_hooks(tmp: &Path, repo: &Path, marks: &Path, how: &str) {
    let mut hooks = String::new();
    for event in INCLUDED_EVENTS {
        hooks += &format!(
            "[hook \"included-{event}\"]\n\tevent = {event}\n\tcommand = \"touch '{}'\"\n",
            marks.join(event).display()
        );
    }
    let file = tmp.join(format!("{how}-hooks.inc"));
    std::fs::write(&file, hooks).unwrap();
    let path = file.to_str().unwrap();
    match how {
        "onbranch" => plain_git(repo, &["config", "includeIf.onbranch:intent/**.path", path]),
        "gitdir" => plain_git(
            repo,
            &["config", "includeIf.gitdir:**/worktrees/**.path", path],
        ),
        _ => {
            let nested = tmp.join("nested.inc");
            std::fs::write(
                &nested,
                format!("[includeIf \"onbranch:intent/**\"]\n\tpath = {path}\n"),
            )
            .unwrap();
            plain_git(repo, &["config", "include.path", nested.to_str().unwrap()])
        }
    };
}

/// `program` run in `dir` with the configuration of the system and the person left out and
/// the hooks folder off, so only hooks defined in the repository's configuration can run.
fn control_git(program: &Path, dir: &Path, args: &[&str]) -> std::process::ExitStatus {
    std::process::Command::new(program)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
        .status
}

#[tokio::test]
async fn a_hook_in_a_conditional_include_never_runs_and_refuses_the_merge() {
    on_each_git(
        "a_hook_in_a_conditional_include_never_runs_and_refuses_the_merge",
        |program, version| async move {
            for how in ["onbranch", "gitdir", "nested"] {
                let tmp = TempDir::new().unwrap();
                let marks = tmp.path().join("marks");
                std::fs::create_dir(&marks).unwrap();
                let (repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
                // A conflict to come: the copy and another step change the same line.
                let theirs = commit_on(&repo, "other", "main", "a.txt", "theirs\n");
                let control = tmp.path().join("control");
                plain_git(
                    &repo,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "-b",
                        "intent/control",
                        control.to_str().unwrap(),
                        "intent/x",
                    ],
                );
                plant_included_hooks(tmp.path(), &repo, &marks, how);

                // The positive control: where the condition holds (a run's branch in a
                // linked worktree), the test's git runs the hooks; at the repository's own
                // folder, its configuration names none.
                let listed = control_git(&program, &repo, &["config", "--get-regexp", "^hook\\."]);
                assert_eq!(
                    listed.code(),
                    Some(1),
                    "{version} {how}: a hook at the root"
                );
                let merged = control_git(&program, &control, &["merge", "--no-edit", "-q", &tip]);
                assert!(
                    merged.success(),
                    "{version} {how}: the control's merge failed"
                );
                let fired = taken(&marks);
                if runs_hooks_from_configuration(&version) {
                    assert!(
                        fired.contains(&"post-merge".to_owned()),
                        "{version} {how}: the plant did not fire: {fired:?}"
                    );
                } else {
                    println!("{version} runs no hook defined in configuration");
                }

                // The guarded merge refuses, and runs nothing.
                let head = plain_git(&copy, &["rev-parse", "HEAD"]);
                let merged = merge_into_copy(&record, &tip, "m").await.unwrap();
                assert_eq!(taken(&marks), Vec::<String>::new(), "{version} {how}");
                assert_eq!(merged, MergeOutcome::NotGuarded, "{version} {how}");
                assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);

                // A conflict left in the copy: its abort refuses too, the copy kept.
                std::fs::write(copy.join("a.txt"), "ours\n").unwrap();
                control_git(&program, &copy, &["commit", "-q", "-am", "ours"]);
                let ours = plain_git(&copy, &["rev-parse", "HEAD"]);
                let conflicted =
                    control_git(&program, &copy, &["merge", "--no-edit", "-q", &theirs]);
                assert!(!conflicted.success(), "{version} {how}: no conflict");
                let merge_head = repo.join(".git/worktrees/copy/MERGE_HEAD");
                assert!(merge_head.exists(), "{version} {how}");
                clear(&marks);
                let aborted = abort_merge(&record, &ours, &theirs).await.unwrap();
                assert_eq!(taken(&marks), Vec::<String>::new(), "{version} {how}");
                assert!(!aborted, "{version} {how}");
                assert!(merge_head.exists(), "{version} {how}: the abort ran");
            }
        },
    )
    .await;
}

/// `program` run in `dir` with `home` as its `HOME` (so the person's configuration is
/// `home`'s `.gitconfig`), no system configuration and the hooks folder off.
fn home_git(program: &Path, home: &Path, dir: &Path, args: &[&str]) -> std::process::ExitStatus {
    std::process::Command::new(program)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
        .status
}

#[tokio::test]
async fn a_hook_only_the_copy_s_git_sees_is_switched_off_in_the_merge_and_its_abort() {
    on_each_git(
        "a_hook_only_the_copy_s_git_sees_is_switched_off_in_the_merge_and_its_abort",
        |program, version| async move {
            let tmp = TempDir::new().unwrap();
            let marks = tmp.path().join("marks");
            std::fs::create_dir(&marks).unwrap();
            let (repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
            let theirs = commit_on(&repo, "other", "main", "a.txt", "theirs\n");
            let control = tmp.path().join("control");
            plain_git(
                &repo,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "intent/control",
                    control.to_str().unwrap(),
                    "intent/x",
                ],
            );
            // The person's own configuration (not the repository's, which the guard would
            // refuse) includes hooks in every linked worktree's git folder: the copy's git
            // sees them, the repository's folder does not.
            let mut hooks = String::new();
            for event in INCLUDED_EVENTS {
                hooks += &format!(
                    "[hook \"person-{event}\"]\n\tevent = {event}\n\tcommand = \"touch '{}'\"\n",
                    marks.join(event).display()
                );
            }
            let included = tmp.path().join("person-hooks.inc");
            std::fs::write(&included, hooks).unwrap();
            let home = tmp.path().join("home");
            std::fs::create_dir(&home).unwrap();
            std::fs::write(
                home.join(".gitconfig"),
                format!(
                    "[includeIf \"gitdir:**/worktrees/**\"]\n\tpath = {}\n",
                    included.display()
                ),
            )
            .unwrap();
            let with_home = tmp.path().join("git-with-home");
            script(
                &with_home,
                &format!(
                    "HOME='{}' exec '{}' \"$@\"",
                    home.display(),
                    program.display()
                ),
            );
            let listed = |dir: &Path| {
                home_git(
                    &program,
                    &home,
                    dir,
                    &["config", "--get-regexp", "^hook\\."],
                )
            };
            assert!(listed(&copy).success(), "{version}: the copy sees no hook");
            assert_eq!(
                listed(&repo).code(),
                Some(1),
                "{version}: a hook at the root"
            );
            // The positive control: the hooks run in a linked worktree.
            let merged = home_git(
                &program,
                &home,
                &control,
                &["merge", "--no-edit", "-q", &tip],
            );
            assert!(merged.success(), "{version}: the control's merge failed");
            let fired = taken(&marks);
            if runs_hooks_from_configuration(&version) {
                assert!(
                    fired.contains(&"post-merge".to_owned()),
                    "{version}: the plant did not fire: {fired:?}"
                );
            }

            // The guarded merge, by the same git: merged, no hook run.
            let merged =
                with_git_program(with_home.clone(), merge_into_copy(&record, &tip, "m")).await;
            assert_eq!(taken(&marks), Vec::<String>::new(), "{version}");
            assert!(
                matches!(merged, Ok(MergeOutcome::Merged { .. })),
                "{version}: {merged:?}"
            );

            // A conflict left in the copy: aborted, no hook run.
            std::fs::write(copy.join("a.txt"), "ours\n").unwrap();
            plain_git(&copy, &["commit", "-q", "-am", "ours"]);
            let ours = plain_git(&copy, &["rev-parse", "HEAD"]);
            let conflicted = control_git(&program, &copy, &["merge", "--no-edit", "-q", &theirs]);
            assert!(!conflicted.success(), "{version}: no conflict");
            clear(&marks);
            let aborted =
                with_git_program(with_home.clone(), abort_merge(&record, &ours, &theirs)).await;
            assert_eq!(taken(&marks), Vec::<String>::new(), "{version}");
            assert!(aborted.unwrap(), "{version}: not aborted");
        },
    )
    .await;
}

#[tokio::test]
async fn the_hooks_switched_off_by_name_are_read_where_the_copy_s_git_runs() {
    let tmp = TempDir::new().unwrap();
    let marks = tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (repo, copy, _) = repo_with_copy(tmp.path());
    plant_included_hooks(tmp.path(), &repo, &marks, "onbranch");
    let folders = GitFolders {
        git_dir: repo.join(".git/worktrees/copy"),
        common_dir: repo.join(".git"),
        work_tree: copy.clone(),
    };
    let switch = "hook.included-post-merge.enabled=false".to_owned();
    // The control: read at the repository's own folder, the hook is not seen.
    let at_root = HooksOff::read_strictly(&repo).await.unwrap();
    assert!(!args_of(&isolated_command_with(&repo, &at_root, &[])).contains(&switch));
    let in_copy = super::agent_folder::copy_hooks(&folders).await.unwrap();
    assert!(args_of(&isolated_command_with(&repo, &in_copy, &[])).contains(&switch));
}

#[tokio::test]
async fn a_conditional_include_keeps_the_copy_and_runs_none_of_its_hooks() {
    for how in ["onbranch", "gitdir", "nested"] {
        let tmp = TempDir::new().unwrap();
        let marks = tmp.path().join("marks");
        std::fs::create_dir(&marks).unwrap();
        let (repo, copy, record) = repo_with_copy(tmp.path());
        plant_included_hooks(tmp.path(), &repo, &marks, how);
        // The control: the copy's git sees the hooks, the repository's folder does not.
        let seen = |dir: &Path| {
            control_git(
                Path::new("git"),
                dir,
                &["config", "--get-regexp", "^hook\\."],
            )
        };
        assert!(seen(&copy).success(), "{how}");
        assert_eq!(seen(&repo).code(), Some(1), "{how}");
        clear(&marks);
        assert_eq!(
            remove_worktree_if_clean(&record).await.unwrap(),
            CleanRemoval::NotChecked,
            "{how}"
        );
        assert!(copy.join("a.txt").is_file(), "{how}");
        assert_eq!(taken(&marks), Vec::<String>::new(), "{how}");
        assert!(!copy_settled(&record).await.unwrap(), "{how}");
    }
}

#[tokio::test]
async fn a_conflict_is_aborted_and_leaves_the_copy_as_it_was() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record) = repo_with_copy(tmp.path());
    plain_git(&repo, &["config", "user.name", "Flow Tester"]);
    plain_git(&repo, &["config", "user.email", "flows@example.invalid"]);
    std::fs::write(copy.join("a.txt"), "ours\n").unwrap();
    plain_git(&copy, &["commit", "-q", "-am", "ours"]);
    let theirs = commit_on(&repo, "step", "main", "a.txt", "theirs\n");
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    let staged = plain_git(&copy, &["ls-files", "-s"]);
    assert_eq!(
        merge_into_copy(&record, &theirs, "m").await.unwrap(),
        MergeOutcome::Conflict
    );
    assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
    assert_eq!(plain_git(&copy, &["status", "--porcelain"]), "");
    assert!(!repo.join(".git/worktrees/copy/MERGE_HEAD").exists());
    assert_eq!(plain_git(&copy, &["ls-files", "-s"]), staged);
}

#[tokio::test]
async fn an_unfinished_merge_is_reported_and_aborted_only_when_it_is_this_one() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    let other = commit_on(&repo, "other", "main", "c.txt", "c\n");
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    // Another commit's merge left in progress: never aborted.
    plain_git(&copy, &["merge", "-q", "--no-commit", "--no-ff", &other]);
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::Unfinished
    );
    assert!(!abort_merge(&record, &head, &tip).await.unwrap());
    assert!(repo.join(".git/worktrees/copy/MERGE_HEAD").exists());
    plain_git(&copy, &["merge", "--abort"]);
    // This commit's merge left in progress: aborted.
    plain_git(&copy, &["merge", "-q", "--no-commit", "--no-ff", &tip]);
    assert!(abort_merge(&record, &head, &tip).await.unwrap());
    assert!(!repo.join(".git/worktrees/copy/MERGE_HEAD").exists());
    assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
    // With `HEAD` moved: not aborted.
    plain_git(&copy, &["merge", "-q", "--no-commit", "--no-ff", &tip]);
    assert!(!abort_merge(&record, &tip, &tip).await.unwrap());
    plain_git(&copy, &["merge", "--abort"]);
}

#[tokio::test]
async fn a_copy_with_changes_is_not_merged_into() {
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    std::fs::write(copy.join("left.txt"), "left\n").unwrap();
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::NotClean
    );
    assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
    assert!(copy.join("left.txt").is_file());
}

#[tokio::test]
async fn a_gitlink_in_the_copy_or_the_commit_refuses_the_merge() {
    // In the commit merged.
    let tmp = TempDir::new().unwrap();
    let (repo, _copy, record, _) = merge_world(tmp.path(), "b.txt", "b\n");
    let place = repo.parent().unwrap().join("wt-step");
    let head = plain_git(&place, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{head},nested");
    plain_git(&place, &["update-index", "--add", "--cacheinfo", &entry]);
    plain_git(&place, &["commit", "-q", "-m", "nested"]);
    let nested = plain_git(&place, &["rev-parse", "HEAD"]);
    assert_eq!(
        merge_into_copy(&record, &nested, "m").await.unwrap(),
        MergeOutcome::NotGuarded
    );
    // In the copy's index.
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    let own = plain_git(&copy, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{own},nested");
    plain_git(&copy, &["update-index", "--add", "--cacheinfo", &entry]);
    plain_git(&copy, &["commit", "-q", "-m", "nested here"]);
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::NotGuarded
    );
}

#[tokio::test]
async fn a_rewritten_entry_refuses_the_merge() {
    let tmp = TempDir::new().unwrap();
    let (_repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    let other = tmp.path().join("other-entry");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(copy.join(".git"), format!("gitdir: {}\n", other.display())).unwrap();
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::NotGuarded
    );
}

#[tokio::test]
async fn a_repository_with_no_identity_is_not_merged() {
    let tmp = TempDir::new().unwrap();
    let (repo, copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    // Empty in the repository's own configuration, whatever another one says.
    plain_git(&repo, &["config", "user.name", ""]);
    let head = plain_git(&copy, &["rev-parse", "HEAD"]);
    assert_eq!(
        merge_into_copy(&record, &tip, "m").await.unwrap(),
        MergeOutcome::NoIdentity
    );
    assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), head);
}

#[tokio::test]
async fn a_step_branch_s_tip_and_a_merge_are_read_from_the_repository() {
    let tmp = TempDir::new().unwrap();
    let (repo, _copy, record, tip) = merge_world(tmp.path(), "b.txt", "b\n");
    assert_eq!(branch_tip(&repo, "step").await.unwrap(), Some(tip.clone()));
    assert_eq!(branch_tip(&repo, "gone").await.unwrap(), None);
    assert!(!is_merged_into(&repo, &tip, "intent/x").await.unwrap());
    merge_into_copy(&record, &tip, "m").await.unwrap();
    assert!(is_merged_into(&repo, &tip, "intent/x").await.unwrap());
    assert!(matches!(
        branch_tip(&repo, "-x").await,
        Err(GitError::UnsafeArgument)
    ));
}

/// [`repo_with_origin_and_run_branch`] and a commit `keep` makes on its own branch from
/// `main`, not on `origin`: the repository, the run's tip and that commit.
fn unpushed_world(tmp: &Path) -> (PathBuf, String, String) {
    let (repo, _) = repo_with_origin_and_run_branch(tmp);
    plain_git(&repo, &["switch", "-q", "-c", "keep", "main"]);
    std::fs::write(repo.join("keep.txt"), "keep\n").unwrap();
    plain_git(&repo, &["add", "keep.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "keep"]);
    let kept = plain_git(&repo, &["rev-parse", "HEAD"]);
    plain_git(&repo, &["switch", "-q", "--detach", "main"]);
    // The merge is the run's, made in its own copy as a run makes it.
    let copy = tmp.join("run-copy");
    plain_git(
        &repo,
        &["worktree", "add", "-q", copy.to_str().unwrap(), "intent/x"],
    );
    plain_git(&copy, &["merge", "-q", "--no-edit", "keep"]);
    let tip = plain_git(&copy, &["rev-parse", "HEAD"]);
    (repo, tip, kept)
}

/// [`unpublished_not_own`] with the run's own copies of these tests' worlds, beside the
/// folder `repo_root` is in: the run's copy (`run-copy`) and another of its own branch
/// (`own-copy`), each where it was made. One no worktree has is passed over.
async fn not_own(
    repo_root: &Path,
    tip: &str,
    since: Option<&str>,
    own: &[&str],
) -> Result<bool, GitError> {
    let tmp = repo_root.parent().unwrap();
    let (run, other) = (tmp.join("run-copy"), tmp.join("own-copy"));
    let copies = [("run-copy", run.as_path()), ("own-copy", other.as_path())];
    unpublished_not_own(repo_root, tip, since, own, &copies).await
}

/// Takes out every entry of `HEAD`'s reflog in `repo`, so only the refs a case plants
/// can find a commit.
fn forget_head_s_reflog(repo: &Path) {
    plain_git(repo, &["reflog", "expire", "--expire=all", "HEAD"]);
}

#[tokio::test]
async fn unpublished_not_own_reads_branches_and_their_reflogs() {
    let own = ["intent/x"];
    // On `keep` only.
    let tmp = TempDir::new().unwrap();
    let (repo, tip, _) = unpushed_world(tmp.path());
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    // `keep` counted as the run's own.
    assert!(!not_own(&repo, &tip, None, &["intent/x", "keep"])
        .await
        .unwrap());
    // `since` holding the commit.
    let kept = plain_git(&repo, &["rev-parse", "keep"]);
    assert!(!not_own(&repo, &tip, Some(&kept), &own).await.unwrap());
    // Reset away from `keep`, still in its reflog.
    plain_git(&repo, &["branch", "-f", "keep", "main"]);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    // The same with reflogs turned off before: refs alone, so not seen.
    let tmp = TempDir::new().unwrap();
    let (repo, _) = repo_with_origin_and_run_branch(tmp.path());
    plain_git(&repo, &["config", "core.logAllRefUpdates", "false"]);
    std::fs::remove_dir_all(repo.join(".git/logs")).unwrap();
    plain_git(&repo, &["switch", "-q", "-c", "keep", "main"]);
    std::fs::write(repo.join("keep.txt"), "keep\n").unwrap();
    plain_git(&repo, &["add", "keep.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "keep"]);
    plain_git(&repo, &["switch", "-q", "intent/x"]);
    plain_git(&repo, &["merge", "-q", "--no-edit", "keep"]);
    let tip = plain_git(&repo, &["rev-parse", "HEAD"]);
    plain_git(&repo, &["branch", "-f", "keep", "main"]);
    assert!(!not_own(&repo, &tip, None, &own).await.unwrap());
}

#[tokio::test]
async fn unpublished_not_own_reads_tags_the_stash_and_other_remotes() {
    let own = ["intent/x"];
    // Reachable only from a local tag.
    let tmp = TempDir::new().unwrap();
    let (repo, tip, kept) = unpushed_world(tmp.path());
    plain_git(&repo, &["tag", "v-local", &kept]);
    plain_git(&repo, &["branch", "-D", "keep"]);
    forget_head_s_reflog(&repo);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    // Reachable only from another remote's branch.
    let tmp = TempDir::new().unwrap();
    let (repo, tip, kept) = unpushed_world(tmp.path());
    plain_git(&repo, &["update-ref", "refs/remotes/upstream/main", &kept]);
    plain_git(&repo, &["branch", "-D", "keep"]);
    forget_head_s_reflog(&repo);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    // Reachable from an `origin` branch: published.
    let tmp = TempDir::new().unwrap();
    let (repo, tip, kept) = unpushed_world(tmp.path());
    plain_git(&repo, &["update-ref", "refs/remotes/origin/feature", &kept]);
    plain_git(&repo, &["branch", "-D", "keep"]);
    assert!(!not_own(&repo, &tip, None, &own).await.unwrap());
    // Reachable only from the stash, then only from `stash@{1}`.
    let tmp = TempDir::new().unwrap();
    let (repo, _) = repo_with_origin_and_run_branch(tmp.path());
    std::fs::write(repo.join("run.txt"), "stashed\n").unwrap();
    plain_git(&repo, &["stash", "-q"]);
    let stashed = plain_git(&repo, &["rev-parse", "refs/stash"]);
    plain_git(&repo, &["merge", "-q", "--no-edit", &stashed]);
    let tip = plain_git(&repo, &["rev-parse", "HEAD"]);
    forget_head_s_reflog(&repo);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    std::fs::write(repo.join("other.txt"), "other\n").unwrap();
    plain_git(&repo, &["add", "other.txt"]);
    plain_git(&repo, &["stash", "-q"]);
    forget_head_s_reflog(&repo);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    // The worktrees of the run's own branches are never read for their `HEAD`.
    let tmp = TempDir::new().unwrap();
    let (repo, tip) = repo_with_origin_and_run_branch(tmp.path());
    plain_git(&repo, &["switch", "-q", "main"]);
    let place = tmp.path().join("own-copy");
    plain_git(
        &repo,
        &["worktree", "add", "-q", place.to_str().unwrap(), "intent/x"],
    );
    assert!(!not_own(&repo, &tip, None, &own).await.unwrap());
    // A published commit.
    let main = plain_git(&repo, &["rev-parse", "main"]);
    assert!(!not_own(&repo, &main, None, &own).await.unwrap());
}

/// A repository with `origin`, the run's branch `intent/x` at `main` in a copy of its
/// own, and a commit made with `HEAD` detached at `main` in the repository's folder:
/// the repository, the copy and the commit.
fn detached_world(tmp: &Path) -> (PathBuf, PathBuf, String) {
    let (repo, _) = repo_with_origin_and_run_branch(tmp);
    plain_git(&repo, &["switch", "-q", "--detach", "main"]);
    plain_git(&repo, &["branch", "-f", "intent/x", "main"]);
    std::fs::write(repo.join("left.txt"), "left\n").unwrap();
    plain_git(&repo, &["add", "left.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "left"]);
    let left = plain_git(&repo, &["rev-parse", "HEAD"]);
    let copy = tmp.join("run-copy");
    plain_git(
        &repo,
        &["worktree", "add", "-q", copy.to_str().unwrap(), "intent/x"],
    );
    (repo, copy, left)
}

#[tokio::test]
async fn unpublished_not_own_reads_head_s_reflog_and_any_other_ref() {
    let own = ["intent/x"];
    // A commit made detached in the repository's own folder and left, then merged by the
    // run in its copy: only `HEAD`'s reflog holds it.
    let tmp = TempDir::new().unwrap();
    let (repo, copy, left) = detached_world(tmp.path());
    std::fs::write(copy.join("run.txt"), "run\n").unwrap();
    plain_git(&copy, &["add", "run.txt"]);
    plain_git(&copy, &["commit", "-q", "-m", "the run's work"]);
    let made = plain_git(&copy, &["rev-parse", "HEAD"]);
    plain_git(&copy, &["merge", "-q", "--no-edit", &left]);
    let tip = plain_git(&copy, &["rev-parse", "HEAD"]);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
    // The run's own commit alone is its own.
    assert!(!not_own(&repo, &made, None, &own).await.unwrap());
    // Taken onto the run's branch by a fast-forward, or by `reset --hard`: the own
    // branch's reflog holds the commit, but not as a commit the run made.
    for how in [
        &["merge", "-q", "--ff-only"][..],
        &["reset", "-q", "--hard"],
    ] {
        let tmp = TempDir::new().unwrap();
        let (repo, copy, left) = detached_world(tmp.path());
        let mut args = how.to_vec();
        args.push(&left);
        plain_git(&copy, &args);
        assert_eq!(plain_git(&copy, &["rev-parse", "HEAD"]), left);
        assert!(not_own(&repo, &left, None, &own).await.unwrap(), "{how:?}");
    }
    // A commit the run made with `HEAD` on its branch in the repository's own folder
    // is its own.
    let tmp = TempDir::new().unwrap();
    let (repo, tip) = repo_with_origin_and_run_branch(tmp.path());
    assert!(!not_own(&repo, &tip, None, &own).await.unwrap());
    // Reachable only from a ref outside the branches, tags, remotes and the stash.
    for custom in ["refs/keep/x", "refs/original/refs/heads/keep"] {
        let tmp = TempDir::new().unwrap();
        let (repo, tip, kept) = unpushed_world(tmp.path());
        plain_git(&repo, &["update-ref", custom, &kept]);
        plain_git(&repo, &["branch", "-D", "keep"]);
        // `HEAD`'s reflog holds the commit too (it was made with `HEAD` on `keep`):
        // taken out, so only the ref is left to find it.
        forget_head_s_reflog(&repo);
        assert!(not_own(&repo, &tip, None, &own).await.unwrap(), "{custom}");
        plain_git(&repo, &["update-ref", "-d", custom]);
        assert!(
            !not_own(&repo, &tip, None, &own).await.unwrap(),
            "{custom}: the control"
        );
    }
}

#[tokio::test]
async fn unpublished_not_own_reads_the_head_of_every_other_worktree() {
    let own = ["intent/x"];
    // Another agent's copy, detached at `main`, makes a commit; the run's copy takes it
    // by a fast-forward.
    let tmp = TempDir::new().unwrap();
    let (repo, _) = repo_with_origin_and_run_branch(tmp.path());
    plain_git(&repo, &["switch", "-q", "--detach", "main"]);
    plain_git(&repo, &["branch", "-f", "intent/x", "main"]);
    let other = tmp.path().join("other-agent");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            other.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(other.join("left.txt"), "left\n").unwrap();
    plain_git(&other, &["add", "left.txt"]);
    plain_git(&other, &["commit", "-q", "-m", "left"]);
    let left = plain_git(&other, &["rev-parse", "HEAD"]);
    let copy = tmp.path().join("run-copy");
    plain_git(
        &repo,
        &["worktree", "add", "-q", copy.to_str().unwrap(), "intent/x"],
    );
    plain_git(&copy, &["merge", "-q", "--ff-only", &left]);
    assert!(not_own(&repo, &left, None, &own).await.unwrap());
    // The run's own copy is not read for its `HEAD`: a merge made there is the run's.
    let tmp = TempDir::new().unwrap();
    let (repo, tip, _) = unpushed_world(tmp.path());
    assert!(!not_own(&repo, &tip, None, &["intent/x", "keep"])
        .await
        .unwrap());
    // A worktree's reflog that cannot be read refuses.
    let other = tmp.path().join("other-agent");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            other.to_str().unwrap(),
            "main",
        ],
    );
    let entry = repo.join(".git/worktrees/other-agent/logs/HEAD");
    std::fs::remove_file(&entry).unwrap();
    std::fs::create_dir(&entry).unwrap();
    assert!(not_own(&repo, &tip, None, &["intent/x", "keep"])
        .await
        .is_err());
}

/// Writes the refs `lines` (`create <ref> <id>`, one a line) in `repo` in one
/// transaction, with no reflog of their own.
fn create_refs(repo: &Path, lines: &str) {
    use std::io::Write;
    let mut child = std::process::Command::new("git")
        .args(["update-ref", "--stdin"])
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(lines.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success(), "update-ref failed");
}

#[tokio::test]
async fn many_refs_read_by_their_tip_alone_are_checked_in_one_batch() {
    let own = ["intent/x"];
    let tmp = TempDir::new().unwrap();
    let (repo, tip, kept) = unpushed_world(tmp.path());
    plain_git(&repo, &["branch", "-D", "keep"]);
    forget_head_s_reflog(&repo);
    let main = plain_git(&repo, &["rev-parse", "main"]);
    let published: String = (0..1_500)
        .map(|n| format!("create refs/pull/{n}/head {main}\n"))
        .collect();
    create_refs(&repo, &published);
    // 1,500 refs, every one published: the run's work is its own.
    assert!(!not_own(&repo, &tip, None, &own).await.unwrap());
    // One of them holding a commit that is not on origin: refused.
    create_refs(&repo, &format!("create refs/pull/1500/head {kept}\n"));
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
}

#[tokio::test]
async fn unpublished_not_own_reads_the_main_checkout_from_a_linked_worktree() {
    let own = ["intent/x"];
    // The repository registered at a linked worktree; the main checkout makes a commit
    // with `HEAD` detached, and the run's copy fast-forwards onto it.
    let tmp = TempDir::new().unwrap();
    let (repo, copy, left) = detached_world(tmp.path());
    let registered = tmp.path().join("registered");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            registered.to_str().unwrap(),
            "main",
        ],
    );
    plain_git(&copy, &["merge", "-q", "--ff-only", &left]);
    assert!(not_own(&registered, &left, None, &own).await.unwrap());
    // The main checkout's reflog that cannot be read refuses.
    let main_log = repo.join(".git/logs/HEAD");
    std::fs::remove_file(&main_log).unwrap();
    std::fs::create_dir(&main_log).unwrap();
    assert!(not_own(&registered, &left, None, &own).await.is_err());
}

#[tokio::test]
async fn a_worktree_on_an_own_branch_is_not_taken_for_the_run_s_copy() {
    // The run's branches: `intent/x` (its copy) and `intent/x--a` (a step's, not
    // checked out). A foreign worktree makes a commit with `HEAD` detached, then checks
    // out the step's branch name and fast-forwards it there.
    let own = ["intent/x", "intent/x--a"];
    let tmp = TempDir::new().unwrap();
    let (repo, _copy, _) = detached_world(tmp.path());
    plain_git(&repo, &["branch", "intent/x--a", "main"]);
    let foreign = tmp.path().join("foreign");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            foreign.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(foreign.join("smuggled.txt"), "smuggled\n").unwrap();
    plain_git(&foreign, &["add", "smuggled.txt"]);
    plain_git(&foreign, &["commit", "-q", "-m", "smuggled"]);
    let smuggled = plain_git(&foreign, &["rev-parse", "HEAD"]);
    plain_git(&foreign, &["switch", "-q", "intent/x--a"]);
    plain_git(&foreign, &["merge", "-q", "--ff-only", &smuggled]);
    // Its `HEAD` names an own branch now, but it is not the run's copy.
    assert!(not_own(&repo, &smuggled, None, &own).await.unwrap());
}

/// A repository whose refs are kept in a reftable (no `logs/` files), its `main` taken as
/// on `origin`, and the run's branch `intent/x` at `main` in its own copy `run-copy`: the
/// repository and the copy.
fn reftable_world(tmp: &Path) -> (PathBuf, PathBuf) {
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    plain_git(
        &repo,
        &["init", "-q", "-b", "main", "--ref-format=reftable"],
    );
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    plain_git(&repo, &["add", "a.txt"]);
    plain_git(&repo, &["commit", "-q", "-m", "first"]);
    let main = plain_git(&repo, &["rev-parse", "main"]);
    plain_git(&repo, &["update-ref", "refs/remotes/origin/main", &main]);
    plain_git(&repo, &["branch", "intent/x", "main"]);
    let copy = tmp.join("run-copy");
    plain_git(
        &repo,
        &["worktree", "add", "-q", copy.to_str().unwrap(), "intent/x"],
    );
    assert!(!repo.join(".git/logs").exists(), "not a reftable");
    (repo, copy)
}

#[tokio::test]
async fn a_worktree_with_no_reflog_file_in_another_ref_store_refuses() {
    let own = ["intent/x"];
    let tmp = TempDir::new().unwrap();
    let (repo, copy) = reftable_world(tmp.path());
    let foreign = tmp.path().join("foreign");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            foreign.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(foreign.join("left.txt"), "left\n").unwrap();
    plain_git(&foreign, &["add", "left.txt"]);
    plain_git(&foreign, &["commit", "-q", "-m", "left"]);
    let left = plain_git(&foreign, &["rev-parse", "HEAD"]);
    plain_git(&copy, &["merge", "-q", "--ff-only", &left]);
    // The foreign worktree's reflog is no file git writes: refused.
    let answer = not_own(&repo, &left, None, &own).await;
    assert!(answer.is_err(), "{answer:?}");
}

#[tokio::test]
async fn a_custom_ref_s_reflog_is_read_through_git_in_another_ref_store() {
    let own = ["intent/x"];
    let tmp = TempDir::new().unwrap();
    let (repo, copy) = reftable_world(tmp.path());
    // A commit no `HEAD` ever held, kept by `refs/keep/x` and then left in its reflog.
    let tree = plain_git(&repo, &["rev-parse", "main^{tree}"]);
    let kept = plain_git(&repo, &["commit-tree", &tree, "-p", "main", "-m", "kept"]);
    plain_git(
        &repo,
        &["update-ref", "--create-reflog", "refs/keep/x", &kept],
    );
    plain_git(&repo, &["update-ref", "refs/keep/x", "main"]);
    plain_git(&copy, &["merge", "-q", "--no-edit", &kept]);
    let tip = plain_git(&copy, &["rev-parse", "HEAD"]);
    assert!(not_own(&repo, &tip, None, &own).await.unwrap());
}

/// The detached commit a foreign worktree at `place` makes and the run's copy
/// fast-forwards onto, in a world from [`detached_world`]'s repository: its id.
fn foreign_commit_taken(repo: &Path, copy: &Path, place: &Path) -> String {
    plain_git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            place.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(place.join("foreign.txt"), "foreign\n").unwrap();
    plain_git(place, &["add", "foreign.txt"]);
    plain_git(place, &["commit", "-q", "-m", "foreign"]);
    let made = plain_git(place, &["rev-parse", "HEAD"]);
    plain_git(copy, &["reset", "-q", "--hard", "main"]);
    plain_git(copy, &["merge", "-q", "--ff-only", &made]);
    made
}

#[tokio::test]
async fn a_recorded_entry_is_the_run_s_only_while_it_is_still_that_copy() {
    let own = ["intent/x", "intent/x--a"];
    // A step's copy, removed; a foreign worktree then takes its entry name.
    let tmp = TempDir::new().unwrap();
    let (repo, copy, _) = detached_world(tmp.path());
    let step = tmp.path().join("step-copy");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "intent/x--a",
            step.to_str().unwrap(),
            "main",
        ],
    );
    plain_git(&repo, &["worktree", "remove", step.to_str().unwrap()]);
    std::fs::create_dir(tmp.path().join("elsewhere")).unwrap();
    let foreign = tmp.path().join("elsewhere").join("step-copy");
    let made = foreign_commit_taken(&repo, &copy, &foreign);
    assert!(repo.join(".git/worktrees/step-copy").is_dir());
    assert!(
        unpublished_not_own(
            &repo,
            &made,
            None,
            &own,
            &[("run-copy", copy.as_path()), ("step-copy", step.as_path())]
        )
        .await
        .unwrap(),
        "a removed copy's entry name"
    );
    // A live copy's folder removed outside Helmsmith, its entry recycled.
    let tmp = TempDir::new().unwrap();
    let (repo, copy, _) = detached_world(tmp.path());
    let step = tmp.path().join("step-copy");
    plain_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "intent/x--a",
            step.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::remove_dir_all(&step).unwrap();
    plain_git(&repo, &["worktree", "prune"]);
    std::fs::create_dir(tmp.path().join("elsewhere")).unwrap();
    let foreign = tmp.path().join("elsewhere").join("step-copy");
    let made = foreign_commit_taken(&repo, &copy, &foreign);
    assert!(
        unpublished_not_own(
            &repo,
            &made,
            None,
            &own,
            &[("run-copy", copy.as_path()), ("step-copy", step.as_path())]
        )
        .await
        .unwrap(),
        "a recycled entry"
    );
}

#[tokio::test]
async fn a_foreign_worktree_with_no_reflog_is_judged_by_its_head() {
    let own = ["intent/x"];
    // Its reflog file deleted while reflogs are kept: refused.
    let tmp = TempDir::new().unwrap();
    let (repo, copy, _) = detached_world(tmp.path());
    let made = foreign_commit_taken(&repo, &copy, &tmp.path().join("foreign"));
    std::fs::remove_file(repo.join(".git/worktrees/foreign/logs/HEAD")).unwrap();
    let answer = not_own(&repo, &made, None, &own).await;
    assert!(answer.is_err(), "{answer:?}");
    // Reflogs turned off: its `HEAD` itself holds the commit, so it is not the run's.
    let tmp = TempDir::new().unwrap();
    let (repo, copy, _) = detached_world(tmp.path());
    plain_git(&repo, &["config", "core.logAllRefUpdates", "false"]);
    let foreign = tmp.path().join("foreign");
    let made = foreign_commit_taken(&repo, &copy, &foreign);
    std::fs::remove_dir_all(repo.join(".git/worktrees/foreign/logs")).ok();
    assert!(not_own(&repo, &made, None, &own).await.unwrap());
}

#[tokio::test]
async fn a_strict_read_of_the_hooks_says_why_it_refuses() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo, "main");
    plain_git(&repo, &["config", "hook.plain.event", "post-commit"]);
    assert!(HooksOff::read_strictly_why(&repo).await.is_ok());
    plain_git(&repo, &["config", "hook.odd name.event", "post-commit"]);
    assert_eq!(
        HooksOff::read_strictly_why(&repo).await.err(),
        Some(HooksNotOff::NameNotSwitchable)
    );
    assert!(matches!(
        HooksOff::read_strictly(&repo).await,
        Err(GitError::NotSafe)
    ));
    assert_eq!(
        HooksOff::read_strictly_why(&tmp.path().join("gone"))
            .await
            .err(),
        Some(HooksNotOff::Unreadable)
    );
}

/// A repository on `main` holding a file `a.rs`, a link `l` to it, a submodule entry `sub`,
/// a folder `src/` and two files named `*.rs` and `a.rs`'s twin: the commit that holds them.
fn repo_with_entries(tmp: &Path) -> (PathBuf, String) {
    let repo = tmp.join("entries");
    init_repo(&repo, "main");
    std::fs::write(repo.join("a.rs"), "fn a() {}\n").unwrap();
    std::fs::write(repo.join("*.rs"), "star\n").unwrap();
    std::fs::create_dir(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/b.rs"), "b\n").unwrap();
    std::os::unix::fs::symlink("a.rs", repo.join("l")).unwrap();
    g(&repo, &["add", "a.rs", "*.rs", "src/b.rs", "l"]);
    let head = g(&repo, &["rev-parse", "HEAD"]);
    g(
        &repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},sub"),
        ],
    );
    g(&repo, &["commit", "-q", "-m", "entries"]);
    let commit = g(&repo, &["rev-parse", "HEAD"]);
    (repo, commit)
}

#[tokio::test]
async fn entry_at_names_a_file_a_link_a_submodule_and_nothing() {
    let tmp = TempDir::new().unwrap();
    let (repo, commit) = repo_with_entries(tmp.path());
    let at = |path: &'static str| {
        let (repo, commit) = (repo.clone(), commit.clone());
        async move {
            entry_at(&repo, &commit, path, &ContentGit::Trusted)
                .await
                .unwrap()
        }
    };
    let file = at("a.rs").await.unwrap();
    assert_eq!((file.kind, file.size), (TreeEntryKind::File, 10));
    assert_eq!(file.id, g(&repo, &["rev-parse", &format!("{commit}:a.rs")]));
    assert_eq!(at("l").await.unwrap().kind, TreeEntryKind::Link);
    assert_eq!(at("sub").await.unwrap().kind, TreeEntryKind::Submodule);
    assert_eq!(at("src").await.unwrap().kind, TreeEntryKind::Folder);
    assert_eq!(at("src/b.rs").await.unwrap().kind, TreeEntryKind::File);
    assert_eq!(at("missing.rs").await, None);
    assert_eq!(at("src/missing.rs").await, None);
}

#[tokio::test]
async fn entry_at_reads_a_path_literally() {
    let tmp = TempDir::new().unwrap();
    let (repo, commit) = repo_with_entries(tmp.path());
    let star = entry_at(&repo, &commit, "*.rs", &ContentGit::Trusted)
        .await
        .unwrap()
        .unwrap();
    let a = entry_at(&repo, &commit, "a.rs", &ContentGit::Trusted)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(star.size, 5);
    assert_ne!(star.id, a.id);
    // Pathspec magic names itself, and so nothing here.
    let magic = entry_at(&repo, &commit, ":(glob)*.rs", &ContentGit::Trusted)
        .await
        .unwrap();
    assert_eq!(magic, None);
}

#[tokio::test]
async fn blob_at_is_cut_at_max_bytes() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("cut");
    init_repo(&repo, "main");
    std::fs::write(repo.join("ten.txt"), "0123456789").unwrap();
    g(&repo, &["add", "ten.txt"]);
    g(&repo, &["commit", "-q", "-m", "ten"]);
    let id = g(&repo, &["rev-parse", "HEAD:ten.txt"]);
    let read = blob_at(&repo, &id, 4, &ContentGit::Trusted).await.unwrap();
    assert_eq!(read, b"0123");
    let whole = blob_at(&repo, &id, 100, &ContentGit::Trusted)
        .await
        .unwrap();
    assert_eq!(whole, b"0123456789");
    assert!(matches!(
        blob_at(&repo, "-p", 4, &ContentGit::Trusted).await,
        Err(GitError::UnsafeArgument)
    ));
}

#[tokio::test]
async fn blob_at_runs_no_filter() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("filtered");
    init_repo(&repo, "main");
    let marker = tmp.path().join("marker");
    std::fs::write(repo.join(".gitattributes"), "a.txt filter=mark\n").unwrap();
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    g(&repo, &["add", ".gitattributes", "a.txt"]);
    g(&repo, &["commit", "-q", "-m", "filtered"]);
    let smudge = format!("touch '{}'; cat", marker.display());
    g(&repo, &["config", "filter.mark.smudge", &smudge]);
    let id = g(&repo, &["rev-parse", "HEAD:a.txt"]);
    let read = blob_at(&repo, &id, 100, &ContentGit::Trusted)
        .await
        .unwrap();
    assert_eq!(read, b"a\n");
    assert!(!marker.exists(), "the filter ran");
    // The filter is real: a checkout of the file runs it.
    std::fs::remove_file(repo.join("a.txt")).unwrap();
    g(&repo, &["checkout", "--", "a.txt"]);
    assert!(marker.exists(), "the filter never runs at all");
}
