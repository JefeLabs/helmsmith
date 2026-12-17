//! The git of a unit's working copies: a copy made at exactly its place, on a new branch or
//! on one already there, each worktree's branch as the repository lists it, a copy's entry
//! found from the repository's side, and the folders of a unit. Git runs only in the test's
//! own repositories: the daemon's as `common::agent_files::World`'s stand-in.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::fs::{Mode, OFlags};
use smithagents_core::ids::WorkSessionId;
use smithagents_server::git::{
    add_worktree_on_branch, add_worktree_on_branch_with, create_worktree_at, list_worktrees,
    with_git_program, with_git_timeout, worktree_entry_of, Checkout, GitError,
};
use smithagents_server::paths::Paths;
use smithagents_server::store::UnitKey;

use common::agent_files::World;

/// The world of each test: `shop-web`, a repository on `main`, and two places for a copy of
/// it, neither made.
struct Fx {
    world: World,
    web: PathBuf,
    place: PathBuf,
    other_place: PathBuf,
}

async fn fx() -> Fx {
    common::sets::daemon_git();
    let world = World::new().await;
    let web = world.folder("shop-web");
    world.commit_all(&web);
    let place = world.root.join("worktrees/intent-x/worktree/shop-web");
    let other_place = world.root.join("worktrees/intent-y/worktree/shop-web");
    Fx {
        world,
        web,
        place,
        other_place,
    }
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize()
        .unwrap_or_else(|e| panic!("no canonical path: {e}"))
}

#[tokio::test]
async fn a_copy_is_made_at_exactly_its_place_on_a_new_branch() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        create_worktree_at(
            &web,
            &place,
            "intent/fix-login",
            "main",
            Checkout::Configured,
        )
        .await
        .unwrap();
        assert_eq!(
            world.git_in(&place, &["branch", "--show-current"]),
            "intent/fix-login"
        );
    })
    .await;
}

#[tokio::test]
async fn a_taken_place_makes_no_branch() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(place.join("note.txt"), "mine").unwrap();
        let e = create_worktree_at(
            &web,
            &place,
            "intent/fix-login",
            "main",
            Checkout::Configured,
        )
        .await
        .unwrap_err();
        assert!(matches!(e, GitError::WorktreeExists(_)), "{e:?}");
        assert_eq!(
            world.git_in(&web, &["branch", "--list", "intent/fix-login"]),
            ""
        );
    })
    .await;
}

#[tokio::test]
async fn an_existing_branch_is_checked_out_at_the_place() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        world.git_in(&web, &["branch", "intent/fix-login"]);
        add_worktree_on_branch(&web, &place, "intent/fix-login")
            .await
            .unwrap();
        assert_eq!(
            world.git_in(&place, &["branch", "--show-current"]),
            "intent/fix-login"
        );
    })
    .await;
}

#[tokio::test]
async fn a_branch_checked_out_elsewhere_is_branch_exists() {
    let Fx {
        world,
        web,
        place,
        other_place,
    } = fx().await;
    with_git_program(world.git.clone(), async {
        world.git_in(&web, &["branch", "intent/fix-login"]);
        add_worktree_on_branch(&web, &place, "intent/fix-login")
            .await
            .unwrap();
        let e = add_worktree_on_branch(&web, &other_place, "intent/fix-login")
            .await
            .unwrap_err();
        assert!(matches!(e, GitError::BranchExists(_)), "{e:?}");
    })
    .await;
}

#[tokio::test]
async fn the_list_gives_each_worktree_s_branch() {
    let Fx {
        world,
        web,
        place,
        other_place,
    } = fx().await;
    with_git_program(world.git.clone(), async {
        create_worktree_at(
            &web,
            &place,
            "intent/fix-login",
            "main",
            Checkout::Configured,
        )
        .await
        .unwrap();
        create_worktree_at(
            &web,
            &other_place,
            "intent/other",
            "main",
            Checkout::Configured,
        )
        .await
        .unwrap();
        world.git_in(&other_place, &["checkout", "-q", "--detach"]);
        let list = list_worktrees(&web).await.unwrap();
        let branch_at = |p: &Path| {
            list.iter()
                .find(|e| e.path == canonical(p))
                .unwrap()
                .branch
                .clone()
        };
        assert_eq!(branch_at(&place).as_deref(), Some("intent/fix-login"));
        assert_eq!(branch_at(&other_place), None);
    })
    .await;
}

