//! The commands the agents pane and the Settings pane's repositories send:
//! create, close and deliver an agent, add a repository, switch its source
//! control.

use std::path::Path;
use std::rc::Rc;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, DeliverAnswer, Isolation, Repo,
};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::SandboxChoice;

use super::{CommandSource, DaemonLink, LinkError};

/// The commands the shell's views send to the daemon: the agents pane's
/// create and close, and the Settings pane's add repository and source
/// control switch. [`DaemonLink`] is the production implementation; headless
/// tests inject a fake through `ShellOptions::commands` so they need no
/// daemon.
///
/// The futures are `'static` (a UI executor holds them without borrowing the
/// implementation) and need not be `Send`: the shell awaits them on GPUI's
/// foreground executor.
pub trait AgentCommands {
    /// Creates an agent in `repo_id` with `isolation`, in `sandbox` and under
    /// `program`; `None` leaves each to the daemon's default.
    fn create_agent(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Closes `id`, discarding a container agent's work that was not delivered.
    fn close_agent_discarding(&self, id: AgentId)
        -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Pushes a container agent's branch (`POST /v1/agents/{id}/deliver`).
    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>>;
    /// Adds the local folder at `path`, with the source control `choice`
    /// says. The model learns of it through `Action::RepoAdded`, which the
    /// link sends itself (a fake leaves that to the test).
    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>>;
    /// Turns repository `id`'s source control on (git) or off. The model
    /// learns of the answer through `Action::RepoUpdated`, and of the
    /// feedback settings through `Action::FeedbackSettingsLoaded`, which the
    /// link sends itself (a fake leaves that to the test).
    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>>;
}

/// The shell's access to [`AgentCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait AgentCommandsOf: CommandSource {
    /// The agents' commands (create and close an agent, add a repository): the
    /// ones the shell was given, else the link's; `None` while there is neither.
    fn agent_commands(&self) -> Option<&dyn AgentCommands> {
        match self.given().get::<Rc<dyn AgentCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn AgentCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> AgentCommandsOf for T {}

impl AgentCommands for DaemonLink {
    fn create_agent(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        DaemonLink::create_agent_placed(self, repo_id, isolation, sandbox, program).boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        DaemonLink::close_agent(self, id).boxed_local()
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        DaemonLink::close_agent_discarding(self, id).boxed_local()
    }

    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        DaemonLink::deliver_agent(self, id).boxed_local()
    }

    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        DaemonLink::add_repo(self, path, choice).boxed_local()
    }

    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        DaemonLink::set_source_control(self, id, on).boxed_local()
    }
}
