//! What an agent's copies hold that is not pushed or merged, as the routines'
//! work read asks it (`work_of`): an uncommitted change and a commit not
//! pushed are work; a push to its upstream, a push with no upstream set and
//! a merge into its base are not; a closed agent's copies are read too.
//! Git runs only in the test's own repositories, with a local bare
//! repository as the upstream, never a network remote.

mod common;

use std::path::Path;

use async_trait::async_trait;
use common::agent_files::{write, World};
use common::hosts::agent_with;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::Intent;
use helmsmith_runtime::agents::routes::agent_files::{
    work_of, AgentIntents, AgentWork, FolderReads,
};
use helmsmith_runtime::git::with_git_program;
use helmsmith_runtime::store::StoreError;

/// No intent is stored: a copy counts against its repository's default branch.
struct NoIntents;

#[async_trait]
impl AgentIntents for NoIntents {
    async fn get_intent(&self, _: IntentId) -> Result<Option<Intent>, StoreError> {
        Ok(None)
    }
}

/// A repository on `main` with one commit, and an open agent on its branch
/// `agent/test` there; closed when `closed`.
async fn agent_on_a_branch(world: &World, name: &str, closed: bool) -> (Agent, std::path::PathBuf) {
    let dir = world.folder(name);
    write(&dir, "README.md", "shop\n");
    world.commit_all(&dir);
    world.git_in(&dir, &["checkout", "-q", "-b", "agent/test"]);
    let repo = world.repo(&dir, true).await;
    let agent = agent_with(
        &world.store,
        &repo,
        &dir,
        Some("agent/test"),
        None,
        |agent| {
            if closed {
                agent.closed_at = Some(chrono::Utc::now());
            }
        },
    )
    .await;
    (agent, dir)
}

async fn work(world: &World, agent: &Agent) -> AgentWork {
    let reads = FolderReads {
        store: &world.store,
        intents: &NoIntents,
    };
    with_git_program(world.git.clone(), work_of(&reads, agent.id)).await
}

/// A bare repository beside `dir`, its `origin`.
fn origin(world: &World, dir: &Path) {
    let bare = world.folder("origin.git");
    world.git_in(&bare, &["init", "-q", "--bare"]);
    world.git_in(
        dir,
        &["remote", "add", "origin", &bare.display().to_string()],
    );
}

fn commit(world: &World, dir: &Path, file: &str) {
    write(dir, file, "work\n");
    world.git_in(dir, &["add", file]);
    world.git_in(dir, &["commit", "-q", "-m", "work"]);
}

#[tokio::test]
async fn uncommitted_changes_are_work_not_pushed() {
    let world = World::new().await;
    let (agent, dir) = agent_on_a_branch(&world, "shop-api", false).await;
    assert_eq!(work(&world, &agent).await, AgentWork::Clean, "nothing yet");
    write(&dir, "notes.md", "an untracked file\n");
    assert_eq!(work(&world, &agent).await, AgentWork::Waiting, "untracked");
    std::fs::remove_file(dir.join("notes.md")).unwrap_or_else(|e| panic!("{e}"));
    write(&dir, "README.md", "changed\n");
    assert_eq!(
        work(&world, &agent).await,
        AgentWork::Waiting,
        "a tracked change"
    );
}

#[tokio::test]
async fn a_commit_not_pushed_is_work_not_pushed() {
    let world = World::new().await;
    let (agent, dir) = agent_on_a_branch(&world, "shop-api", false).await;
    commit(&world, &dir, "work.md");
    assert_eq!(work(&world, &agent).await, AgentWork::Waiting);
}

#[tokio::test]
async fn a_copy_pushed_to_its_upstream_is_clean() {
    let world = World::new().await;
    let (agent, dir) = agent_on_a_branch(&world, "shop-api", false).await;
    origin(&world, &dir);
    commit(&world, &dir, "work.md");
    world.git_in(&dir, &["push", "-q", "-u", "origin", "agent/test"]);
    assert_eq!(work(&world, &agent).await, AgentWork::Clean);
}

#[tokio::test]
async fn a_copy_pushed_without_an_upstream_is_clean() {
    let world = World::new().await;
    let (agent, dir) = agent_on_a_branch(&world, "shop-api", false).await;
    origin(&world, &dir);
    commit(&world, &dir, "work.md");
    world.git_in(&dir, &["push", "-q", "origin", "HEAD"]);
    assert_eq!(
        work(&world, &agent).await,
        AgentWork::Clean,
        "no upstream set"
    );
}

#[tokio::test]
async fn a_copy_merged_into_its_base_is_clean() {
    let world = World::new().await;
    let (agent, dir) = agent_on_a_branch(&world, "shop-api", false).await;
    commit(&world, &dir, "work.md");
    world.git_in(&dir, &["checkout", "-q", "main"]);
    world.git_in(&dir, &["merge", "-q", "--ff-only", "agent/test"]);
    world.git_in(&dir, &["checkout", "-q", "agent/test"]);
    assert_eq!(work(&world, &agent).await, AgentWork::Clean);
}

#[tokio::test]
async fn a_closed_agent_s_copies_are_read() {
    let world = World::new().await;
    let (agent, dir) = agent_on_a_branch(&world, "shop-api", true).await;
    commit(&world, &dir, "work.md");
    assert_eq!(
        work(&world, &agent).await,
        AgentWork::Waiting,
        "closed, read all the same"
    );
}