#[tokio::test]
async fn a_copy_s_entry_is_found_from_the_repository_s_side() {
    let Fx {
        world,
        web,
        place,
        other_place,
    } = fx().await;
    with_git_program(world.git.clone(), async {
        // Two copies of web, both folders named shop-web: git names their entries shop-web
        // and shop-web1.
        create_worktree_at(&web, &place, "intent/a", "main", Checkout::Configured)
            .await
            .unwrap();
        create_worktree_at(&web, &other_place, "intent/b", "main", Checkout::Configured)
            .await
            .unwrap();
        let (first_entry, second) = (web.join(".git/worktrees/shop-web"), other_place.clone());
        assert_eq!(
            worktree_entry_of(&web, &place).await.unwrap().as_deref(),
            Some("shop-web")
        );
        assert_eq!(
            worktree_entry_of(&web, &second).await.unwrap().as_deref(),
            Some("shop-web1")
        );
        // The copy's own .git file rewritten to name the other entry changes nothing.
        std::fs::write(
            second.join(".git"),
            format!("gitdir: {}\n", first_entry.display()),
        )
        .unwrap();
        assert_eq!(
            worktree_entry_of(&web, &second).await.unwrap().as_deref(),
            Some("shop-web1")
        );
        assert_eq!(
            worktree_entry_of(&web, &world.folder("elsewhere"))
                .await
                .unwrap(),
            None
        );
    })
    .await;
}

#[tokio::test]
async fn a_copy_s_entry_is_found_where_git_writes_relative_paths() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        let at = place.display().to_string();
        world.git_in(
            &web,
            &[
                "-c",
                "worktree.useRelativePaths=true",
                "worktree",
                "add",
                "-q",
                "-b",
                "intent/fix-login",
                "--",
                &at,
                "main",
            ],
        );
        // The entry's line really is relative: a git that does not know the setting writes
        // an absolute one, which would test nothing here.
        let line = std::fs::read_to_string(web.join(".git/worktrees/shop-web/gitdir")).unwrap();
        assert!(!line.starts_with('/'), "{line}");
        assert_eq!(
            worktree_entry_of(&web, &place).await.unwrap().as_deref(),
            Some("shop-web")
        );
    })
    .await;
}

#[tokio::test]
async fn a_pipe_at_an_entry_s_gitdir_is_passed_over_at_once() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        create_worktree_at(&web, &place, "intent/a", "main", Checkout::Configured)
            .await
            .unwrap();
        let planted = web.join(".git/worktrees/planted");
        std::fs::create_dir_all(&planted).unwrap();
        let pipe = planted.join("gitdir");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        let _release = Release(pipe);
        // Every entry is read for a folder no entry names, the pipe's among them.
        let elsewhere = world.folder("elsewhere");
        for (copy, entry) in [(&place, Some("shop-web")), (&elsewhere, None)] {
            let found =
                tokio::time::timeout(Duration::from_secs(20), worktree_entry_of(&web, copy))
                    .await
                    .expect("the read waited on the pipe")
                    .unwrap();
            assert_eq!(found.as_deref(), entry);
        }
    })
    .await;
}

/// Opens the pipe for writing when dropped, so a read that waits on it ends.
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
async fn a_branch_only_on_a_remote_is_not_guessed() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        let at = web.display().to_string();
        world.git_in(&web, &["remote", "add", "origin", &at]);
        world.git_in(
            &web,
            &["update-ref", "refs/remotes/origin/intent/fix-login", "HEAD"],
        );
        let e = add_worktree_on_branch(&web, &place, "intent/fix-login")
            .await
            .unwrap_err();
        assert!(matches!(e, GitError::BranchMissing), "{e:?}");
        assert_nothing_made(&world, &web, &place).await;
    })
    .await;
}

#[tokio::test]
async fn a_tag_of_the_branch_s_name_is_not_checked_out() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        world.git_in(&web, &["tag", "intent/fix-login"]);
        let e = add_worktree_on_branch(&web, &place, "intent/fix-login")
            .await
            .unwrap_err();
        assert!(matches!(e, GitError::BranchMissing), "{e:?}");
        assert_nothing_made(&world, &web, &place).await;
    })
    .await;
}

#[tokio::test]
async fn a_copy_from_a_sandbox_in_a_repository_with_info_attributes_is_not_made() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    with_git_program(world.git.clone(), async {
        world.git_in(&web, &["branch", "intent/fix-login"]);
        let tip = world.git_in(&web, &["rev-parse", "intent/fix-login"]);
        // `--attr-source` does not cover the repository's own attributes file.
        let info = web.join(".git/info");
        std::fs::create_dir_all(&info).unwrap_or_else(|e| panic!("no info folder: {e}"));
        std::fs::write(info.join("attributes"), "* text\n")
            .unwrap_or_else(|e| panic!("no attributes file: {e}"));
        let branch = "intent/fix-login";
        let e = add_worktree_on_branch_with(&web, &place, branch, Checkout::FromSandbox)
            .await
            .err()
            .unwrap_or_else(|| panic!("the copy was made"));
        assert!(matches!(e, GitError::NotSafe), "{e:?}");
        assert!(!place.exists(), "a folder was left at the place");
        let listed = list_worktrees(&web)
            .await
            .unwrap_or_else(|e| panic!("no list of worktrees: {e}"));
        assert_eq!(listed.len(), 1, "{listed:?}");
        // The branch was there before, and stays as it was.
        assert_eq!(world.git_in(&web, &["rev-parse", "intent/fix-login"]), tip);
    })
    .await;
}

