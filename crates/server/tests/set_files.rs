//! Files and Changed files of an agent with working copies of two repositories: the folder
//! that holds the copies is listed with no git, a copy's folder leaves out what that copy's
//! git ignores, and every copy's changes are read at once, each within its own time, so the
//! others are still answered beside a slow copy, a gone one or one git cannot read; git that
//! is not installed still refuses the whole answer. Git runs only in the test's own
//! repositories: the daemon's as `common::agent_files::World`'s stand-in, else as
//! `common::sets::daemon_git` makes it.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use serde_json::json;
use smithagents_core::agent::{Agent, Repo};
use smithagents_core::ids::{AgentId, WorkSessionId, WorkingCopyId};
use smithagents_core::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
use smithagents_server::copy_settings::{copy_local_settings, LocalCopy};
use smithagents_server::git::with_git_timeout;
use smithagents_server::store::NewCopy;

use common::agent_files::{changes, files, mkdir, names, paths as paths_of, refusal, write, World};
use common::agent_row;

/// The agent's branch, each copy's.
const BRANCH: &str = "agent/mercury-1a2b3c4d";

/// The world of each test: `shop-web` and `shop-api`, each a repository on `main`, and an
/// agent of a session whose `worktree/` folder holds a copy of each on the agent's branch,
/// `shop-web` first.
struct Fx {
    world: World,
    agent: Agent,
    /// The session's `worktree/` folder, the agent's folder.
    worktree: PathBuf,
    web_copy: PathBuf,
    api_copy: PathBuf,
}

async fn fx() -> Fx {
    common::sets::daemon_git();
    let world = World::new().await;
    let session = WorkSessionId::new();
    let worktree = world
        .root
        .join(format!("worktrees/session-{session}/worktree"));
    let (web, web_row) = copy_of(&world, &worktree, "shop-web", 0).await;
    let (_, api_row) = copy_of(&world, &worktree, "shop-api", 1).await;
    let (web_copy, api_copy) = (worktree.join("shop-web"), worktree.join("shop-api"));
    let agent = Agent {
        has_set: true,
        work_session_id: Some(session),
        worktree_path: worktree.clone(),
        ..agent_row(&web, None)
    };
    world
        .store
        .insert_agent_with_copies(&agent, None, &[web_row, api_row], &[])
        .await
        .unwrap_or_else(|e| panic!("the agent and its copies were not stored: {e:?}"));
    Fx {
        world,
        agent,
        worktree,
        web_copy,
        api_copy,
    }
}

/// [`fx`], with a closed Strands Box agent's row in the same session: its unit is guarded.
async fn fx_guarded() -> Fx {
    let fx = fx().await;
    let boxed = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        }),
        ..fx.agent.clone()
    };
    let boxed = Agent {
        id: AgentId::new(),
        ..boxed
    };
    fx.world
        .store
        .insert_agent(&boxed)
        .await
        .unwrap_or_else(|e| panic!("the boxed agent was not stored: {e:?}"));
    fx.world
        .store
        .close_agent(boxed.id, Utc::now())
        .await
        .unwrap_or_else(|e| panic!("the boxed agent was not closed: {e:?}"));
    fx
}

