//! A chat agent's set: a working copy of every repository with source control of its
//! runtime, made, taken back when it cannot be made whole, and saved with its session. Git
//! runs only in the test's own repositories: the daemon's through `common::sets::daemon_git`
//! (`SetFx::new`), the test's own through `common::scratch_git`.

mod common;

use axum::http::StatusCode;
use helmsmith_contracts::agent::TurnCopies;
use helmsmith_protocol::agent::{Agent, AgentCopy, AgentProgram};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::working_copies::WorkingCopyRows;
use helmsmith_runtime::copy_settings::LOCAL_SETTINGS;
use helmsmith_runtime::git;
use helmsmith_runtime::paths::UnitKey;

use common::logs::logs;
use common::scratch_git;
use common::sets::{
    commit_file, ignore_local_settings, wait_until, write_file, GitRuns, ReadOnly, SetFx,
};

/// The names of `copies`, in order.
fn names(copies: &[AgentCopy]) -> Vec<&str> {
    copies.iter().map(|copy| copy.name.as_str()).collect()
}

/// The branch a chat agent is given: `agent/<name, lower case, spaces as dashes>-<first 8
/// hex of its id>`.
fn agent_branch_of(agent: &Agent) -> String {
    let hex = agent.id.0.simple().to_string();
    format!(
        "agent/{}-{}",
        agent.name.to_lowercase().replace(' ', "-"),
        &hex[..8]
    )
}

#[tokio::test]
async fn a_chat_agent_gets_a_copy_of_every_repository_with_source_control() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let _notes = fx.plain("notes").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;

    let agent = fx.agents.create_agent(api.id).await.unwrap();

    let ws = agent.work_session_id.unwrap();
    assert!(agent.has_set);
    assert_eq!(
        agent.worktree_path,
        fx.paths.unit_worktree_dir(&UnitKey::Session(ws))
    );
    assert_eq!(
        names(&agent.working_copies),
        ["shop-api", "shop-web", "shop-meta"]
    );
    assert_eq!(
        (agent.repo_id, agent.branch.clone()),
        (api.id, Some(agent_branch_of(&agent)))
    );
    for copy in agent.copy_folders() {
        assert_eq!(fx.branch_of(&copy), agent.branch.clone().unwrap());
    }
    assert!(!agent.worktree_path.join("notes").exists());
    // The person's own checkouts are where they were, on their branch.
    assert_eq!(fx.branch_of(&web.path), "main");
    let append = fx
        .store
        .agent_system_prompt_append(agent.id)
        .await
        .unwrap()
        .unwrap();
    assert!(append.starts_with("You start in `shop-api`, the working copy of your own repository. Its parent folder holds a working copy of each repository with source control on this runtime, so each other one is at `../<name>` from here."), "{append}");
    assert!(append.contains("`shop-meta` is this runtime's META repository"));
    let rows = fx.store.live_copies(UnitKey::Session(ws)).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows
        .iter()
        .all(|r| r.git_entry.is_some() && r.base == "main"));
    // The answer is what a read gives.
    assert_eq!(fx.store.get_agent(agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn a_session_leaves_out_a_repository_whose_folder_is_gone() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    std::fs::rename(&api.path, fx.tmp.path().join("moved")).unwrap();

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-meta"]);
}

/// The lines of the log that leave the repository `id` out of a set for `class`; the log is
/// kept from a test's first call of `logs()`.
fn left_out_lines(id: impl ToString, class: &str) -> Vec<String> {
    logs().lines_with(&[&id.to_string(), class, "left out"])
}

#[tokio::test]
async fn a_session_leaves_out_a_repository_whose_default_branch_names_no_commit() {
    let logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // A repository with no commit yet, the runtime's META; and a default branch renamed
    // after the repository was added.
    let meta = fx.repo_with_no_commit("shop-meta").await;
    fx.set_meta(&meta).await;
    scratch_git(&api.path, &["branch", "-m", "main", "trunk"]);
    for r in [&api, &meta] {
        assert_eq!(git::rev_parse(&r.path, "main").await.unwrap(), None);
    }

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    assert_eq!(names(&agent.working_copies), ["shop-web"]);
    let rows = fx
        .store
        .live_copies(UnitKey::Session(agent.work_session_id.unwrap()))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let append = fx
        .store
        .agent_system_prompt_append(agent.id)
        .await
        .unwrap()
        .unwrap();
    for left in ["shop-api", "shop-meta", "META"] {
        assert!(!append.contains(left), "{append}");
    }
    for r in [&api, &meta] {
        let lines = left_out_lines(r.id, "no_commit");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(!lines[0].contains(&*r.path.to_string_lossy()), "{lines:?}");
        assert_eq!(scratch_git(&r.path, &["branch", "--list", "agent/*"]), "");
    }
    assert!(!logs.text().contains(&*fx.tmp.path().to_string_lossy()));
}

#[tokio::test]
async fn a_repository_git_fails_in_stays_in_the_set_and_refuses_it_as_before() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // shop-api's `.git` now names a git folder that is not there: git fails in it, which
    // says neither that its default branch names a commit nor that it names none.
    std::fs::rename(api.path.join(".git"), fx.tmp.path().join("shop-api.git")).unwrap();
    let nowhere = fx.tmp.path().join("nowhere");
    std::fs::write(
        api.path.join(".git"),
        format!("gitdir: {}\n", nowhere.display()),
    )
    .unwrap();
    assert!(git::rev_parse(&api.path, "main").await.is_err());

    let refused = fx.agents.create_agent(web.id).await.unwrap_err();

    assert_eq!(
        refused.to_string(),
        "shop-api cannot be set up: git could not make its working copy."
    );
    assert_eq!(refused.status_and_code().1, "git_error");
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    assert_eq!(scratch_git(&web.path, &["branch", "--list", "agent/*"]), "");
    assert_eq!(
        std::fs::read_dir(fx.paths.worktrees_dir()).unwrap().count(),
        0
    );
}

