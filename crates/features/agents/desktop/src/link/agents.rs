//! The commands the agents pane and the Settings pane's repositories send:
//! create, close and deliver an agent, add a repository, switch its source
//! control.

use std::future::Future;
use std::path::Path;
use std::rc::Rc;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, CreateAgentRequest, DeliverAnswer, Isolation, Repo,
};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::SandboxChoice;

use super::{logged_client_error, CommandSource, DaemonLink, LinkError};
use crate::model::Action;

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
        AgentLinkCommands::create_agent_placed(self, repo_id, isolation, sandbox, program)
            .boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        AgentLinkCommands::close_agent(self, id).boxed_local()
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        AgentLinkCommands::close_agent_discarding(self, id).boxed_local()
    }

    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        AgentLinkCommands::deliver_agent(self, id).boxed_local()
    }

    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        AgentLinkCommands::add_repo(self, path, choice).boxed_local()
    }

    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        AgentLinkCommands::set_source_control(self, id, on).boxed_local()
    }
}

/// The agents' and repositories' commands on a real link, as `Send` futures that hold no borrow of it: what
/// the trait impls above box, and what tests call on a link.
pub trait AgentLinkCommands {
    /// The commands return `'static` futures, so a UI executor can hold them
    /// without borrowing the link.
    fn create_agent(
        &self,
        repo_id: RepoId,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static;

    /// [`AgentLinkCommands::create_agent`] with the isolation the agent is to have;
    /// `None` leaves it to the daemon's default.
    fn create_agent_isolated(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static;

    /// [`AgentLinkCommands::create_agent_isolated`] with the sandbox the agent is to
    /// be made in and the program it is to run under; `None` leaves each to
    /// the daemon's default.
    fn create_agent_placed(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static;

    /// Adds the repo, with the source control `choice` says, and tells the
    /// UI with `Action::RepoAdded` (repos have no event). The action is sent
    /// from the link's runtime, so it is not lost when the caller drops the
    /// future.
    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> impl Future<Output = Result<Repo, LinkError>> + Send + 'static;

    /// Turns repository `id`'s source control on (git) or off, and tells the
    /// UI with `Action::RepoUpdated`, sent from the link's runtime like
    /// [`AgentLinkCommands::add_repo`]'s. Then it reads the feedback settings again
    /// and sends them as `Action::FeedbackSettingsLoaded`: turning it off for
    /// the meta repository clears that choice, and neither the answer nor an
    /// event says so. The switch stands when that read fails.
    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> impl Future<Output = Result<Repo, LinkError>> + Send + 'static;

    fn close_agent(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<(), LinkError>> + Send + 'static;

    /// Closes `id`, discarding a container agent's work that was not delivered.
    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<(), LinkError>> + Send + 'static;

    /// Pushes a container agent's branch (`POST /v1/agents/{id}/deliver`).
    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<DeliverAnswer, LinkError>> + Send + 'static;
}

impl AgentLinkCommands for DaemonLink {
    fn create_agent(
        &self,
        repo_id: RepoId,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static {
        self.create_agent_isolated(repo_id, None)
    }

    fn create_agent_isolated(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static {
        self.create_agent_placed(repo_id, isolation, None, None)
    }

    fn create_agent_placed(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static {
        self.runner().run(move |c, _| async move {
            Ok(c.create_agent_with(&CreateAgentRequest {
                repo_id,
                base: None,
                program,
                isolation,
                sandbox,
            })
            .await?)
        })
    }

    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> impl Future<Output = Result<Repo, LinkError>> + Send + 'static {
        let path = path.to_owned();
        self.runner().run(move |c, tx| async move {
            let repo = c.add_repo(&path, choice).await?;
            let _ = tx.send(Action::RepoAdded(repo.clone())).await;
            Ok(repo)
        })
    }

    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> impl Future<Output = Result<Repo, LinkError>> + Send + 'static {
        self.runner().run(move |c, tx| async move {
            let repo = c.set_source_control(id, on).await?;
            let _ = tx.send(Action::RepoUpdated(repo.clone())).await;
            match c.feedback_settings().await {
                Ok(settings) => {
                    let _ = tx.send(Action::FeedbackSettingsLoaded(settings)).await;
                }
                Err(e) => tracing::warn!(
                    repo = %id,
                    error = %logged_client_error(&e),
                    "cannot read the feedback settings after a source control switch"
                ),
            }
            Ok(repo)
        })
    }

    fn close_agent(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<(), LinkError>> + Send + 'static {
        self.runner()
            .run(move |c, _| async move { Ok(c.close_agent(id).await?) })
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<(), LinkError>> + Send + 'static {
        self.runner()
            .run(move |c, _| async move { Ok(c.close_agent_discarding(id).await?) })
    }

    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<DeliverAnswer, LinkError>> + Send + 'static {
        self.runner()
            .run(move |c, _| async move { Ok(c.deliver_agent(id).await?) })
    }
}