/// Plants a filter and a diff driver named `canary` in shop-api: its repository's
/// configuration defines both as a stand-in that writes the returned marker and passes its
/// input through; the attributes that choose them are in the copy's `.gitattributes`, or in
/// the repository's `info/attributes` when `in_info`; a tracked file of the copy is changed.
fn plant_canary(fx: &Fx, in_info: bool) -> PathBuf {
    let w = &fx.world;
    write(&fx.api_copy, "tracked.txt", "one\n");
    w.git_in(&fx.api_copy, &["add", "tracked.txt"]);
    w.git_in(&fx.api_copy, &["commit", "-q", "-m", "tracked"]);
    let marker = w.root.join("canary-ran");
    let script = smithagents_test_support::shell_script(
        &w.root.join("canary"),
        &format!("touch '{}'\ncat", marker.display()),
    );
    let script = script
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    for key in [
        "filter.canary.clean",
        "filter.canary.smudge",
        "diff.canary.textconv",
    ] {
        w.git_in(&fx.api_copy, &["config", key, script]);
    }
    let common = PathBuf::from(w.git_in(
        &fx.api_copy,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    if in_info {
        write(
            &common.join("info"),
            "attributes",
            "* filter=canary diff=canary\n",
        );
    } else {
        write(
            &fx.api_copy,
            ".gitattributes",
            "* filter=canary diff=canary\n",
        );
    }
    write(&fx.api_copy, "tracked.txt", "two\n");
    marker
}

/// The repository `<root>/<name>` on `main`, stored, and its copy `<worktree>/<name>` made by
/// git on a new branch, as the row that stores it at place `ord` with base `main`.
async fn copy_of(world: &World, worktree: &Path, name: &str, ord: i64) -> (Repo, NewCopy) {
    let dir = world.folder(name);
    world.commit_all(&dir);
    let copy = worktree.join(name);
    let place = copy
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    world.git_in(&dir, &["worktree", "add", "-q", "-b", BRANCH, place]);
    let repo = world.repo(&dir, true).await;
    let row = NewCopy {
        id: WorkingCopyId::new(),
        repo_id: repo.id,
        name: name.into(),
        path: Some(copy),
        branch: BRANCH.into(),
        base: "main".into(),
        git_entry: None,
        ord,
    };
    (repo, row)
}

/// The number of git commands the world's stand-in ran so far.
fn calls(world: &World) -> usize {
    std::fs::read_to_string(world.git_dir.join("calls"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[tokio::test]
async fn a_link_in_a_copy_s_place_is_unreadable_and_never_read_through() {
    let Fx {
        world,
        agent,
        web_copy,
        api_copy,
        ..
    } = fx().await;
    write(&web_copy, "a.txt", "changed");
    // shop-api's copy, with a change, moved out of the agent's folder, and a link to it in its
    // place (the test's own scratch copy).
    let elsewhere = world.root.join("shop-api-elsewhere");
    std::fs::rename(&api_copy, &elsewhere).unwrap();
    write(&elsewhere, "b.rs", "new");
    std::os::unix::fs::symlink(&elsewhere, &api_copy).unwrap();

    let (status, body) = world.get(&changes(agent.id)).await;

    assert_eq!(status, 200, "{body}");
    let (web, api) = (&body["copies"][0], &body["copies"][1]);
    assert_eq!(
        (web["state"].as_str(), paths_of(web)),
        (Some("read"), vec!["a.txt".to_owned()])
    );
    assert_eq!(
        (api["name"].as_str(), api["state"].as_str()),
        (Some("shop-api"), Some("unreadable")),
        "{body}"
    );
    assert_eq!(api["files"], json!([]), "{body}");
    // With shop-web gone as well, a read runs no git at all: none ran through the link.
    std::fs::remove_dir_all(&web_copy).unwrap(); // the test's own scratch copy
    let before = calls(&world);
    let (status, body) = world.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][1]["state"], "unreadable", "{body}");
    assert_eq!(calls(&world), before, "git ran through the link");
}

#[tokio::test]
async fn an_agent_without_a_set_in_a_folder_registered_through_a_link_is_still_read() {
    let Fx { world, .. } = fx().await;
    let docs = world.folder("shop-docs");
    world.commit_all(&docs);
    let link = world.root.join("shop-docs-link");
    std::os::unix::fs::symlink(&docs, &link).unwrap();
    let lone = world.agent(&link, true).await; // World's own row: no set
    write(&docs, "c.txt", "changed");

    let (status, body) = world.get(&changes(lone.id)).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][0]["state"], "read", "{body}");
    assert_eq!(paths_of(&body["copies"][0]), ["c.txt"]);
}

#[tokio::test]
async fn the_untracked_files_of_two_copies_are_read_from_half_the_answer_s_bytes_each() {
    let Fx {
        world,
        agent,
        web_copy,
        ..
    } = fx().await;
    // Two files of shop-web as large as one file may be read, 16 MiB each: together half of
    // the answer's 64 MiB, all of shop-web's share. A third, small, is past it.
    let line = "an untracked line of the test's own\n";
    let full = line.repeat(16 * 1024 * 1024 / line.len());
    let sixteen_mib = format!("{full}{}", "x".repeat(16 * 1024 * 1024 - full.len()));
    write(&web_copy, "a1.txt", &sixteen_mib);
    write(&web_copy, "a2.txt", &sixteen_mib);
    write(&web_copy, "a3.txt", "one line\n");

    let (status, body) = world.get(&changes(agent.id)).await;

    assert_eq!(status, 200, "{body}");
    let web = &body["copies"][0];
    assert_eq!(paths_of(web), ["a1.txt", "a2.txt", "a3.txt"]);
    let added: Vec<&serde_json::Value> = (0..3).map(|i| &web["files"][i]["added"]).collect();
    assert!(added[0].is_u64() && added[1].is_u64(), "{added:?}");
    assert_eq!(*added[2], serde_json::Value::Null, "past the copy's share");
}

#[tokio::test]
async fn files_lists_the_root_without_git() {
    let Fx {
        world,
        agent,
        worktree,
        ..
    } = fx().await;
    std::fs::write(worktree.join("notes.txt"), "the agent's").unwrap();

    let (status, listing) = world.get(&files(agent.id, "")).await;

    assert_eq!(status, 200, "{listing}");
    assert_eq!(names(&listing), ["shop-api", "shop-web", "notes.txt"]);
    assert!(
        !world.git_dir.join("calls").exists(),
        "no git ran for the root"
    );
}

#[tokio::test]
async fn files_below_a_copy_leaves_out_what_it_ignores() {
    let Fx {
        world,
        agent,
        web_copy,
        ..
    } = fx().await;
    write(&web_copy, ".gitignore", "target/\n");
    mkdir(&web_copy, "target");
    mkdir(&web_copy, "src");

    let (status, listing) = world.get(&files(agent.id, "shop-web")).await;

    assert_eq!(status, 200, "{listing}");
    assert_eq!(names(&listing), ["src", ".gitignore"]);
}

#[tokio::test]
async fn files_beside_the_copies_are_listed_without_git() {
    let Fx {
        world,
        agent,
        worktree,
        ..
    } = fx().await;
    let notes = mkdir(&worktree, "notes");
    write(&notes, "todo.txt", "the agent's");

    let (status, listing) = world.get(&files(agent.id, "notes")).await;

    assert_eq!(status, 200, "{listing}");
    assert_eq!(names(&listing), ["todo.txt"]);
    assert!(
        !world.git_dir.join("calls").exists(),
        "no git ran outside the copies"
    );
}

#[tokio::test]
async fn changes_answers_each_copy_in_the_set_s_order() {
    let Fx {
        world,
        agent,
        web_copy,
        api_copy,
        ..
    } = fx().await;
    write(&web_copy, "a.txt", "changed");
    write(&api_copy, "b.rs", "new");

    let (status, body) = world.get(&changes(agent.id)).await;

    assert_eq!(status, 200, "{body}");
    let copies = body["copies"].as_array().unwrap();
    assert_eq!(
        (copies[0]["name"].as_str(), copies[1]["name"].as_str()),
        (Some("shop-web"), Some("shop-api"))
    );
    assert_eq!(paths_of(&copies[0]), ["a.txt"]);
    assert_eq!(paths_of(&copies[1]), ["b.rs"]);
    assert!(
        copies
            .iter()
            .all(|c| c["state"] == "read" && c["base"] == "main"),
        "{body}"
    );
}

#[tokio::test]
async fn a_slow_copy_times_out_and_the_others_are_answered() {
    let Fx { world, agent, .. } = fx().await;
    // shop-api is held with World's `slow` file: a stand-in that, in shop-api's copy only,
    // waits before `git merge-base` while the file is there (30 s at most), always past the
    // 15 s each copy is given here. Those 15 s are also shop-web's whole read, so a loaded
    // machine still reads it in time, and the whole answer comes well within 25 s, never
    // waiting for the held git. The test removes the file once answered, so the held git
    // ends.
    let slow = world.git_dir.join("slow");
    std::fs::write(&slow, "").unwrap();
    let wait = format!(
        "case \"$PWD\" in */shop-api) n=0; while [ -e '{}' ] && [ \"$n\" -lt 600 ]; \
         do sleep 0.05; n=$((n + 1)); done ;; esac",
        slow.display()
    );
    let held = world.stand_in_around("merge-base", &wait, "");

    let answer = tokio::time::timeout(
        Duration::from_secs(25),
        with_git_timeout(
            Duration::from_secs(15),
            world.get_with(&held, &changes(agent.id)),
        ),
    )
    .await;
    std::fs::remove_file(&slow).unwrap();
    let (status, body) = answer.unwrap_or_else(|_| panic!("no answer within 25 s"));

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][0]["state"], "read", "{body}");
    assert_eq!(body["copies"][1]["state"], "timed_out", "{body}");
    assert_eq!(body["copies"][1]["files"], json!([]), "{body}");
}