#[tokio::test]
async fn a_copy_from_a_sandbox_of_a_branch_checked_out_elsewhere_is_branch_exists() {
    let Fx {
        world,
        web,
        place,
        other_place,
    } = fx().await;
    with_git_program(world.git.clone(), async {
        world.git_in(&web, &["branch", "intent/fix-login"]);
        add_worktree_on_branch(&web, &place, "intent/fix-login")
            .await
            .unwrap_or_else(|e| panic!("the first copy was not made: {e}"));
        let branch = "intent/fix-login";
        let e = add_worktree_on_branch_with(&web, &other_place, branch, Checkout::FromSandbox)
            .await
            .err()
            .unwrap_or_else(|| panic!("the second copy was made"));
        assert!(matches!(e, GitError::BranchExists(_)), "{e:?}");
        assert!(!other_place.exists());
    })
    .await;
}

/// No folder at `place`, no worktree registered but the main one, and no local branch
/// `intent/fix-login`.
async fn assert_nothing_made(world: &World, web: &Path, place: &Path) {
    assert!(!place.exists(), "a folder was made at the place");
    let listed = list_worktrees(web)
        .await
        .unwrap_or_else(|e| panic!("no list of worktrees: {e}"));
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        world.git_in(web, &["branch", "--list", "intent/fix-login"]),
        ""
    );
}

#[tokio::test]
async fn a_checkout_that_outlasts_its_time_leaves_no_folder_and_keeps_the_branch() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    // git makes and registers the copy, then the stand-in outlasts the time.
    let git = world.stand_in_around("add", "", "sleep 30");
    timed_out_add_takes_back_the_place(&world, &git, &web, &place).await;
}

#[tokio::test]
async fn a_checkout_stopped_before_git_registers_it_leaves_no_folder() {
    let Fx {
        world, web, place, ..
    } = fx().await;
    // A part-made folder that git does not know yet, then the stand-in outlasts the time.
    let at = place.display();
    let git = world.stand_in_around(
        "add",
        &format!("mkdir -p '{at}' && printf 'x\\n' > '{at}/part.txt'; sleep 30"),
        "",
    );
    timed_out_add_takes_back_the_place(&world, &git, &web, &place).await;
}

/// `add_worktree_on_branch` of `intent/fix-login`, a branch with no commit of its own, with
/// `git` as the daemon's git and a few seconds' time: it times out, and nothing is left at
/// the place or registered, while the branch stays where it was.
async fn timed_out_add_takes_back_the_place(world: &World, git: &Path, web: &Path, place: &Path) {
    world.git_in(web, &["branch", "intent/fix-login"]);
    let tip = world.git_in(web, &["rev-parse", "intent/fix-login"]);
    let added = with_git_program(
        git.to_path_buf(),
        with_git_timeout(
            Duration::from_secs(5),
            add_worktree_on_branch(web, place, "intent/fix-login"),
        ),
    )
    .await;
    assert!(matches!(added, Err(GitError::TimedOut)), "{added:?}");
    assert!(!place.exists(), "the place still holds a folder");
    let listed = with_git_program(world.git.clone(), list_worktrees(web))
        .await
        .unwrap_or_else(|e| panic!("no list of worktrees: {e}"));
    assert!(listed.iter().all(|e| e.path != place), "{listed:?}");
    let now = world.git_in(
        web,
        &[
            "branch",
            "--list",
            "--format=%(objectname)",
            "intent/fix-login",
        ],
    );
    assert_eq!(now, tip, "the branch was not kept as it was");
}

#[test]
fn a_unit_s_folders_are_under_worktrees() {
    let paths = Paths {
        home: PathBuf::from("/path/to/home"),
    };
    let ws = WorkSessionId::new();
    let unit = UnitKey::Session(ws);
    assert_eq!(
        paths.unit_dir(&unit),
        PathBuf::from(format!("/path/to/home/worktrees/session-{ws}"))
    );
    assert_eq!(
        paths.unit_worktree_dir(&unit),
        PathBuf::from(format!("/path/to/home/worktrees/session-{ws}/worktree"))
    );
}
