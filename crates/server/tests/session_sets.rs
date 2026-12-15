//! A chat agent's set: a working copy of every repository with source control of its
//! runtime, made, taken back when it cannot be made whole, and saved with its session. Git
//! runs only in the test's own repositories: the daemon's through `common::sets::daemon_git`
//! (`SetFx::new`), the test's own through `common::scratch_git`.

mod common;

use smithagents_core::agent::{Agent, AgentCopy};
use smithagents_server::store::UnitKey;

use common::scratch_git;
use common::sets::{ReadOnly, SetFx};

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
    assert!(append.starts_with(
        "You work in a folder that holds a working copy of each repository with source control on this runtime."
    ));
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

#[tokio::test]
async fn a_session_set_refused_part_way_takes_back_what_it_made() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    // shop-api's default branch is renamed by the test, so its copy cannot be cut from `main`;
    // shop-web is first in the set (the primary) and is made before.
    scratch_git(&api.path, &["branch", "-m", "main", "trunk"]);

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
    }
    assert_eq!(scratch_git(&web.path, &["branch", "--list", "agent/*"]), "");
    assert_eq!(
        scratch_git(&web.path, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
    assert_eq!(
        std::fs::read_dir(fx.paths.worktrees_dir()).unwrap().count(),
        0
    );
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