#[tokio::test]
async fn a_gone_copy_is_gone_and_runs_no_git() {
    let Fx {
        world,
        agent,
        web_copy,
        api_copy,
        ..
    } = fx().await;
    std::fs::remove_dir_all(&api_copy).unwrap(); // the test's own scratch copy

    let (status, body) = world.get(&changes(agent.id)).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][1]["state"], "gone", "{body}");
    assert_eq!(body["copies"][0]["state"], "read", "{body}");
    // With both copies gone, a read adds no line to the stand-in's `<git_dir>/calls`.
    let before = calls(&world);
    std::fs::remove_dir_all(&web_copy).unwrap();
    let (status, body) = world.get(&changes(agent.id)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (
            body["copies"][0]["state"].as_str(),
            body["copies"][1]["state"].as_str()
        ),
        (Some("gone"), Some("gone"))
    );
    assert_eq!(calls(&world), before, "no git ran for a gone copy");
}

/// The changes of `fx`'s agent once shop-web has `a.txt` changed and `break_api` has made
/// shop-api's copy, still there, one git cannot read: shop-api is `unreadable` with no files,
/// and shop-web is read with its change.
async fn unreadable_beside_a_read_copy(fx: Fx, break_api: impl FnOnce(&Fx)) {
    write(&fx.web_copy, "a.txt", "changed");
    break_api(&fx);
    assert!(fx.api_copy.is_dir(), "shop-api's copy is still there");

    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;

    assert_eq!(status, 200, "{body}");
    let (web, api) = (&body["copies"][0], &body["copies"][1]);
    assert_eq!(
        (web["name"].as_str(), web["state"].as_str()),
        (Some("shop-web"), Some("read"))
    );
    assert_eq!(paths_of(web), ["a.txt"]);
    assert_eq!(
        (api["name"].as_str(), api["state"].as_str()),
        (Some("shop-api"), Some("unreadable"))
    );
    assert_eq!(
        (&api["files"], &api["truncated"]),
        (&json!([]), &json!(false))
    );
}

