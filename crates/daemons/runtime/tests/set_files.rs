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
use helmsmith_protocol::agent::{Agent, Isolation, Repo};
use helmsmith_protocol::ids::{AgentId, WorkSessionId, WorkingCopyId};
use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::working_copies::{NewCopy, WorkingCopyRows};
use helmsmith_runtime::copy_settings::{copy_local_settings, LocalCopy};
use helmsmith_runtime::git::with_git_timeout;
use serde_json::json;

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
    fx_made(None).await
}

/// [`fx`], its agent a Strands Box worktree agent when `boxed` is given: shop-web's row
/// (first) and shop-api's (second) keep the entry its copy has in its repository's git folder
/// where `boxed` says `true`, as a Strands Box set agent's rows hold it, and name none where
/// it says `false`.
async fn fx_made(boxed: Option<[bool; 2]>) -> Fx {
    fx_with(boxed, |_| {}).await
}

/// [`fx_made`] with a Strands Box agent and `entries`.
async fn fx_boxed(entries: [bool; 2]) -> Fx {
    fx_made(Some(entries)).await
}

/// [`fx_made`], with `edit` given the two rows before they are stored (shop-web's, then
/// shop-api's).
async fn fx_with(boxed: Option<[bool; 2]>, edit: impl FnOnce(&mut [NewCopy])) -> Fx {
    common::sets::daemon_git();
    let world = World::new().await;
    let session = WorkSessionId::new();
    let worktree = world
        .root
        .join(format!("worktrees/session-{session}/worktree"));
    let (web, web_row) = copy_of(&world, &worktree, "shop-web", 0).await;
    let (_, api_row) = copy_of(&world, &worktree, "shop-api", 1).await;
    let mut rows = [web_row, api_row];
    if let Some(entries) = boxed {
        for (row, kept) in rows.iter_mut().zip(entries) {
            if !kept {
                row.git_entry = None;
            }
        }
    }
    edit(&mut rows);
    let (web_copy, api_copy) = (worktree.join("shop-web"), worktree.join("shop-api"));
    let agent = Agent {
        has_set: true,
        work_session_id: Some(session),
        worktree_path: worktree.clone(),
        isolation: Isolation::Worktree,
        sandbox: boxed.map(|_| AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        }),
        ..agent_row(&web, None)
    };
    world
        .store
        .insert_agent_with_copies(&agent, None, &rows, &[])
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
    guarded(fx().await).await
}

/// `fx`, with a closed Strands Box agent's row added to its session: its unit is guarded
/// from now on.
async fn guarded(fx: Fx) -> Fx {
    worked_in(
        fx,
        AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        },
    )
    .await
}