#[tokio::test]
async fn a_session_leaves_out_a_repository_a_sandboxed_folder_agent_holds_and_runs_no_git_in_it() {
    let _logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let docs = fx.repo("shop-docs").await;
    // An open agent in a sandbox works in shop-api's own folder.
    let _boxed = fx.sandboxed_folder_agent_in(&api.path).await;
    let runs = GitRuns::new(fx.tmp.path());

    let agent = git::with_git_program(runs.program.clone(), fx.agents.create_agent(web.id))
        .await
        .unwrap();

    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-docs"]);
    // In shop-api git ran only for the sandboxed folder agents' test, which reads where its
    // git folders are: it never read a commit there, nor made a copy.
    let in_api = runs.in_folder(&api.path);
    assert!(!in_api.is_empty(), "the recording git saw nothing");
    assert!(
        in_api.iter().all(|args| args.contains("rev-parse --git-")),
        "{in_api:?}"
    );
    assert!(!runs.in_folder(&docs.path).is_empty());
    let lines = left_out_lines(api.id, "folder_agent");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(scratch_git(&api.path, &["branch", "--list", "agent/*"]), "");
}

#[tokio::test]
async fn a_session_leaves_out_a_repository_that_cannot_be_checked_against_a_sandboxed_folder_agent()
{
    let _logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // An open agent in a sandbox works in a folder of its own, away from every repository.
    let elsewhere = fx.tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let _boxed = fx.sandboxed_folder_agent_in(&elsewhere).await;
    // shop-api's `.git` now names a git folder that is not there: its git folders cannot be
    // read, so it cannot be checked against that agent.
    std::fs::rename(api.path.join(".git"), fx.tmp.path().join("shop-api.git")).unwrap();
    let nowhere = fx.tmp.path().join("nowhere");
    std::fs::write(
        api.path.join(".git"),
        format!("gitdir: {}\n", nowhere.display()),
    )
    .unwrap();

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    assert_eq!(names(&agent.working_copies), ["shop-web"]);
    let lines = left_out_lines(api.id, "folder_agent");
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[tokio::test]
async fn a_chat_agent_s_own_repository_with_no_commit_still_refuses() {
    let fx = SetFx::new().await;
    let web = fx.repo_with_no_commit("shop-web").await;
    let api = fx.repo("shop-api").await;

    let refused = fx.agents.create_agent(web.id).await.unwrap_err();

    assert_eq!(
        refused.to_string(),
        "shop-web cannot be set up: git could not make its working copy."
    );
    assert_eq!(refused.status_and_code().1, "git_error");
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    assert_eq!(scratch_git(&api.path, &["branch", "--list", "agent/*"]), "");
    assert_eq!(
        std::fs::read_dir(fx.paths.worktrees_dir()).unwrap().count(),
        0
    );
}

#[tokio::test]
async fn a_chat_agent_whose_repository_s_folder_is_gone_is_refused_naming_it() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // shop-web's folder is moved away after it was added.
    let moved = fx.tmp.path().join("moved");
    std::fs::rename(&web.path, &moved).unwrap();

    let refused = fx.agents.create_agent(web.id).await.unwrap_err();

    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "repository_unusable")
    );
    assert_eq!(
        refused.to_string(),
        "shop-web cannot be used: its folder is gone."
    );
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    for folder in [&moved, &api.path] {
        assert_eq!(scratch_git(folder, &["branch", "--list", "agent/*"]), "");
        assert_eq!(
            scratch_git(folder, &["worktree", "list", "--porcelain"])
                .matches("worktree ")
                .count(),
            1
        );
    }
    assert_eq!(
        std::fs::read_dir(fx.paths.worktrees_dir()).unwrap().count(),
        0
    );
}

