//! The reads the app sends to the daemon about an agent's folder: one folder of it, and what
//! the agent's branch changes. Nothing here logs: a folder's names and paths are the
//! person's own.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_core::agent_files::{ChangesListing, FolderListing};
use smithagents_core::ids::AgentId;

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
    /// `GET /v1/agents/{id}/changes`: what the agent's branch changes since its base.
    fn changes(&self, agent: AgentId)
        -> LocalBoxFuture<'static, Result<ChangesListing, LinkError>>;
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

    fn changes(
        &self,
        agent: AgentId,
    ) -> LocalBoxFuture<'static, Result<ChangesListing, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.agent_changes(agent).await?) })
            .boxed_local()
    }
}
