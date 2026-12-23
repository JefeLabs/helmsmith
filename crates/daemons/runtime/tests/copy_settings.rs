//! A repository's local Claude Code settings copied into a working copy just made of it: only
//! a regular file of at most `SETTINGS_FILE_MAX` bytes, never through a link, never over a
//! file, and only where git ignores it in the copy, so it never shows as a change. The
//! daemon's git runs through `common::sets::daemon_git`'s wrapper, so no configuration of
//! this computer reaches it; the test's own git through `common::scratch_git`.
//!
//! Then the other copies' deny rules a turn gathers (`gather_deny`), read the same way from
//! scratch folders, with no git.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::scratch_git;
use common::sets::{daemon_git, ReadOnly};
use helmsmith_runtime::copy_settings::{
    copy_local_settings, gather_deny, settings_hash, Gathered, LocalCopy, OtherCopy,
    LOCAL_SETTINGS, PROJECT_SETTINGS, SETTINGS_FILE_MAX,
};
use helmsmith_runtime::working_copies::deny::{DENY_RULES_MAX, DENY_RULE_MAX_CHARS};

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
    let LocalCopy::Copied(hash) = copy_local_settings(&f.repo, &f.copy).await else {
        panic!("not copied");
    };
    let target = f.copy.join(LOCAL_SETTINGS);
    assert_eq!(std::fs::read(&target).unwrap(), RULE);
    // The hash a working copy's row records is of what was written.
    let expected: [u8; 32] = sha2::Digest::finalize(sha2::Digest::chain_update(
        <sha2::Sha256 as sha2::Digest>::new(),
        RULE,
    ))
    .into();
    assert_eq!(hash, expected);
    assert_eq!(settings_hash(&hash).len(), 64);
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
    let home = helmsmith_runtime::git::program_file()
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
    assert!(matches!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Copied(_)
    ));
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
    assert!(matches!(
        copy_local_settings(&f.repo, &f.copy).await,
        LocalCopy::Copied(_)
    ));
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
fn names_in(dir: &Path) -> Vec<String> {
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

/// A folder under `tmp` named `name` whose `.claude/settings.json` holds `deny` as its rules.
fn copy_with(tmp: &Path, name: &str, deny: &[&str]) -> PathBuf {
    let dir = tmp.join(name);
    std::fs::create_dir_all(dir.join(".claude")).unwrap_or_else(|e| panic!("no folder: {e}"));
    std::fs::write(
        dir.join(PROJECT_SETTINGS),
        serde_json::json!({"permissions": {"deny": deny}}).to_string(),
    )
    .unwrap_or_else(|e| panic!("no settings file: {e}"));
    std::fs::canonicalize(&dir).unwrap_or_else(|e| panic!("no canonical folder: {e}"))
}

fn other(name: &str, copy: &Path, repository: Option<&Path>) -> OtherCopy {
    OtherCopy {
        name: name.to_owned(),
        copy: copy.to_owned(),
        repository: repository.map(Path::to_owned),
    }
}

#[tokio::test]
async fn gathering_keeps_order_and_drops_repeats() {
    let tmp = tempfile::TempDir::new().unwrap();
    let a = copy_with(tmp.path(), "a", &["Bash(x)", "Read(./a)"]);
    let ra = copy_with(tmp.path(), "ra", &[]);
    std::fs::write(
        ra.join(LOCAL_SETTINGS),
        r#"{"permissions":{"deny":["Bash(x)","Edit(/b)"]}}"#,
    )
    .unwrap();
    let b = copy_with(tmp.path(), "b", &["Bash(y)"]);
    let got = gather_deny(&[other("a", &a, Some(&ra)), other("b", &b, None)]).await;
    assert_eq!(
        got.deny,
        [
            "Bash(x)".to_owned(),
            format!("Read(/{}/a)", a.display()),
            format!("Edit(/{}/b)", a.display()),
            "Bash(y)".to_owned(),
        ]
    );
    assert_eq!(
        (
            got.files_left,
            got.rules_left,
            got.unread.len(),
            got.partial.len()
        ),
        (0, 0, 0, 0)
    );
}

#[tokio::test]
async fn a_rule_that_is_not_well_formed_is_left_and_its_copy_named() {
    let tmp = tempfile::TempDir::new().unwrap();
    let odd = copy_with(tmp.path(), "odd", &["Bash((", "Bash(ok)", "Read(a\nb)"]);
    let fine = copy_with(tmp.path(), "fine", &["Bash(fine)"]);
    let got = gather_deny(&[other("odd", &odd, None), other("fine", &fine, None)]).await;
    assert_eq!(got.deny, ["Bash(ok)", "Bash(fine)"]);
    assert_eq!((got.files_left, got.rules_left), (0, 2));
    assert_eq!(got.partial, ["odd"]);
    assert!(got.unread.is_empty());
}

#[tokio::test]
async fn a_rule_made_too_long_by_its_copy_s_folder_is_left() {
    let tmp = tempfile::TempDir::new().unwrap();
    // 998 characters as written: well formed; made absolute to a folder of more than 26
    // characters, it passes 1,024 and is left whole, counted once.
    let long = format!("Read(./{})", "y".repeat(990));
    let deep = copy_with(
        tmp.path(),
        "a-copy-whose-folder-is-deep-enough",
        &[long.as_str(), "Read(./ok)"],
    );
    assert!(deep.to_string_lossy().chars().count() > 26);
    let got = gather_deny(&[other("deep", &deep, None)]).await;
    assert_eq!(got.deny, [format!("Read(/{}/ok)", deep.display())]);
    assert_eq!(got.rules_left, 1);
    assert_eq!(got.partial, ["deep"]);
}

#[tokio::test]
async fn gathering_keeps_within_its_three_bounds() {
    let tmp = tempfile::TempDir::new().unwrap();
    let many: Vec<String> = (0..=DENY_RULES_MAX)
        .map(|n| format!("Bash(c{n})"))
        .collect();
    let many = copy_with(
        tmp.path(),
        "many",
        &many.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let got = gather_deny(&[other("many", &many, None)]).await;
    assert_eq!((got.deny.len(), got.rules_left), (DENY_RULES_MAX, 1));
    assert_eq!(got.partial, ["many"]);

    let long = format!("Bash({})", "x".repeat(DENY_RULE_MAX_CHARS));
    let long = copy_with(tmp.path(), "long", &[long.as_str(), "Bash(short)"]);
    let got = gather_deny(&[other("long", &long, None)]).await;
    assert_eq!(
        (got.deny, got.rules_left),
        (vec!["Bash(short)".to_owned()], 1)
    );
    assert_eq!(got.partial, ["long"]);

    // 200 rules of 1,000 bytes each (`Bash(`, three digits, 991 `w`, `)`): 131 fit in
    // 128 KiB (131,000 bytes of 131,072), the other 69 are left.
    let wide: Vec<String> = (0..200)
        .map(|n| format!("Bash({n:03}{})", "w".repeat(991)))
        .collect();
    let wide = copy_with(
        tmp.path(),
        "wide",
        &wide.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let got = gather_deny(&[other("wide", &wide, None)]).await;
    assert_eq!((got.deny.len(), got.rules_left), (131, 69));
    assert_eq!(got.partial, ["wide"]);
}

#[tokio::test]
async fn a_file_that_cannot_be_read_as_settings_is_counted_and_named() {
    let tmp = tempfile::TempDir::new().unwrap();
    // A linked settings.json.
    let linked = copy_with(tmp.path(), "linked", &[]);
    std::fs::remove_file(linked.join(PROJECT_SETTINGS)).unwrap();
    std::os::unix::fs::symlink(
        tmp.path().join("nowhere.json"),
        linked.join(PROJECT_SETTINGS),
    )
    .unwrap();
    // A local file past the bound, its copy holding no settings file.
    let large = copy_with(tmp.path(), "large", &[]);
    std::fs::remove_file(large.join(PROJECT_SETTINGS)).unwrap();
    let large_repo = copy_with(tmp.path(), "large-repo", &[]);
    let big = usize::try_from(SETTINGS_FILE_MAX).unwrap() + 1;
    std::fs::write(large_repo.join(LOCAL_SETTINGS), vec![b' '; big]).unwrap();
    // A `.claude` that is a link.
    let claude_link = tmp.path().join("claude-link");
    std::fs::create_dir(&claude_link).unwrap();
    std::os::unix::fs::symlink(large_repo.join(".claude"), claude_link.join(".claude")).unwrap();
    let claude_link = std::fs::canonicalize(&claude_link).unwrap();
    // Not JSON.
    let broken = copy_with(tmp.path(), "broken", &[]);
    std::fs::write(broken.join(PROJECT_SETTINGS), "not json").unwrap();
    // A copy whose rules are fine, last.
    let fine = copy_with(tmp.path(), "fine", &["Bash(ok)"]);

    let got = gather_deny(&[
        other("linked", &linked, None),
        other("large", &large, Some(&large_repo)),
        other("claude-link", &claude_link, None),
        other("broken", &broken, None),
        other("fine", &fine, None),
    ])
    .await;

    assert_eq!(got.deny, ["Bash(ok)"]);
    assert_eq!(got.files_left, 4);
    assert_eq!(got.unread, ["linked", "large", "claude-link", "broken"]);
    assert!(got.partial.is_empty());
    // Absent files are nothing to say.
    let bare = tmp.path().join("bare");
    std::fs::create_dir(&bare).unwrap();
    let got = gather_deny(&[other("bare", &bare, Some(&bare))]).await;
    assert_eq!((got.files_left, got.unread.len()), (0, 0));
}

#[tokio::test]
async fn a_copy_one_of_whose_files_is_read_is_named_partial_not_unread() {
    let tmp = tempfile::TempDir::new().unwrap();
    // The copy's own file is read; its repository's local file is not JSON.
    let api = copy_with(tmp.path(), "api", &["Bash(ok)"]);
    let api_repo = copy_with(tmp.path(), "api-repo", &[]);
    std::fs::write(api_repo.join(LOCAL_SETTINGS), "not json").unwrap();
    // The copy's own file is read and holds no rule; its repository's local file is a link.
    let web = copy_with(tmp.path(), "web", &[]);
    let web_repo = copy_with(tmp.path(), "web-repo", &[]);
    std::os::unix::fs::symlink(
        tmp.path().join("nowhere.json"),
        web_repo.join(LOCAL_SETTINGS),
    )
    .unwrap();

    let got = gather_deny(&[
        other("api", &api, Some(&api_repo)),
        other("web", &web, Some(&web_repo)),
    ])
    .await;

    assert_eq!(got.deny, ["Bash(ok)"]);
    assert_eq!((got.files_left, got.rules_left), (2, 0));
    assert!(got.unread.is_empty(), "{:?}", got.unread);
    assert_eq!(got.partial, ["api", "web"]);
}

#[tokio::test]
async fn a_copy_none_of_whose_files_is_read_is_named_unread() {
    let tmp = tempfile::TempDir::new().unwrap();
    // The copy holds no settings file; its repository's local file is not JSON.
    let api = tmp.path().join("api");
    std::fs::create_dir(&api).unwrap();
    let api = std::fs::canonicalize(&api).unwrap();
    let api_repo = copy_with(tmp.path(), "api-repo", &[]);
    std::fs::write(api_repo.join(LOCAL_SETTINGS), "not json").unwrap();

    let got = gather_deny(&[other("api", &api, Some(&api_repo))]).await;

    assert!(got.deny.is_empty());
    assert_eq!(got.files_left, 1);
    assert_eq!(got.unread, ["api"]);
    assert!(got.partial.is_empty());
}

#[test]
fn a_gathering_prints_its_counts_only() {
    let got = Gathered {
        deny: vec!["Read(//path/to/shop-api/secret-rule)".to_owned()],
        files_left: 2,
        rules_left: 3,
        unread: vec!["shop-api".to_owned()],
        partial: vec!["shop-docs".to_owned(), "shop-ops".to_owned()],
    };
    let printed = format!("{got:?}");
    for word in [
        "secret-rule",
        "/path/to",
        "shop-api",
        "shop-docs",
        "shop-ops",
    ] {
        assert!(!printed.contains(word), "{printed}");
    }
    assert_eq!(
        printed,
        "Gathered { deny: 1, files_left: 2, rules_left: 3, unread: 1, partial: 2 }"
    );
}
