//! An agent's terminals: `/v1/agents/{id}/terminals`, and one terminal's socket.
//!
//! Whoever holds the daemon's token may open one, over the loopback port and over HTTPS
//! alike: that is no more than a turn of an agent with no sandbox already allows, and no
//! agent's process is given the token. A terminal is found under its own agent only.
//!
//! Nothing here logs a folder, a size or what is typed or printed.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures::future::BoxFuture;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::cli::{NOT_A_FLOW_STEP, NOT_IN_A_BOX};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::intent::Intent;
use helmsmith_protocol::terminal::{
    OpenTerminalRequest, Terminal, TerminalKind, TerminalList, TerminalSize, MAX_FRAME_BYTES,
};
use helmsmith_terminals_service::{socket, Launch, TerminalError, TerminalService};

use super::agent_files::AgentIntents;
use crate::error::TerminalRefusal;
use crate::{AgentService, ServiceError};
use helmsmith_kernel::child_env::agent_process_env;
use helmsmith_kernel::http::{
    agent_id, detached, path_id, read_body, ApiBytes, ApiError, ApiPath, ApiWs,
};
use helmsmith_kernel::tasks::TaskScope;

/// What the terminals' routes use.
#[derive(Clone)]
pub struct TerminalRoutes {
    pub service: AgentService,
    /// The intents, to tell a flow run's step agent by its intent's origin.
    pub intents: Arc<dyn AgentIntents>,
    /// `None`: this daemon runs no terminals.
    pub terminals: Option<TerminalService>,
    pub tasks: TaskScope,
}

/// The terminals' routes.
pub fn routes(state: TerminalRoutes) -> Router {
    Router::new()
        .route("/v1/agents/{id}/terminals", post(open).get(list))
        .route("/v1/agents/{id}/terminals/{terminal}", delete(close))
        .route("/v1/agents/{id}/terminals/{terminal}/stream", get(stream))
        .with_state(state)
}

impl TerminalRoutes {
    fn terminals(&self) -> Result<TerminalService, TerminalRefusal> {
        self.terminals.clone().ok_or(TerminalRefusal::NoService)
    }

    /// The agent `id`, when it is open and may have a terminal.
    async fn agent(&self, id: AgentId) -> Result<Agent, ServiceError> {
        let agent = self.service.open_agent(id).await?;
        // An intent the store no longer has reads as no intent.
        let intent = match agent.intent_id {
            Some(intent) => self.intents.get_intent(intent).await?,
            None => None,
        };
        match terminal_refusal(&agent, intent.as_ref()) {
            Some(refusal) => Err(refusal.into()),
            None => Ok(agent),
        }
    }

    /// What a terminal of `kind` runs. A sidekick passes a turn's gate: a held Claude Code,
    /// or a sign-in that cannot be resolved, refuses it with `sidekick_unavailable`, whose
    /// sentence names no sign-in. Its environment is a Claude Code turn's
    /// (`agent_process_env`) made from the shell's: its sign-in, with an inherited sign-in of
    /// Claude Code's left out when one is assigned, and no other program's.
    async fn launch(
        &self,
        terminals: &TerminalService,
        kind: TerminalKind,
    ) -> Result<Launch, TerminalRefusal> {
        match kind {
            TerminalKind::Shell => Ok(Launch::Shell),
            TerminalKind::Sidekick => {
                let program = AgentProgram::ClaudeCode;
                let given = self
                    .service
                    .admitted_env(program)
                    .await
                    .map_err(|_| TerminalError::SidekickUnavailable)?;
                let rules = self.service.programs().map(|programs| programs.rules());
                let rules = rules.as_deref().cloned().unwrap_or_default();
                let env = agent_process_env(terminals.process_env(), &given, program, &rules, &[]);
                Ok(Launch::Sidekick { env })
            }
            // Opened by the agents service, which builds its program.
            TerminalKind::Cli => Err(TerminalRefusal::Unavailable),
        }
    }

