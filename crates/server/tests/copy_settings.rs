//! A repository's local Claude Code settings copied into a working copy just made of it: only
//! a regular file of at most `SETTINGS_FILE_MAX` bytes, never through a link, never over a
//! file, and only where git ignores it in the copy, so it never shows as a change. The
//! daemon's git runs through `common::sets::daemon_git`'s wrapper, so no configuration of
//! this computer reaches it; the test's own git through `common::scratch_git`.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::scratch_git;
use common::sets::{daemon_git, ReadOnly};
use smithagents_server::copy_settings::{
    copy_local_settings, LocalCopy, LOCAL_SETTINGS, SETTINGS_FILE_MAX,
};

const RULE: &[u8] = br#"{"permissions":{"deny":["Bash(rm*)"]}}"#;

/// A scratch repository that commits a `.gitignore` naming LOCAL_SETTINGS and holds the file,
/// and a worktree of it on `agent/x` as the copy. git runs through `common::scratch_git`,
/// with no system or global settings.
struct Fx {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    copy: PathBuf,
}

fn fx() -> Fx {
    daemon_git();
    let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let repo = tmp.path().join("shop-web");
    std::fs::create_dir_all(repo.join(".claude")).unwrap_or_else(|e| panic!("no folder: {e}"));
    scratch_git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), ".claude/settings.local.json\n")
        .unwrap_or_else(|e| panic!("no .gitignore: {e}"));
    scratch_git(&repo, &["add", ".gitignore"]);
    scratch_git(&repo, &["commit", "-q", "-m", "ignore"]);
    std::fs::write(repo.join(LOCAL_SETTINGS), RULE)
        .unwrap_or_else(|e| panic!("no local file: {e}"));
    let copy = tmp.path().join("copy");
    let place = copy
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    scratch_git(&repo, &["worktree", "add", "-q", "-b", "agent/x", place]);
    Fx {
        _tmp: tmp,
        repo,
        copy,
    }
}

#[tokio::test]
async fn an_ignored_local_file_is_copied_new_and_private() {
    let f = fx();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Copied
    );
    let target = f.copy.join(LOCAL_SETTINGS);
    assert_eq!(std::fs::read(&target).unwrap(), RULE);
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[tokio::test]
async fn no_local_file_is_not_there() {
    let f = fx();
    std::fs::remove_file(f.repo.join(LOCAL_SETTINGS)).unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::NotThere
    );
    assert!(!f.copy.join(".claude").exists());
}

#[tokio::test]
async fn a_linked_source_is_left() {
    let f = fx();
    let elsewhere = f.repo.join("elsewhere.json");
    std::fs::write(&elsewhere, RULE).unwrap();
    std::fs::remove_file(f.repo.join(LOCAL_SETTINGS)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, f.repo.join(LOCAL_SETTINGS)).unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("source_not_a_file")
    );
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

/// The repository's `.claude` is a link to a folder that holds a local settings file: the
/// file is never read through it.
#[tokio::test]
async fn a_source_in_a_linked_claude_folder_is_left() {
    let f = fx();
    let elsewhere = f.repo.join("elsewhere");
    std::fs::rename(f.repo.join(".claude"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, f.repo.join(".claude")).unwrap();
    assert!(f.repo.join(LOCAL_SETTINGS).is_file());
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("source_not_a_file")
    );
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

#[tokio::test]
async fn a_large_source_is_left() {
    let f = fx();
    let big = usize::try_from(SETTINGS_FILE_MAX).unwrap() + 1;
    std::fs::write(f.repo.join(LOCAL_SETTINGS), vec![b' '; big]).unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("source_too_large")
    );
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

#[tokio::test]
async fn a_linked_claude_folder_in_the_copy_is_left() {
    let f = fx();
    let outside = f.repo.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, f.copy.join(".claude")).unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("claude_folder_not_a_folder")
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[tokio::test]
async fn a_file_already_at_the_target_is_left_as_it_is() {
    let f = fx();
    std::fs::create_dir_all(f.copy.join(".claude")).unwrap();
    std::fs::write(f.copy.join(LOCAL_SETTINGS), "mine").unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("target_there")
    );
    assert_eq!(
        std::fs::read_to_string(f.copy.join(LOCAL_SETTINGS)).unwrap(),
        "mine"
    );
}

#[tokio::test]
async fn a_file_git_does_not_ignore_is_left() {
    let f = fx();
    std::fs::write(f.copy.join(".gitignore"), "").unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("not_ignored")
    );
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

/// A global configuration planted in the wrapper's home names an excludes file that ignores
/// the local settings: the tests' wrapper of the daemon's git never reads it, so this
/// computer's configuration never decides a test, and the answer stays `not_ignored`.
#[tokio::test]
async fn a_global_excludes_file_never_makes_the_file_ignored() {
    let f = fx();
    let home = smithagents_server::git::program_file()
        .unwrap()
        .parent()
        .unwrap()
        .join("home");
    // git reads `$XDG_CONFIG_HOME/git/ignore` whatever the global configuration says, so that
    // file must not be in the wrapper's home; the person's own is out of reach of the wrapper.
    assert!(!home.join(".config/git/ignore").exists());
    let excludes = f._tmp.path().join("global-ignore");
    std::fs::write(&excludes, "**/.claude/settings.local.json\n").unwrap();
    let config = format!("[core]\n\texcludesFile = {}\n", excludes.display());
    std::fs::create_dir_all(home.join(".config/git")).unwrap();
    std::fs::write(home.join(".gitconfig"), &config).unwrap();
    std::fs::write(home.join(".config/git/config"), &config).unwrap();
    std::fs::write(f.copy.join(".gitignore"), "").unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("not_ignored")
    );
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