/// `fx`, with a closed agent's row in `sandbox` added to its session.
async fn worked_in(fx: Fx, sandbox: AgentSandbox) -> Fx {
    let boxed = Agent {
        id: AgentId::new(),
        sandbox: Some(sandbox),
        ..fx.agent.clone()
    };
    fx.world
        .store
        .insert_agent(&boxed)
        .await
        .unwrap_or_else(|e| panic!("the sandboxed agent was not stored: {e:?}"));
    fx.world
        .store
        .close_agent(boxed.id, Utc::now())
        .await
        .unwrap_or_else(|e| panic!("the sandboxed agent was not closed: {e:?}"));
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
    let script = helmsmith_test_support::shell_script(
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
/// git on a new branch, as the row that stores it at place `ord` with base `main` and the
/// copy's entry in the repository's git folder, as the daemon reads it when it makes a copy.
async fn copy_of(world: &World, worktree: &Path, name: &str, ord: i64) -> (Repo, NewCopy) {
    let dir = world.folder(name);
    world.commit_all(&dir);
    let copy = worktree.join(name);
    let place = copy
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    world.git_in(&dir, &["worktree", "add", "-q", "-b", BRANCH, place]);
    let repo = world.repo(&dir, true).await;
    let git_entry = helmsmith_runtime::git::worktree_entry_of(&dir, &copy)
        .await
        .unwrap_or_else(|e| panic!("the copy's entry was not read: {e}"));
    assert!(git_entry.is_some(), "the copy has an entry");
    let row = NewCopy {
        id: WorkingCopyId::new(),
        repo_id: repo.id,
        name: name.into(),
        path: Some(copy),
        branch: BRANCH.into(),
        base: "main".into(),
        git_entry,
        ord,
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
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
async fn a_guarded_copy_whose_repository_moved_away_is_unreadable_and_the_other_is_read() {
    // Its common folder is asked for at the registered folder, which is gone: that copy's
    // trouble alone, never git recorded as missing.
    unreadable_beside_a_read_copy(fx_guarded().await, |fx| {
        let repo = fx.world.root.join("shop-api");
        std::fs::rename(&repo, fx.world.root.join("shop-api-moved"))
            .unwrap_or_else(|e| panic!("not moved: {e}"));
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
    assert!(matches!(
        copy_local_settings(&web_repo, &fx.web_copy).await,
        LocalCopy::Copied(_)
    ));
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

/// As an agent would, commits on shop-api's copy's branch the `.gitattributes` [`plant_canary`]
/// writes, so the branch's own tree chooses the `canary` filter and diff driver; then changes
/// a tracked file. Committing runs the filter once, here, so its marker is taken away.
fn plant_committed_canary(fx: &Fx) -> PathBuf {
    let marker = plant_canary(fx, false);
    fx.world.git_in(&fx.api_copy, &["add", ".gitattributes"]);
    fx.world.git_in(
        &fx.api_copy,
        &["commit", "-q", "-m", "the agent's attributes"],
    );
    std::fs::remove_file(&marker).unwrap_or_else(|e| panic!("the commit ran no filter: {e}"));
    marker
}

/// Whether the `canary` filter [`plant_committed_canary`] plants ran in any of the panels'
/// reads of `fx`'s agent: Files of its folder and of shop-api, and its changes, read at once,
/// read again, and read after the agent changed a tracked file once more.
async fn panels_run_the_committed_canary(fx: Fx) -> bool {
    let marker = plant_committed_canary(&fx);
    for round in 0..3 {
        if round == 2 {
            write(&fx.api_copy, "tracked.txt", "three\n");
        }
        for uri in [files(fx.agent.id, ""), files(fx.agent.id, "shop-api")] {
            let (status, body) = fx.world.get(&uri).await;
            assert_eq!(status, 200, "{uri}: {body}");
        }
        let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["copies"][1]["name"], "shop-api");
        assert!(
            paths_of(&body["copies"][1]).contains(&"tracked.txt".to_owned()),
            "round {round}: {body}"
        );
    }
    marker.exists()
}

#[tokio::test]
async fn a_filter_the_branch_s_own_attributes_choose_never_runs_in_a_guarded_read() {
    assert!(
        !panels_run_the_committed_canary(fx_guarded().await).await,
        "a guarded read ran the filter the branch's attributes chose"
    );
}

#[tokio::test]
async fn the_filter_the_branch_s_own_attributes_choose_runs_in_a_trusted_read() {
    assert!(
        panels_run_the_committed_canary(fx().await).await,
        "the control: a trusted read runs it"
    );
}

#[tokio::test]
async fn a_unit_a_docker_sandboxes_agent_worked_on_is_read_guarded() {
    let fx = worked_in(
        fx().await,
        AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        },
    )
    .await;
    assert!(
        !panels_run_the_committed_canary(fx).await,
        "the filter the Docker Sandboxes agent's branch chose ran"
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
    let old = helmsmith_test_support::shell_script(&fx.world.git_dir.join("git-old"), &body);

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

// ------------------------------------------- what a boxed agent can write in its git folders
//
// A Strands Box agent can write its copy's files, its copy's `.git` file, its entry in the
// repository's git folder (`worktrees/<name>/`, its `commondir` and `config.worktree`
// included) and the repository's objects. Each test plants one of these so that git, reading
// it, would run a command that makes a marker; the marker must never be made.

/// shop-api's git folder, the repository's own: its common folder.
fn api_common(fx: &Fx) -> PathBuf {
    fx.world.root.join("shop-api/.git")
}

/// A change in shop-api's copy whose count reads a blob of the repository: `tracked.txt`,
/// committed on `main` as `one` and brought into the copy, then changed there to `two`.
/// Answers the id of `one`'s blob.
fn a_change_reading_a_blob(fx: &Fx) -> String {
    let w = &fx.world;
    let repo = w.root.join("shop-api");
    write(&repo, "tracked.txt", "one\n");
    w.git_in(&repo, &["add", "tracked.txt"]);
    w.git_in(&repo, &["commit", "-q", "-m", "tracked"]);
    w.git_in(&fx.api_copy, &["merge", "-q", "--ff-only", "main"]);
    write(&fx.api_copy, "tracked.txt", "two\n");
    w.git_in(&fx.api_copy, &["rev-parse", "HEAD:tracked.txt"])
}

/// Removes the loose object `id` from the git folder `git`.
fn remove_object(git: &Path, id: &str) {
    let (folder, file) = id.split_at(2);
    std::fs::remove_file(git.join("objects").join(folder).join(file))
        .unwrap_or_else(|e| panic!("the object was not removed: {e}"));
}

/// Sets `key` to `value` in the configuration file `config`.
fn configure(w: &World, config: &Path, key: &str, value: &str) {
    let config = config
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    w.git_in(&w.root, &["config", "--file", config, key, value]);
}

/// A promisor remote `evil` in the configuration file `config`, with the `ext` transport
/// allowed: fetching a missing object from it runs a command that makes the returned marker.
fn plant_promisor(w: &World, config: &Path, marker: &str) -> PathBuf {
    let marker = w.root.join(marker);
    let url = format!("ext::sh -c touch% {}", marker.display());
    for (key, value) in [
        ("core.repositoryformatversion", "1"),
        ("remote.evil.url", url.as_str()),
        ("remote.evil.promisor", "true"),
        ("protocol.ext.allow", "always"),
    ] {
        configure(w, config, key, value);
    }
    marker
}

/// `from`'s files and folders copied into `to`.
fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap_or_else(|e| panic!("no folder: {e}"));
    let entries = std::fs::read_dir(from).unwrap_or_else(|e| panic!("no listing: {e}"));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("no entry: {e}"));
        let kind = entry
            .file_type()
            .unwrap_or_else(|e| panic!("no file type: {e}"));
        let to = to.join(entry.file_name());
        if kind.is_dir() {
            copy_folder(&entry.path(), &to);
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &to).unwrap_or_else(|e| panic!("not copied: {e}"));
        }
    }
}

/// The state of each copy of `body`, a changes answer, by name.
fn states(body: &serde_json::Value) -> Vec<(String, String)> {
    body["copies"]
        .as_array()
        .unwrap_or_else(|| panic!("no copies: {body}"))
        .iter()
        .map(|copy| {
            let text = |key: &str| copy[key].as_str().unwrap_or_default().to_owned();
            (text("name"), text("state"))
        })
        .collect()
}

/// `(name, state)` for shop-web read and shop-api in `api`.
fn web_read_and_api(api: &str) -> Vec<(String, String)> {
    vec![
        ("shop-web".to_owned(), "read".to_owned()),
        ("shop-api".to_owned(), api.to_owned()),
    ]
}

#[tokio::test]
async fn a_git_folder_planted_through_the_copy_s_git_file_runs_nothing() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    let blob = a_change_reading_a_blob(&fx);
    // A git folder of the agent's: the repository's, as the copy's entry has it, missing the
    // blob, with a promisor remote that runs a command.
    let (common, planted) = (api_common(&fx), w.root.join("planted.git"));
    copy_folder(&common, &planted);
    let entry = common.join("worktrees/shop-api");
    for file in ["HEAD", "index"] {
        std::fs::copy(entry.join(file), planted.join(file))
            .unwrap_or_else(|e| panic!("not copied: {e}"));
    }
    remove_object(&planted, &blob);
    let marker = plant_promisor(w, &planted.join("config"), "planted-gitdir-ran");
    write(
        &fx.api_copy,
        ".git",
        format!("gitdir: {}\n", planted.display()),
    );

    let (status, body) = w.get(&changes(fx.agent.id)).await;
    let listing = w.get(&files(fx.agent.id, "shop-api")).await;

    assert!(!marker.exists(), "the planted command ran");
    assert_eq!(status, 200, "{body}");
    // The copy's `.git` names another git folder than its entry: what the agent sees is not
    // what the record holds.
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
    assert_eq!(
        refusal(listing),
        (409, "agent_files_unavailable".to_owned())
    );
}

#[tokio::test]
async fn a_rewritten_commondir_runs_nothing_and_the_copy_is_read_from_the_record() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    let blob = a_change_reading_a_blob(&fx);
    // The entry's `commondir` names a git folder of the agent's, missing the blob, with a
    // promisor remote that runs a command.
    let (common, planted) = (api_common(&fx), w.root.join("planted-common.git"));
    copy_folder(&common, &planted);
    remove_object(&planted, &blob);
    let marker = plant_promisor(w, &planted.join("config"), "planted-commondir-ran");
    write(
        &common.join("worktrees/shop-api"),
        "commondir",
        format!("{}\n", planted.display()),
    );

    let (status, body) = w.get(&changes(fx.agent.id)).await;

    assert!(!marker.exists(), "the planted command ran");
    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("read"), "{body}");
    assert_eq!(paths_of(&body["copies"][1]), ["tracked.txt"], "{body}");
}