    /// Opens a terminal of `kind` in the folder of the agent `id`, which holds every working
    /// copy of an agent with a set.
    async fn open(
        &self,
        terminals: &TerminalService,
        id: AgentId,
        size: TerminalSize,
        kind: TerminalKind,
    ) -> Result<Terminal, ServiceError> {
        if kind == TerminalKind::Cli {
            return self.open_cli(terminals, id, size).await;
        }
        let agent = self.agent(id).await?;
        let launch = self.launch(terminals, kind).await?;
        let opened = terminals
            .open(id, &agent.worktree_path, size, &launch)
            .map_err(TerminalRefusal::from)?;
        // An agent closed meanwhile may have had its terminals ended before this one was
        // there, and nothing would end this one with it.
        if let Err(refused) = self.service.open_agent(id).await {
            // It may have ended by itself.
            let _ = terminals.close(id, opened.id).await;
            return Err(refused);
        }
        Ok(opened)
    }
}

impl TerminalRoutes {
    /// Agent `id`'s CLI, opened by the agents service. A refusal of a terminal reads as CLI's
    /// own (`cli_unavailable`), with its sentence.
    async fn open_cli(
        &self,
        terminals: &TerminalService,
        id: AgentId,
        size: TerminalSize,
    ) -> Result<Terminal, ServiceError> {
        let agent = self.agent(id).await.map_err(|refused| match refused {
            ServiceError::Terminal(TerminalRefusal::Unavailable) => {
                ServiceError::CliUnavailable(NOT_IN_A_BOX.into())
            }
            ServiceError::Terminal(TerminalRefusal::FlowStep) => {
                ServiceError::CliUnavailable(NOT_A_FLOW_STEP.into())
            }
            refused => refused,
        })?;
        let intents = Arc::clone(&self.intents);
        let flow_step = move |agent: &Agent| -> BoxFuture<'static, Result<bool, ServiceError>> {
            let intent = agent.intent_id;
            Box::pin(async move {
                let intent = match intent {
                    Some(intent) => intents.get_intent(intent).await?,
                    None => None,
                };
                Ok(intent.as_ref().and_then(Intent::flow_step_origin).is_some())
            })
        };
        self.service
            .open_cli(id, &agent.name, size, terminals, flow_step)
            .await
    }
}

/// Why `agent`, which works on `intent`, may have no terminal. In a container or a sandbox
/// comes first: that is the agent's own, whatever it was made for.
pub(crate) fn terminal_refusal(agent: &Agent, intent: Option<&Intent>) -> Option<TerminalRefusal> {
    if !agent.terminal_applies() {
        return Some(TerminalRefusal::Unavailable);
    }
    intent
        .and_then(Intent::flow_step_origin)
        .map(|_| TerminalRefusal::FlowStep)
}

/// `POST /v1/agents/{id}/terminals`: a new terminal, 201. It runs to its end though the
/// client goes, so no terminal is left that nobody was told of and nobody checked.
async fn open(
    State(s): State<TerminalRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Terminal>), ApiError> {
    let terminals = s.terminals().map_err(ServiceError::from)?;
    let id = agent_id(&id)?;
    let OpenTerminalRequest { size, kind } = read_body(&body, || {
        ApiError::bad_request(
            "the body is a terminal's size and kind: {\"size\": {\"cols\", \"rows\"}, \
             \"kind\": \"shell\" | \"sidekick\" | \"cli\"}",
        )
    })?;
    let routes = s.clone();
    detached(&s.tasks, async move {
        routes.open(&terminals, id, size, kind).await
    })
    .await
    .map(|opened| (StatusCode::CREATED, Json(opened)))
}