#[tokio::test]
async fn a_session_set_refused_part_way_takes_back_what_it_made() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // git cannot register shop-api's copy: its `.git/worktrees` may not be written (`ReadOnly`
    // puts its mode back when dropped). shop-web is first in the set (the primary) and is
    // made before.
    let registry = api.path.join(".git/worktrees");
    std::fs::create_dir_all(&registry).unwrap();
    let read_only = ReadOnly::new(registry);

    let refused = fx.agents.create_agent(web.id).await.unwrap_err();

    assert_eq!(
        refused.to_string(),
        "shop-api cannot be set up: git could not make its working copy."
    );
    assert_eq!(refused.status_and_code().1, "git_error");
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    // No copy row of any unit; a session row is written only in its agent's transaction,
    // and the refused session's id is never known to the test.
    for r in [&web, &api] {
        assert!(fx.store.live_copy_branches(r.id).await.unwrap().is_empty());
        assert_eq!(scratch_git(&r.path, &["branch", "--list", "agent/*"]), "");
        assert_eq!(
            scratch_git(&r.path, &["worktree", "list", "--porcelain"])
                .matches("worktree ")
                .count(),
            1
        );
    }
    assert_eq!(
        std::fs::read_dir(fx.paths.worktrees_dir()).unwrap().count(),
        0
    );
    drop(read_only);
}

#[tokio::test]
async fn a_failed_add_deletes_the_branch_git_made() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // git makes shop-api's `agent/…` branch, then cannot register its copy: shop-api's
    // `.git/worktrees` may not be written (`ReadOnly` puts its mode back when dropped).
    let registry = api.path.join(".git/worktrees");
    std::fs::create_dir_all(&registry).unwrap();
    let read_only = ReadOnly::new(registry);

    let refused = fx.agents.create_agent(web.id).await.unwrap_err();

    assert_eq!(
        refused.to_string(),
        "shop-api cannot be set up: git could not make its working copy."
    );
    for r in [&web, &api] {
        assert_eq!(scratch_git(&r.path, &["branch", "--list", "agent/*"]), "");
    }
    drop(read_only);
}

#[tokio::test]
async fn a_chat_agent_from_a_branch_cuts_its_primary_from_that_branch() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // shop-web has a branch `feature` with a commit; shop-api only `main`.
    scratch_git(&web.path, &["switch", "-q", "-c", "feature"]);
    scratch_git(
        &web.path,
        &["commit", "-q", "--allow-empty", "-m", "on feature"],
    );
    scratch_git(&web.path, &["switch", "-q", "main"]);

    let agent = fx
        .agents
        .create_agent_from_branch(web.id, "feature")
        .await
        .unwrap();

    assert!(agent.has_set);
    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api"]);
    assert_eq!(
        scratch_git(&agent.primary_copy_folder(), &["log", "-1", "--format=%s"]).trim(),
        "on feature"
    );
    assert_eq!(agent.working_copies[0].base.as_deref(), Some("main"));
    // The other copy is cut from its repository's default branch.
    let other = agent.worktree_path.join("shop-api");
    assert_eq!(
        scratch_git(&other, &["log", "-1", "--format=%s"]).trim(),
        "init"
    );
    assert_eq!(fx.branch_of(&other), agent.branch.clone().unwrap());
    assert_eq!(api.id, agent.working_copies[1].repo_id);
}

