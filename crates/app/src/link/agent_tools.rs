//! The reads the app sends to the daemon about an agent's folder: one folder of it, and what
//! each of its working copies changes. Nothing here logs: a folder's names and paths are the
//! person's own.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::agent_files::{AgentChanges, FolderListing};
use helmsmith_protocol::ids::AgentId;

use super::{DaemonLink, LinkError};

/// The reads of an agent's folder. [`DaemonLink`] is the production implementation;
/// headless tests inject a fake through `ShellOptions::agent_tool_commands`. The futures are
/// `'static` and need not be `Send`, as for [`HostCommands`](super::HostCommands).
pub trait AgentToolCommands {
    /// `GET /v1/agents/{id}/files`: the folder at `path`, relative to the agent's folder and
    /// separated by `/`; empty for the agent's folder itself.
    fn files(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>>;
    /// `GET /v1/agents/{id}/changes`: what each working copy of the agent changes since its base.
    fn changes(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<AgentChanges, LinkError>>;
}

impl AgentToolCommands for DaemonLink {
    fn files(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.agent_files(agent, &path).await?) })
            .boxed_local()
    }

    fn changes(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<AgentChanges, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.agent_changes(agent).await?) })
            .boxed_local()
    }
}