#[tokio::test]
async fn a_planted_config_worktree_runs_nothing_and_its_extension_is_refused() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    let blob = a_change_reading_a_blob(&fx);
    // The person's repository reads each worktree's own configuration; the agent writes its
    // entry's, naming a promisor remote that runs a command, and removes the blob.
    let common = api_common(&fx);
    let config = common.join("config");
    configure(w, &config, "core.repositoryformatversion", "1");
    configure(w, &config, "extensions.worktreeConfig", "true");
    remove_object(&common, &blob);
    let marker = plant_promisor(
        w,
        &common.join("worktrees/shop-api/config.worktree"),
        "planted-config-worktree-ran",
    );

    let (status, body) = w.get(&changes(fx.agent.id)).await;
    let listing = w.get(&files(fx.agent.id, "shop-api")).await;

    assert!(!marker.exists(), "the planted command ran");
    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
    assert_eq!(
        refusal(listing),
        (409, "agent_files_unavailable".to_owned())
    );
}

#[tokio::test]
async fn a_repository_that_reads_each_worktree_s_configuration_is_unreadable_when_guarded() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    a_change_reading_a_blob(&fx);
    // Nothing planted, and every object there: the extension alone refuses the copy.
    let config = api_common(&fx).join("config");
    configure(w, &config, "core.repositoryformatversion", "1");
    configure(w, &config, "extensions.worktreeConfig", "true");

    let (status, body) = w.get(&changes(fx.agent.id)).await;
    let listing = w.get(&files(fx.agent.id, "shop-api")).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
    assert_eq!(
        refusal(listing),
        (409, "agent_files_unavailable".to_owned())
    );
}

