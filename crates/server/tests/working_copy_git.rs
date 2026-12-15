//! The git of a unit's working copies: a copy made at exactly its place, on a new branch or
//! on one already there, each worktree's branch as the repository lists it, a copy's entry
//! found from the repository's side, and the folders of a unit. Git runs only in the test's
//! own repositories: the daemon's as `common::agent_files::World`'s stand-in.

mod common;

use std::path::{Path, PathBuf};

use smithagents_core::ids::WorkSessionId;
use smithagents_server::git::{
    add_worktree_on_branch, create_worktree_at, list_worktrees, with_git_program,
    worktree_entry_of, Checkout, GitError,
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
        assert_eq!(
            worktree_entry_of(&web, &place).await.unwrap().as_deref(),
            Some("shop-web")
        );
    })
    .await;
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