/// `GET /v1/agents/{id}/terminals`: the agent's running terminals, oldest first.
async fn list(
    State(s): State<TerminalRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<TerminalList>, ApiError> {
    let terminals = s.terminals().map_err(ServiceError::from)?;
    let agent = s.agent(agent_id(&id)?).await?;
    let terminals = terminals.list(agent.id);
    Ok(Json(TerminalList { terminals }))
}

/// `DELETE /v1/agents/{id}/terminals/{terminal}`: 204 once the terminal has ended.
async fn close(
    State(s): State<TerminalRoutes>,
    ApiPath((id, terminal)): ApiPath<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let terminals = s.terminals().map_err(ServiceError::from)?;
    let (id, terminal) = ids(&id, &terminal)?;
    let agent = s.agent(id).await?;
    terminals.close(agent.id, terminal).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/agents/{id}/terminals/{terminal}/stream`: the terminal's WebSocket
/// ([`socket::serve`]). Every refusal is a plain answer before the upgrade. So is the
/// takeover before it: an upgrade that then fails has let the socket before it go.
async fn stream(
    State(s): State<TerminalRoutes>,
    ApiPath((id, terminal)): ApiPath<(String, String)>,
    ApiWs(ws): ApiWs,
) -> Result<Response, ApiError> {
    let terminals = s.terminals().map_err(ServiceError::from)?;
    let (id, terminal) = ids(&id, &terminal)?;
    let agent = s.agent(id).await?;
    let attachment = terminals
        .attach(agent.id, terminal)
        .await
        .map_err(refused)?;
    Ok(ws
        // One past the limit is read, to be refused with a word ([`socket::serve`]); a
        // larger one closes the socket.
        .max_message_size(MAX_FRAME_BYTES + 1)
        .on_upgrade(move |socket| socket::serve(socket, attachment)))
}

fn ids(agent: &str, terminal: &str) -> Result<(AgentId, TerminalId), ApiError> {
    Ok((agent_id(agent)?, path_id(terminal, "terminal")?))
}

fn refused(e: helmsmith_terminals_service::TerminalError) -> ApiError {
    ServiceError::from(TerminalRefusal::from(e)).into()
}

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use helmsmith_protocol::agent::{Isolation, Repo, SourceControl};
    use helmsmith_protocol::ids::{FlowRunId, IntentId, RepoId};
    use helmsmith_protocol::intent::{FlowStepOrigin, IntentOrigin, IntentState};
    use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};

    use super::*;
    use crate::fixtures::{agent_with_no_set, intent_in};

    #[test]
    fn the_refusal_names_containers_sandboxes_and_flow_steps() {
        let repo = Repo {
            id: RepoId::new(),
            path: "/path/to/shop-web".into(),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: chrono::Utc::now(),
        };
        let persons = intent_in(repo.id, "a-fix", IntentState::Sent, false);
        let step = Intent {
            id: IntentId::new(),
            origin: Some(IntentOrigin::FlowStep(FlowStepOrigin {
                run_id: FlowRunId::new(),
                node_id: "a".into(),
            })),
            ..persons.clone()
        };
        let worktree = Agent {
            isolation: Isolation::Worktree,
            ..agent_with_no_set(&repo, "/path/to/worktree".into())
        };
        let contained = Agent {
            isolation: Isolation::Container,
            ..worktree.clone()
        };
        let boxed = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            }),
            has_set: true,
            ..worktree.clone()
        };
        let unavailable = Some(TerminalRefusal::Unavailable);
        for (what, agent, intent, refusal) in [
            ("no intent", &worktree, None, None),
            ("a person's intent", &worktree, Some(&persons), None),
            ("a container", &contained, None, unavailable),
            ("a sandbox with a set", &boxed, Some(&persons), unavailable),
            (
                "a flow's step",
                &worktree,
                Some(&step),
                Some(TerminalRefusal::FlowStep),
            ),
            (
                "a step in a container",
                &contained,
                Some(&step),
                unavailable,
            ),
        ] {
            assert_eq!(terminal_refusal(agent, intent), refusal, "{what}");
        }
    }
}