/// A new agent of `shop-web` (beside `shop-api`) made from its branch `feature`, on which,
/// as an agent would, a `.gitattributes` choosing the filter `canary` was committed, the
/// person's `shop-web` having a `post-checkout` hook and that smudge filter
/// ([`common::sets::plant_canaries`]). With `writer`, a closed agent row in that sandbox on
/// `feature` says who wrote it. Answers the world, the canaries and the agent.
async fn agent_from_a_planted_branch(
    writer: Option<helmsmith_protocol::sandbox::AgentSandbox>,
) -> (SetFx, common::sets::Canaries, Agent) {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let _api = fx.repo("shop-api").await;
    let checkout = fx.tmp.path().join("feature-checkout");
    let at = checkout.to_string_lossy().into_owned();
    scratch_git(&web.path, &["worktree", "add", "-q", "-b", "feature", &at]);
    let canaries =
        common::sets::plant_canaries(&web.path, &checkout, &fx.tmp.path().join("markers"));
    scratch_git(&web.path, &["worktree", "remove", &at]);
    if let Some(sandbox) = writer {
        let row = Agent {
            branch: Some("feature".into()),
            sandbox: Some(sandbox),
            ..common::agent_row(&web, None)
        };
        fx.store
            .insert_agent(&row)
            .await
            .unwrap_or_else(|e| panic!("the writer's row was not stored: {e:?}"));
        fx.store
            .close_agent(row.id, chrono::Utc::now())
            .await
            .unwrap_or_else(|e| panic!("the writer's row was not closed: {e:?}"));
    }

    let agent = fx
        .agents
        .create_agent_from_branch(web.id, "feature")
        .await
        .unwrap_or_else(|e| panic!("no agent from the branch: {e:?}"));

    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api"]);
    let notes = std::fs::read_to_string(agent.primary_copy_folder().join(common::sets::AGENT_FILE))
        .unwrap_or_else(|e| panic!("the copy was not filled from the branch: {e}"));
    assert_eq!(notes, "written in the sandbox\n");
    (fx, canaries, agent)
}

#[tokio::test]
async fn an_agent_from_a_branch_a_docker_sandboxes_agent_wrote_runs_no_hook_or_filter() {
    let (fx, canaries, _) =
        agent_from_a_planted_branch(Some(helmsmith_protocol::sandbox::AgentSandbox {
            provider: helmsmith_protocol::sandbox::SandboxKind::DockerSandboxes,
            policy: None,
        }))
        .await;

    canaries.assert_none_ran();
    let web = fx.tmp.path().join("shop-web");
    canaries.assert_a_plain_checkout_runs_both(&web, "feature", &fx.tmp.path().join("control"));
}

#[tokio::test]
async fn an_agent_from_a_branch_no_sandboxed_agent_wrote_runs_no_hook_and_the_filter() {
    let (_fx, canaries, _) = agent_from_a_planted_branch(None).await;

    assert_eq!(
        (canaries.hook.exists(), canaries.filter.exists()),
        (false, true),
        "a branch no sandboxed agent wrote is checked out with hooks off and filters on"
    );
}