/// Why the panels do not read a copy whose repository includes settings by condition.
const CONDITIONAL_SETTINGS: &str = "This repository's git settings include other settings by \
     condition, so Helmsmith does not read it in an agent's copy.";

#[tokio::test]
async fn a_repository_with_conditional_settings_says_why_when_guarded() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    a_change_reading_a_blob(&fx);
    // Nothing is included: the condition alone refuses the copy.
    let config = api_common(&fx).join("config");
    let included = w.root.join("never-included.inc");
    let included = included.to_str().unwrap_or_else(|| panic!("not UTF-8"));
    configure(w, &config, "includeIf.onbranch:nothing/**.path", included);

    let (status, body) = w.get(&changes(fx.agent.id)).await;
    let (files_status, listing) = w.get(&files(fx.agent.id, "shop-api")).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
    assert_eq!(body["copies"][1]["note"], CONDITIONAL_SETTINGS, "{body}");
    assert!(body["copies"][0].get("note").is_none(), "{body}");
    assert_eq!(
        (
            files_status,
            listing["error"].as_str(),
            listing["message"].as_str()
        ),
        (
            409,
            Some("agent_files_conditional_settings"),
            Some(CONDITIONAL_SETTINGS)
        ),
        "{listing}"
    );
    let (status, listing) = w.get(&files(fx.agent.id, "shop-web")).await;
    assert_eq!(status, 200, "{listing}");
}