/// A pipe in the source's place is not a file, and the call answers at once rather than
/// waiting for a writer. Were the source opened waiting for one, this test would hang the
/// binary rather than fail: the thread still in `open` keeps the runtime from ending.
#[tokio::test]
async fn a_pipe_as_the_source_is_left_and_never_waited_on() {
    let f = fx();
    let source = f.repo.join(LOCAL_SETTINGS);
    std::fs::remove_file(&source).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(&source)
        .status()
        .unwrap();
    assert!(made.success());
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        copy_local_settings(&f.repo, &f.copy),
    )
    .await
    .unwrap_or_else(|_| panic!("the copy waited on the pipe"));
    assert_eq!(answer, LocalCopy::Left("source_not_a_file"));
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

/// The common case of a repository that commits `.claude/settings.json`: the copy already
/// has a `.claude` folder, and the local file is written beside what it holds.
#[tokio::test]
async fn a_copy_with_a_claude_folder_gets_the_file_beside_its_own() {
    let f = fx();
    std::fs::create_dir(f.copy.join(".claude")).unwrap();
    std::fs::write(f.copy.join(".claude/settings.json"), "{}").unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Copied
    );
    assert_eq!(std::fs::read(f.copy.join(LOCAL_SETTINGS)).unwrap(), RULE);
    assert_eq!(
        std::fs::read_to_string(f.copy.join(".claude/settings.json")).unwrap(),
        "{}"
    );
}

#[tokio::test]
async fn a_source_that_cannot_be_read_is_left() {
    let f = fx();
    let source = f.repo.join(LOCAL_SETTINGS);
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o000)).unwrap();
    let answer = copy_local_settings(&f.repo, &f.copy).await;
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(answer, LocalCopy::Left("source_unreadable"));
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

#[tokio::test]
async fn a_source_claude_that_is_a_file_is_left() {
    let f = fx();
    std::fs::remove_dir_all(f.repo.join(".claude")).unwrap();
    std::fs::write(f.repo.join(".claude"), RULE).unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("source_not_a_file")
    );
    assert!(!f.copy.join(".claude").exists());
}

#[tokio::test]
async fn a_copy_claude_that_is_a_file_is_left() {
    let f = fx();
    std::fs::write(f.copy.join(".claude"), "mine").unwrap();
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Left("claude_folder_not_a_folder")
    );
    assert_eq!(
        std::fs::read_to_string(f.copy.join(".claude")).unwrap(),
        "mine"
    );
}

/// The copy's folder may not be written, so its `.claude` cannot be made.
#[tokio::test]
async fn a_copy_that_cannot_be_written_is_left() {
    let f = fx();
    let read_only = ReadOnly::new(f.copy.clone());
    let answer = copy_local_settings(&f.repo, &f.copy).await;
    drop(read_only);
    assert_eq!(answer, LocalCopy::Left("write_failed"));
    assert!(!f.copy.join(".claude").exists());
}

/// A file a stopped write left under a name of its own in the folder that holds the copies
/// does not stop the next copy, which writes under a fresh name there and leaves only the
/// target in the copy's `.claude`.
#[tokio::test]
async fn a_name_a_stopped_write_left_does_not_stop_the_next_copy() {
    let f = fx();
    let holder = f.copy.parent().unwrap().to_owned();
    let leftover = "settings.local.json.0b1c2d3e-0000-4000-8000-000000000000.partial";
    std::fs::write(holder.join(leftover), "{\"perm").unwrap();
    let before = names_in(&holder);
    assert_eq!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Copied
    );
    assert_eq!(std::fs::read(f.copy.join(LOCAL_SETTINGS)).unwrap(), RULE);
    assert_eq!(names_in(&f.copy.join(".claude")), ["settings.local.json"]);
    assert_eq!(names_in(&holder), before);
}

/// The file is written under its fresh name in the folder that holds the copies, outside
/// every repository, never in the copy, so a write cut short leaves nothing an agent's
/// `git add -A` could commit: when that folder cannot be written, nothing is copied.
#[tokio::test]
async fn the_file_is_written_outside_the_copy_before_it_is_linked_in() {
    let f = fx();
    let read_only = ReadOnly::new(f.copy.parent().unwrap().to_owned());
    let answer = copy_local_settings(&f.repo, &f.copy).await;
    drop(read_only);
    assert_eq!(answer, LocalCopy::Left("write_failed"));
    assert!(!f.copy.join(".claude").exists());
}

/// The names in `dir`, sorted.
fn names_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("the folder was not read: {e}"))
        .map(|entry| match entry {
            Ok(entry) => entry.file_name().to_string_lossy().into_owned(),
            Err(e) => panic!("an entry was not read: {e}"),
        })
        .collect();
    names.sort();
    names
}