#[tokio::test]
async fn a_folder_agent_and_a_sandboxed_agent_get_no_set() {
    let fx = SetFx::new().await;
    let _web = fx.repo("shop-web").await;
    let notes = fx.plain("notes").await;

    let folder = fx.agents.create_agent(notes.id).await.unwrap();

    assert!(!folder.has_set);
    assert_eq!(folder.worktree_path, notes.path);
    assert!(folder.work_session_id.is_some());
    assert_eq!(names(&folder.working_copies), ["notes"]);
    assert!(fx
        .store
        .live_copies(UnitKey::Session(folder.work_session_id.unwrap()))
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_new_chat_agent_s_program_starts_in_its_own_copy_and_is_given_the_others() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    let req = fx.first_turn(agent.id).await;
    assert_eq!(req.cwd, agent.worktree_path.join("shop-web"));
    assert_eq!(
        req.copies.add_dirs,
        [
            agent.worktree_path.join("shop-api"),
            agent.worktree_path.join("shop-meta")
        ]
    );
    assert!(req.copies.links_from_set);
}

#[tokio::test]
async fn an_agent_made_before_starts_where_it_did() {
    let fx = SetFx::on_disk().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let before = fx.agents.create_agent(web.id).await.unwrap();
    fx.as_made_before(before.id).await;
    fx.store
        .set_harness_session(before.id, "s-before")
        .await
        .unwrap();
    let append = fx
        .store
        .agent_system_prompt_append(before.id)
        .await
        .unwrap();

    let req = fx.first_turn(before.id).await;

    assert_eq!(req.cwd, before.worktree_path);
    assert_eq!(req.resume_session_id.as_deref(), Some("s-before"));
    assert_eq!(req.copies, TurnCopies::default());
    assert_eq!(req.system_prompt_append, append);
}

#[tokio::test]
async fn another_copy_whose_folder_is_gone_is_not_given() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    fx.repo("shop-ops").await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    std::fs::remove_dir_all(agent.worktree_path.join("shop-api")).unwrap();

    let req = fx.first_turn(agent.id).await;

    assert_eq!(req.cwd, agent.worktree_path.join("shop-web"));
    assert_eq!(req.copies.add_dirs, [agent.worktree_path.join("shop-ops")]);
    assert!(req.copies.links_from_set);
}

#[tokio::test]
async fn a_start_copy_whose_folder_is_gone_is_still_the_turn_s_folder() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    std::fs::remove_dir_all(agent.worktree_path.join("shop-web")).unwrap();

    let req = fx.first_turn(agent.id).await;

    // Never `worktree/`, which would change the folder a saved session is keyed to.
    assert_eq!(req.cwd, agent.worktree_path.join("shop-web"));
}

#[tokio::test]
async fn the_registered_repository_s_local_settings_reach_the_own_copy_only() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let web_local = br#"{"permissions":{"deny":["Bash(curl*)"]}}"#;
    for repo in [&web, &api] {
        ignore_local_settings(&repo.path);
        write_file(&repo.path.join(LOCAL_SETTINGS), web_local);
    }

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let wt = &agent.worktree_path;
    assert_eq!(
        std::fs::read(wt.join("shop-web").join(LOCAL_SETTINGS)).unwrap(),
        web_local
    );
    assert!(!wt.join("shop-api").join(LOCAL_SETTINGS).exists());
}

#[tokio::test]
async fn a_local_settings_file_git_does_not_ignore_is_not_copied() {
    let logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    // The file is there, but nothing tells git to ignore it.
    write_file(
        &web.path.join(LOCAL_SETTINGS),
        br#"{"permissions":{"deny":[]}}"#,
    );

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    assert!(!agent
        .worktree_path
        .join("shop-web")
        .join(LOCAL_SETTINGS)
        .exists());
    assert!(!agent
        .worktree_path
        .join("shop-web")
        .join(".claude")
        .exists());
    // The log says the agent and the class, never the repository or a path.
    let lines = logs.lines_with(&[&agent.id.to_string(), "not_ignored"]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("WARN"), "{lines:?}");
    assert!(!lines[0].contains("shop-web"), "{lines:?}");
    assert!(
        !lines[0].contains(&*fx.tmp.path().to_string_lossy()),
        "{lines:?}"
    );
}

#[tokio::test]
async fn every_other_copy_s_deny_rules_reach_the_turn_but_meta_s() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    commit_file(
        &api.path,
        ".claude/settings.json",
        r#"{"permissions":{"deny":["Read(./secret.txt)","Bash(rm -rf*)"]}}"#,
    );
    ignore_local_settings(&api.path);
    write_file(
        &api.path.join(LOCAL_SETTINGS),
        br#"{"permissions":{"deny":["Edit(/src/**)"]}}"#,
    );
    for repo in [&web, &meta] {
        commit_file(
            &repo.path,
            ".claude/settings.json",
            r#"{"permissions":{"deny":["Bash(curl*)"]}}"#,
        );
    }
    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let req = fx.first_turn(agent.id).await;

    let api_copy = std::fs::canonicalize(agent.worktree_path.join("shop-api")).unwrap();
    let api_copy = api_copy.display();
    assert_eq!(
        req.copies.deny,
        [
            format!("Read(/{api_copy}/secret.txt)"),
            "Bash(rm -rf*)".to_owned(),
            format!("Edit(/{api_copy}/src/**)"),
        ]
    );
    // The file was named on the turn, and is gone once the turn ended.
    let file = req.copies.settings_file.clone().unwrap();
    assert!(file.starts_with(fx.paths.turn_settings_dir()));
    wait_until(|| !file.exists()).await;
}