#[tokio::test]
async fn a_nested_repository_s_filter_never_runs_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    // A repository of the agent's inside its copy, committed there as a gitlink, whose own
    // `info/attributes` chooses a filter that makes a marker.
    let sub = mkdir(&fx.api_copy, "sub");
    w.git_in(&sub, &["init", "-q", "-b", "main"]);
    write(&sub, "s.txt", "x\n");
    w.git_in(&sub, &["add", "s.txt"]);
    w.git_in(&sub, &["commit", "-q", "-m", "s"]);
    let marker = w.root.join("nested-filter-ran");
    let script = helmsmith_test_support::shell_script(
        &w.root.join("nested-filter"),
        &format!("touch '{}'\ncat", marker.display()),
    );
    let script = script
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    w.git_in(&sub, &["config", "filter.canary.clean", script]);
    write(&sub.join(".git/info"), "attributes", "* filter=canary\n");
    w.git_in(&fx.api_copy, &["add", "sub"]);
    w.git_in(&fx.api_copy, &["commit", "-q", "-m", "gitlink"]);
    // The same text at another time: git must read the file through its filter to know that
    // it is unchanged.
    write(&sub, "s.txt", "x\n");
    std::fs::File::options()
        .write(true)
        .open(sub.join("s.txt"))
        .and_then(|file| file.set_modified(std::time::SystemTime::now() + Duration::from_secs(120)))
        .unwrap_or_else(|e| panic!("the time was not set: {e}"));
    let _ = std::fs::remove_file(&marker);

    let (status, body) = w.get(&changes(fx.agent.id)).await;
    let (inside, _) = w.get(&files(fx.agent.id, "shop-api/sub")).await;

    assert!(!marker.exists(), "the nested repository's filter ran");
    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("read"), "{body}");
    assert_eq!(paths_of(&body["copies"][1]), ["sub"], "{body}");
    // Inside the gitlink, git reads the copy's repository, which names `sub` a repository of
    // its own: that folder is not read.
    assert_eq!(inside, 409);
}

#[tokio::test]
async fn a_file_remote_s_upload_command_is_refused_by_the_empty_allow_list() {
    let fx = fx_guarded().await;
    let w = &fx.world;
    let blob = a_change_reading_a_blob(&fx);
    // The repository's own configuration names a promisor remote reached over `file://`,
    // whose upload command makes a marker; the blob is fetched from it once missing here.
    let common = api_common(&fx);
    let source = w.root.join("source.git");
    copy_folder(&common, &source);
    remove_object(&common, &blob);
    let marker = w.root.join("upload-pack-ran");
    let config = common.join("config");
    configure(w, &config, "core.repositoryformatversion", "1");
    configure(
        w,
        &config,
        "remote.evil.url",
        &format!("file://{}", source.display()),
    );
    configure(w, &config, "remote.evil.promisor", "true");
    configure(
        w,
        &config,
        "remote.evil.uploadpack",
        &format!("touch '{}'; git-upload-pack", marker.display()),
    );
    // A git from 2.40 to 2.44 knows no `GIT_NO_LAZY_FETCH`: the allow-list alone must hold.
    let dir = w.git_dir.display();
    let lazy = helmsmith_test_support::shell_script(
        &w.git_dir.join("git-lazy"),
        &format!(
            "export HOME='{dir}/home' XDG_CONFIG_HOME='{dir}/home/.config' \
             GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null\n\
             unset GIT_NO_LAZY_FETCH\n\
             exec '{real}' \"$@\"",
            real = w.real.display()
        ),
    );

    let (status, body) = w.get_with(&lazy, &changes(fx.agent.id)).await;

    assert!(!marker.exists(), "the remote's upload command ran");
    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
}

