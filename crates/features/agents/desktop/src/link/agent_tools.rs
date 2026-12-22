//! The reads the app sends to the daemon about an agent's folder: one folder of it, and what
//! each of its working copies changes. Nothing here logs: a folder's names and paths are the
//! person's own.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::agent_files::{
    AgentChanges, DocumentRef, FileDiff, FileText, FolderListing,
};
use helmsmith_protocol::ids::AgentId;
use std::rc::Rc;

use super::{CommandSource, DaemonLink, LinkError};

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
    /// `GET /v1/agents/{id}/file`: one file of the agent's folder.
    fn file(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FileText, LinkError>>;
    /// `GET /v1/agents/{id}/diff`: both sides of one changed file of a working copy, the
    /// `Diff` `document` names. A `File` is refused as not connected: it has no diff.
    fn diff(
        &self,
        agent: AgentId,
        document: DocumentRef,
    ) -> LocalBoxFuture<'static, Result<FileDiff, LinkError>>;
}

/// The shell's access to [`AgentToolCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait AgentToolCommandsOf: CommandSource {
    /// The reads of an agent's folder: the ones the shell was given, else the
    /// link's; `None` while there is neither.
    fn agent_tool_commands(&self) -> Option<&dyn AgentToolCommands> {
        match self.given().get::<Rc<dyn AgentToolCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .daemon_link()
                .map(|link| link as &dyn AgentToolCommands),
        }
    }

    /// Takes the injected reads of an agent's folder away, as a link that is
    /// gone does: a read is then refused at once. For tests.
    #[cfg(feature = "test-support")]
    fn drop_agent_tool_commands(&mut self) {
        self.given_mut().remove::<Rc<dyn AgentToolCommands>>();
    }
}

impl<T: CommandSource + ?Sized> AgentToolCommandsOf for T {}

impl AgentToolCommands for DaemonLink {
    fn files(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.agent_files(agent, &path).await?) })
            .boxed_local()
    }

    fn changes(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<AgentChanges, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.agent_changes(agent).await?) })
            .boxed_local()
    }

    fn file(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FileText, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.agent_file(agent, &path).await?) })
            .boxed_local()
    }

    fn diff(
        &self,
        agent: AgentId,
        document: DocumentRef,
    ) -> LocalBoxFuture<'static, Result<FileDiff, LinkError>> {
        let DocumentRef::Diff { copy, path, from } = document else {
            return futures::future::ready(Err(LinkError::NotConnected)).boxed_local();
        };
        self.runner()
            .run(move |c, _| async move {
                Ok(c.agent_diff(agent, &copy, &path, from.as_deref()).await?)
            })
            .boxed_local()
    }
}