#[tokio::test]
async fn an_agent_whose_others_deny_nothing_is_given_no_settings_file() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let req = fx.first_turn(agent.id).await;

    assert!(req.copies.deny.is_empty());
    assert_eq!(req.copies.settings_file, None);
    let dir = fx.paths.turn_settings_dir();
    assert!(!dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none());
}

/// The program never runs without the rules gathered for it: a settings file that cannot be
/// written ends the turn before the program starts, as a program that could not be started
/// ends it.
#[tokio::test]
async fn a_settings_file_that_cannot_be_written_ends_the_turn_before_the_program() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    commit_file(
        &api.path,
        ".claude/settings.json",
        r#"{"permissions":{"deny":["Bash(rm*)"]}}"#,
    );
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    // A file where the folder of the turns' settings would be made.
    write_file(&fx.paths.turn_settings_dir(), b"in the way");

    fx.agents.send_message(agent.id, "go".into()).await.unwrap();
    let mut replies = Vec::new();
    for _ in 0..200 {
        replies = fx.replies_of(agent.id).await;
        if !replies.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert!(
        fx.harness.requests().is_empty(),
        "the program was given the turn"
    );
    // The sentence alone: no error's text reaches the chat.
    assert_eq!(
        replies,
        ["Agent process failed: Could not prepare this turn's Claude Code settings, so the turn did not start."]
    );
}

/// Only Claude Code reads the gathered rules: another program's turn of a set gets no
/// settings file and no deny notice, which would tell the person something that does not
/// apply, and is still given the other folders.
#[tokio::test]
async fn an_agy_turn_gathers_no_deny_rules_and_says_nothing_of_them() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    commit_file(
        &api.path,
        ".claude/settings.json",
        r#"{"permissions":{"deny":["Bash(rm*)","Bash(("]}}"#,
    );
    let agent = fx
        .agents
        .create_agent_with_program(web.id, None, Some(AgentProgram::Agy), None)
        .await
        .unwrap();
    assert!(agent.has_set);

    let req = fx.first_turn(agent.id).await;

    assert_eq!(req.program, AgentProgram::Agy);
    assert_eq!(req.copies.add_dirs.len(), 1);
    assert!(req.copies.deny.is_empty());
    assert_eq!(req.copies.settings_file, None);
    assert!(fx.notices_of(agent.id).await.is_empty());
    let dir = fx.paths.turn_settings_dir();
    assert!(!dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none());
}

/// The file of an Ask or a Plan turn turns every hook off beside its rules; an Agent turn's
/// holds its rules alone. Each turn is held open, so its file is read while it runs.
#[tokio::test]
async fn an_ask_or_plan_turn_s_file_turns_hooks_off_and_an_agent_turn_s_is_what_it_was() {
    use helmsmith_protocol::agent::TurnMode;
    for (mode, want) in [
        (
            TurnMode::Ask,
            r#"{"permissions":{"deny":["Bash(curl*)"]},"disableAllHooks":true}"#,
        ),
        (
            TurnMode::Plan,
            r#"{"permissions":{"deny":["Bash(curl*)"]},"disableAllHooks":true}"#,
        ),
        (
            TurnMode::Agent,
            r#"{"permissions":{"deny":["Bash(curl*)"]}}"#,
        ),
    ] {
        let fx = SetFx::new().await;
        let web = fx.repo("shop-web").await;
        let api = fx.repo("shop-api").await;
        commit_file(
            &api.path,
            ".claude/settings.json",
            r#"{"permissions":{"deny":["Bash(curl*)"]}}"#,
        );
        let agent = fx.agents.create_agent(web.id).await.unwrap();
        fx.harness.pending_turn();
        fx.agents
            .send_message_as(agent.id, "go".into(), mode)
            .await
            .unwrap();
        let req = fx.first_request().await;
        let file = req.copies.settings_file.clone().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), want, "{mode:?}");
        assert!(fx.harness.end_pending_turn(Vec::new()), "{mode:?}");
        wait_until(|| !file.exists()).await;
    }
}