#[tokio::test]
async fn a_guarded_copy_whose_row_names_no_entry_is_unreadable() {
    let fx = guarded(
        fx_with(None, |rows| {
            rows[1].git_entry = None;
        })
        .await,
    )
    .await;
    // A folder with no entry but git's own runs no git: give each copy a file.
    write(&fx.api_copy, "b.rs", "new\n");
    write(&fx.web_copy, "a.txt", "changed\n");

    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    let api = fx.world.get(&files(fx.agent.id, "shop-api")).await;
    let (web, listing) = fx.world.get(&files(fx.agent.id, "shop-web")).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
    assert_eq!(refusal(api), (409, "agent_files_unavailable".to_owned()));
    assert_eq!(web, 200, "{listing}");
}

/// Every answer of the panels for `fx`'s agent: its changes, then Files of each of `paths`.
async fn answers(fx: &Fx, paths: &[&str]) -> Vec<(u16, serde_json::Value)> {
    let mut all = vec![fx.world.get(&changes(fx.agent.id)).await];
    for path in paths {
        all.push(fx.world.get(&files(fx.agent.id, path)).await);
    }
    all
}

/// `fx`'s answers before and after its unit is guarded: the same, each read.
async fn the_same_guarded_and_trusted(fx: Fx, paths: &[&str]) {
    let trusted = answers(&fx, paths).await;
    assert!(
        trusted.iter().all(|(status, _)| *status == 200),
        "{trusted:?}"
    );
    assert!(
        states(&trusted[0].1)
            .iter()
            .all(|(_, state)| state == "read"),
        "{trusted:?}"
    );
    let fx = guarded(fx).await;

    let guarded = answers(&fx, paths).await;

    assert_eq!(guarded, trusted);
}

#[tokio::test]
async fn a_clean_copy_answers_the_same_guarded_and_trusted() {
    // shop-web: a rename from its start, a change, untracked files at its root and in `dir`,
    // ignore rules anchored to each (so a name read at the wrong level answers otherwise),
    // and an untracked repository of its own. shop-api: a branch with no commit yet.
    let fx = fx().await;
    let w = &fx.world;
    let web = &fx.web_copy;
    write(web, ".gitignore", "/a.tmp\ndir/b.tmp\n");
    write(web, "old.txt", "a\nb\nc\n");
    let dir = mkdir(web, "dir");
    write(&dir, "kept.txt", "k\n");
    w.git_in(web, &["add", "-A"]);
    w.git_in(web, &["commit", "-q", "-m", "files"]);
    w.git_in(
        &w.root.join("shop-web"),
        &["merge", "-q", "--ff-only", BRANCH],
    );
    w.git_in(web, &["mv", "old.txt", "renamed.txt"]);
    write(&dir, "kept.txt", "k\nk2\n");
    write(web, "new.txt", "n\n");
    write(&dir, "new2.txt", "n2\n");
    for folder in [web, &dir] {
        write(folder, "a.tmp", "t\n");
        write(folder, "b.tmp", "t\n");
    }
    w.git_in(&mkdir(web, "nested"), &["init", "-q", "-b", "main"]);
    w.git_in(
        &fx.api_copy,
        &["checkout", "-q", "--orphan", "agent/unborn"],
    );
    write(&fx.api_copy, "first.rs", "f\n");

    the_same_guarded_and_trusted(fx, &["", "shop-web", "shop-web/dir", "shop-api"]).await;
}

#[tokio::test]
async fn a_copy_counted_from_its_head_answers_the_same_guarded_and_trusted() {
    // shop-api's base names nothing there: its changes are counted from its `HEAD`.
    let fx = fx_with(None, |rows| {
        rows[1].base = "gone".into();
    })
    .await;
    write(&fx.api_copy, "b.rs", "new\n");
    write(&fx.web_copy, "a.txt", "changed\n");

    the_same_guarded_and_trusted(fx, &["shop-api"]).await;
}

// ----------------------------------------------------------- a Strands Box agent's own panels