#[tokio::test]
async fn a_copy_without_its_git_file_is_unreadable_and_the_other_is_read() {
    unreadable_beside_a_read_copy(fx().await, |fx| {
        // The test's own scratch copy.
        std::fs::remove_file(fx.api_copy.join(".git")).unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_copy_whose_repository_moved_away_is_unreadable_and_the_other_is_read() {
    unreadable_beside_a_read_copy(fx().await, |fx| {
        // The copy's `.git` file now names a place that is not there.
        let repo = fx.world.root.join("shop-api");
        std::fs::rename(&repo, fx.world.root.join("shop-api-moved")).unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_copy_without_its_git_file_never_reads_a_repository_above_it() {
    unreadable_beside_a_read_copy(fx().await, |fx| {
        // A repository right above the copies (as a home folder kept in git would be): git,
        // looking upward from a copy with no `.git` of its own, would read its changes as the
        // copy's.
        fx.world.git_in(&fx.worktree, &["init", "-q", "-b", "main"]);
        fx.world.git_in(
            &fx.worktree,
            &["commit", "-q", "--allow-empty", "-m", "above"],
        );
        write(&fx.api_copy, "b.rs", "new");
        // The test's own scratch copy.
        std::fs::remove_file(fx.api_copy.join(".git")).unwrap();
    })
    .await;
}

#[tokio::test]
async fn files_of_a_copy_without_its_git_file_never_take_the_ignores_above_it() {
    let Fx {
        world,
        agent,
        worktree,
        web_copy,
        api_copy,
    } = fx().await;
    // Below a copy's folder, git still finds that copy's repository, and its ignores.
    write(&web_copy, ".gitignore", "*.log\n");
    let src = mkdir(&web_copy, "src");
    write(&src, "main.rs", "");
    write(&src, "debug.log", "");
    let (status, listing) = world.get(&files(agent.id, "shop-web/src")).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(names(&listing), ["main.rs"]);
    // shop-api without its `.git` file (the test's own scratch copy): git cannot read it.
    mkdir(&api_copy, "src");
    mkdir(&api_copy, "target");
    std::fs::remove_file(api_copy.join(".git")).unwrap();
    let alone = refusal(world.get(&files(agent.id, "shop-api")).await);
    assert_eq!(alone, (500, "git_error".to_owned()));

    // A repository right above it, whose rules would leave `target` out, changes nothing.
    write(&worktree, ".gitignore", "target/\n");
    world.git_in(&worktree, &["init", "-q", "-b", "main"]);
    let (status, listing) = world.get(&files(agent.id, "shop-api")).await;

    assert_eq!(refusal((status, listing.clone())), alone, "{listing}");
}

#[tokio::test]
async fn an_agent_s_own_folder_without_its_git_never_reads_a_repository_above_it() {
    let Fx { world, .. } = fx().await;
    let docs = world.folder("shop-docs");
    world.commit_all(&docs);
    let lone = world.agent(&docs, true).await; // World's own row: no set
    mkdir(&docs, "target");
    write(&docs, "c.txt", "new");
    // The test's own scratch repository loses its git folder.
    std::fs::remove_dir_all(docs.join(".git")).unwrap();
    // A repository right above the agent's folder, whose rules would leave `target` out.
    write(&world.root, ".gitignore", "target/\n");
    world.git_in(&world.root, &["init", "-q", "-b", "main"]);
    world.git_in(
        &world.root,
        &["commit", "-q", "--allow-empty", "-m", "above"],
    );

    let (status, body) = world.get(&changes(lone.id)).await;
    let (files_status, listing) = world.get(&files(lone.id, "")).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (
            body["copies"][0]["state"].as_str(),
            &body["copies"][0]["files"]
        ),
        (Some("unreadable"), &json!([])),
        "{body}"
    );
    assert_eq!(
        refusal((files_status, listing.clone())),
        (500, "git_error".to_owned()),
        "{listing}"
    );
}

// It records git as missing for the whole process, which only `GET /v1/health` reads: keep it
// out of a test binary that asserts `installed_as_last_found`.
#[tokio::test]
async fn git_not_installed_still_refuses_the_whole_answer() {
    let Fx { world, agent, .. } = fx().await;
    let missing = world.git_dir.join("no-git"); // nothing is there

    let answer = world.get_with(&missing, &changes(agent.id)).await;

    assert_eq!(refusal(answer), (400, "git_not_installed".to_owned()));
}

#[tokio::test]
async fn an_agent_without_a_set_answers_its_one_copy_as_before() {
    let Fx { world, .. } = fx().await;
    let docs = world.folder("shop-docs");
    world.commit_all(&docs);
    let lone = world.agent(&docs, true).await; // World's own row: no set
    write(&lone.worktree_path, "c.txt", "changed");

    let (status, body) = world.get(&changes(lone.id)).await;

    assert_eq!(status, 200, "{body}");
    let copies = body["copies"].as_array().unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(
        (copies[0]["name"].as_str(), copies[0]["state"].as_str()),
        (Some("shop-docs"), Some("read"))
    );
    assert_eq!(paths_of(&copies[0]), ["c.txt"]);
}

#[tokio::test]
async fn a_copied_local_settings_file_is_no_change() {
    let fx = fx().await;
    // shop-web's repository ignores the file through its `info/exclude`, which git reads from
    // the common folder for every worktree, so nothing is committed; its folder holds one.
    let web_repo = fx.world.folder("shop-web");
    write(
        &mkdir(&web_repo, ".git/info"),
        "exclude",
        ".claude/settings.local.json\n",
    );
    write(
        &mkdir(&web_repo, ".claude"),
        "settings.local.json",
        r#"{"permissions":{"deny":[]}}"#,
    );
    assert_eq!(
        copy_local_settings(&web_repo, &fx.web_copy).await,
        LocalCopy::Copied
    );
    let (world, agent) = (&fx.world, &fx.agent);
    let (status, body) = world.get(&changes(agent.id)).await;
    assert_eq!(status, 200);
    assert!(
        body["copies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["files"].as_array().unwrap().is_empty()),
        "{body}"
    );
}

#[tokio::test]
async fn a_driver_planted_through_a_copy_s_attributes_never_runs_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, false);
    let (status, _) = fx.world.get(&files(fx.agent.id, "")).await;
    assert_eq!(status, 200);
    let (status, _) = fx.world.get(&files(fx.agent.id, "shop-api")).await;
    assert_eq!(status, 200);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    let api = &body["copies"][1];
    assert_eq!(api["name"], "shop-api");
    assert!(paths_of(api).contains(&"tracked.txt".to_owned()), "{body}");
    assert!(!marker.exists(), "the planted driver ran");
}

#[tokio::test]
async fn the_same_driver_runs_in_an_unguarded_unit() {
    let fx = fx().await;
    let marker = plant_canary(&fx, false);
    let (status, _) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert!(
        marker.exists(),
        "the control: the driver runs where nothing guards it"
    );
}

#[tokio::test]
async fn a_driver_planted_through_staged_attributes_never_runs_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, false);
    // Staged, the attributes are in the index too; staging runs the driver once, here.
    fx.world.git_in(&fx.api_copy, &["add", ".gitattributes"]);
    let _ = std::fs::remove_file(&marker);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][1]["name"], "shop-api");
    assert!(
        paths_of(&body["copies"][1]).contains(&"tracked.txt".to_owned()),
        "{body}"
    );
    assert!(
        !marker.exists(),
        "the planted driver ran from the index's attributes"
    );
}