#[tokio::test]
async fn a_strands_box_agent_s_files_and_changes_browse_its_whole_set() {
    let fx = fx_boxed([true, true]).await;
    write(&fx.api_copy, "new.txt", "x");

    let (status, body) = fx.world.get(&files(fx.agent.id, "")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(names(&body), ["shop-api", "shop-web"]);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][1]["name"], "shop-api");
    assert_eq!(paths_of(&body["copies"][1]), ["new.txt"]);
}

#[tokio::test]
async fn files_inside_a_copy_opened_as_the_strands_box_agent_are_read_guarded() {
    let fx = fx_boxed([true, true]).await;
    let marker = plant_canary(&fx, false);
    write(&fx.api_copy, ".gitignore", "build/\n");
    mkdir(&fx.api_copy, "build");
    mkdir(&fx.api_copy, "src");

    let (status, listing) = fx.world.get(&files(fx.agent.id, "shop-api")).await;
    assert_eq!(status, 200, "{listing}");
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200, "{body}");

    let listed = names(&listing);
    assert!(listed.contains(&"src".to_owned()), "{listing}");
    assert!(!listed.contains(&"build".to_owned()), "{listing}");
    assert!(
        paths_of(&body["copies"][1]).contains(&"tracked.txt".to_owned()),
        "{body}"
    );
    assert!(!marker.exists(), "the planted driver ran");
}

#[tokio::test]
async fn a_strands_box_set_agent_with_no_unit_is_never_read_trusted() {
    let fx = fx().await;
    // A Strands Box agent with a set whose row names no intent and no session: no record can
    // guard its copies.
    let unitless = Agent {
        id: AgentId::new(),
        work_session_id: None,
        intent_id: None,
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        }),
        ..fx.agent.clone()
    };
    fx.world
        .store
        .insert_agent(&unitless)
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    let before = calls(&fx.world);

    for uri in [
        files(unitless.id, "shop-web"),
        changes(unitless.id),
        files(unitless.id, ""),
    ] {
        assert_eq!(
            refusal(fx.world.get(&uri).await),
            (409, "agent_files_unavailable".to_owned()),
            "{uri}"
        );
    }
    assert_eq!(calls(&fx.world), before, "git ran for it");
}

#[tokio::test]
async fn a_rewritten_git_file_in_a_boxed_copy_is_never_followed() {
    let fx = fx_boxed([true, true]).await;
    // A repository the agent made, holding a file of its own committed, and shop-api's `.git`
    // file pointed at it: read through it, shop-api would list that file as deleted.
    let decoy = fx.world.folder("decoy");
    write(&decoy, "decoy-only.txt", "x");
    fx.world.commit_all(&decoy);
    write(
        &fx.api_copy,
        ".git",
        format!("gitdir: {}\n", decoy.join(".git").display()),
    );
    write(&fx.api_copy, "new.txt", "x");

    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;

    assert_eq!(status, 200, "{body}");
    assert!(!body.to_string().contains("decoy-only.txt"), "{body}");
    // Its `.git` names another git folder than its row's entry: what the agent sees is not
    // what the record holds, so the copy is not read, and shop-web still is.
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
}

#[tokio::test]
async fn a_boxed_row_with_no_entry_is_unreadable() {
    // shop-api's row stored with no entry.
    let fx = fx_boxed([true, false]).await;
    write(&fx.api_copy, "new.txt", "x");

    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["copies"][1]["state"], "unreadable", "{body}");
    assert_eq!(states(&body), web_read_and_api("unreadable"), "{body}");
}

#[tokio::test]
async fn a_docker_sandboxes_agent_s_panels_stay_unavailable() {
    let fx = fx().await;
    let docker = Agent {
        id: AgentId::new(),
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        }),
        ..fx.agent.clone()
    };
    fx.world
        .store
        .insert_agent(&docker)
        .await
        .unwrap_or_else(|e| panic!("the Docker Sandboxes agent was not stored: {e:?}"));
    for uri in [files(docker.id, ""), changes(docker.id)] {
        assert_eq!(
            refusal(fx.world.get(&uri).await),
            (409, "agent_files_unavailable".to_owned())
        );
    }
}