#[tokio::test]
async fn a_planted_info_attributes_makes_the_copy_unreadable_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, true);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][0]["name"], "shop-web");
    assert_ne!(body["copies"][0]["state"], "unreadable", "{body}");
    assert_eq!(body["copies"][1]["state"], "unreadable", "{body}");
    assert!(!marker.exists());
}

#[tokio::test]
async fn files_of_a_guarded_copy_whose_git_cannot_be_guarded_are_unavailable() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, true);

    let answer = fx.world.get(&files(fx.agent.id, "shop-api")).await;

    assert_eq!(refusal(answer), (409, "agent_files_unavailable".to_owned()));
    let (status, listing) = fx.world.get(&files(fx.agent.id, "shop-web")).await;
    assert_eq!(status, 200, "{listing}");
    assert!(!marker.exists());
}

#[tokio::test]
async fn a_git_that_refuses_the_guard_never_reads_a_guarded_unit_unguarded() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, false);
    // A git older than 2.40 knows no `--attr-source`, and refuses it as any unknown option.
    let dir = fx.world.git_dir.display();
    let body = format!(
        "export HOME='{dir}/home' XDG_CONFIG_HOME='{dir}/home/.config' \
         GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null\n\
         for word in \"$@\"; do case \"$word\" in --attr-source=*) exit 129 ;; esac; done\n\
         exec '{real}' \"$@\"",
        real = fx.world.real.display()
    );
    let old = smithagents_test_support::shell_script(&fx.world.git_dir.join("git-old"), &body);

    let (status, body) = fx.world.get_with(&old, &changes(fx.agent.id)).await;
    let listing = fx
        .world
        .get_with(&old, &files(fx.agent.id, "shop-api"))
        .await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][0]["state"], "unreadable", "{body}");
    assert_eq!(body["copies"][1]["state"], "unreadable", "{body}");
    assert_eq!(
        refusal(listing),
        (409, "agent_files_unavailable".to_owned())
    );
    assert!(!marker.exists(), "a guarded read ran unguarded");
}
