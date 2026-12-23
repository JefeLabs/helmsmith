//! Opening an agent's CLI: its own Claude Code session, run as the interactive program in a
//! terminal, built from what a turn's process is built from.
//!
//! An open reserves the agent for its CLI first ([`Slot::Cli`]), and every refusal after that
//! lets the agent go, so nothing is kept. Two short windows read differently from the rest:
//! between the reservation and the stored mark, a message is refused as in CLI mode while the
//! agent shows no CLI yet; and between the mark's clearing and the reservation's release at
//! the end, the agent shows no CLI while a message is still refused.
//!
//! Nothing here logs a folder, an argument of the program's line or a variable: the agent's
//! id, the terminal's, the leader's process id, kinds and codes.

use std::sync::Arc;

use chrono::Utc;
use futures::future::BoxFuture;
use helmsmith_contracts::agent::{CliRequest, CliSession, HarnessError, TurnPlace};
use helmsmith_kernel::child_env::ProcessMark;
use helmsmith_kernel::mask::Masker;
use helmsmith_limits_service::StartGate;
use helmsmith_programs_service::Use;
use helmsmith_protocol::agent::{Agent, AgentProgram, TurnMode};
use helmsmith_protocol::cli::{
    BESIDE_A_SIDEKICK, LAST_CLI_UNSETTLED, LIMITS_HOLD, NOT_A_FLOW_STEP, NOT_CLAUDE_CODE,
    NOT_IN_A_BOX, NO_SESSION_YET,
};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::limits::Hold;
use helmsmith_protocol::terminal::{Terminal, TerminalKind, TerminalSize};
use helmsmith_terminals_service::{Launch, TerminalEnd, TerminalError, TerminalService};

use crate::error::{refusal_sentence, TerminalRefusal};
use crate::reservation::Reservation;
use crate::rows::agents::AgentRows;
use crate::rows::cli::{CliClear, CliMark, CliRows};
use crate::turn::{SettingsUnwritten, TURN_SETTINGS_UNWRITTEN};
use crate::{AgentService, ServiceError};

/// How a CLI's end is known: its terminal's, or, after a restart, already ended.
pub(crate) enum CliEnd {
    Live(TerminalEnd),
    /// A CLI a stopped daemon left: the next start imports it.
    #[allow(dead_code)]
    Restart,
}

impl AgentService {
    /// Opens agent `id`'s CLI in a new terminal of `terminals`, of `size`: its own session,
    /// resumed, with a turn's folder, other folders, deny rules, packs, model, effort,
    /// appended prompt and sign-in, in Claude Code's own asking mode. `name` is the route's
    /// read of the agent's name, for the refusals until the agent is read again here.
    /// `flow_step` says whether the agent is a flow run's step agent.
    ///
    /// # Errors
    ///
    /// In this order, each with nothing kept: `turn_in_progress` while a turn runs (or the
    /// agent is held otherwise); `agent_closed`, `agent_not_found`; `folder_busy` for an
    /// in-place agent whose folder another agent's turn holds; `cli_unavailable` with its
    /// sentence (not Claude Code, a container or a sandbox, a flow step, no session yet, the
    /// last CLI's end not stored, Claude Code held, the runtime's limits, a sign-in that does
    /// not resolve, a settings file not written, the program not usable here, a sidekick in
    /// the folder); a terminal's refusal; the store's.
    pub async fn open_cli(
        &self,
        id: AgentId,
        name: &str,
        size: TerminalSize,
        terminals: &TerminalService,
        flow_step: impl FnOnce(&Agent) -> BoxFuture<'static, Result<bool, ServiceError>>,
    ) -> Result<Terminal, ServiceError> {
        let opened = self.open_cli_in(id, name, size, terminals, flow_step).await;
        if let Err(refused) = &opened {
            let (_, code) = refused.status_and_code();
            tracing::info!(agent_id = %id, code, "a CLI was not opened");
        }
        opened
    }

    async fn open_cli_in(
        &self,
        id: AgentId,
        name: &str,
        size: TerminalSize,
        terminals: &TerminalService,
        flow_step: impl FnOnce(&Agent) -> BoxFuture<'static, Result<bool, ServiceError>>,
    ) -> Result<Terminal, ServiceError> {
        // 1. and 2.: the reservation first, then the agent's read, which every step after
        // runs on. A refusal drops the reservation, which lets the agent go.
        let mut reservation = self.reserve_cli(id, name)?;
        let agent = self.open_agent(id).await?;
        reservation.rename_cli(&agent.name);
        if agent.works_in_place() {
            reservation.claim_folder(agent.repo_id)?;
        }
        let session = self.cli_refusal(&agent, flow_step).await?;
        let program = AgentProgram::ClaudeCode;
        // 7.: the sign-in, and the masker CLI's import uses.
        let env = self.admitted_env(program).await.map_err(unavailable)?;
        let masker = Arc::new(Masker::new(&env));
        self.inner.maskers.keep(id, Arc::clone(&masker));
        // 8.: what a turn would be given.
        let setup = match self
            .turn_setup(&agent, &TurnPlace::Host, TurnMode::Agent, None)
            .await?
        {
            Ok(setup) => setup,
            Err(SettingsUnwritten { .. }) => {
                return Err(ServiceError::CliUnavailable(TURN_SETTINGS_UNWRITTEN.into()));
            }
        };
        // 9.: the program's line and environment.
        let request = CliRequest {
            program,
            cwd: setup.cwd.clone(),
            session: CliSession::Resume(session.clone()),
            model: setup.model,
            effort: setup.effort,
            system_prompt_append: setup.system_prompt_append,
            env,
            snapshot: terminals.process_env(),
            copies: setup.copies,
            packs: setup.packs,
        };
        let launch = match self.inner.harness.cli_launch(request).await {
            Ok(launch) => launch,
            Err(HarnessError::ProgramUnavailable { sentence, .. }) => {
                return Err(ServiceError::CliUnavailable(sentence));
            }
            Err(other) => {
                return Err(ServiceError::CliUnavailable(
                    masker.mask(&other.to_string()),
                ));
            }
        };
        // 10. and 11.: taken before the terminal opens, so the mark's time is never later.
        let opened_at = Utc::now();
        let program_launch = Launch::Program {
            kind: TerminalKind::Cli,
            file: launch.file,
            args: launch.args,
            env: launch.env,
            keep: launch.keep,
        };
        let watched = terminals
            .open_watched(id, &setup.cwd, size, &program_launch)
            .map_err(|e| match e {
                TerminalError::SidekickInFolder => {
                    ServiceError::CliUnavailable(BESIDE_A_SIDEKICK.into())
                }
                e => ServiceError::from(TerminalRefusal::from(e)),
            })?;
        drop(program_launch);
        // 12.: the mark, with the process: a restart ends it by its id.
        let process = match watched.leader {
            Some(pid) => tokio::task::spawn_blocking(move || ProcessMark::read(pid))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let mark = CliMark {
            terminal: watched.terminal.id,
            session: Some(session),
            progress: None,
            opened_at,
            folder: setup.cwd,
            config_dir: launch.config_dir,
            process,
        };
        if let Err(e) = self.inner.store.set_cli_mark(id, &mark).await {
            // It may have ended by itself.
            let _ = terminals.close(id, watched.terminal.id).await;
            return Err(e.into());
        }
        tracing::info!(
            agent_id = %id,
            terminal_id = %watched.terminal.id,
            pid = ?watched.leader,
            kind = "cli",
            "a CLI opened"
        );
        // 13.: told, then watched to its end, as work in flight.
        if let Ok(now) = self.open_agent(id).await {
            self.inner.bus.publish(EventKind::AgentUpdated(now));
        }
        let svc = self.clone();
        let end = CliEnd::Live(watched.end);
        self.inner
            .tasks
            .spawn(async move { svc.finish_cli(id, end, reservation).await });
        Ok(watched.terminal)
    }

    /// Steps 3 to 6 of an open: why `agent` gets no CLI now, if it does not; its session when
    /// it does.
    async fn cli_refusal(
        &self,
        agent: &Agent,
        flow_step: impl FnOnce(&Agent) -> BoxFuture<'static, Result<bool, ServiceError>>,
    ) -> Result<String, ServiceError> {
        let refused = |sentence: &str| ServiceError::CliUnavailable(sentence.to_owned());
        if agent.program != AgentProgram::ClaudeCode {
            return Err(refused(NOT_CLAUDE_CODE));
        }
        if !agent.terminal_applies() {
            return Err(refused(NOT_IN_A_BOX));
        }
        if flow_step(agent).await? {
            return Err(refused(NOT_A_FLOW_STEP));
        }
        let Some(session) = agent.harness_session_id.clone() else {
            return Err(refused(NO_SESSION_YET));
        };
        // 4.: the end of the last CLI must be stored first.
        if self.inner.store.cli_mark(agent.id).await?.is_some() {
            return Err(refused(LAST_CLI_UNSETTLED));
        }
        // 5.: Claude Code's hold.
        if let Some(programs) = self.programs() {
            if let Err(held) = programs.admit(AgentProgram::ClaudeCode, Use::Message) {
                return Err(ServiceError::CliUnavailable(refusal_sentence(
                    AgentProgram::ClaudeCode,
                    held,
                )));
            }
        }
        // 6.: the runtime's limits, but the spacing of queued starts.
        if let Some(limits) = self.limits() {
            if limits_hold(&limits.gate().await?, agent.repo_id) {
                return Err(refused(LIMITS_HOLD));
            }
        }
        Ok(session)
    }

    /// The end of agent `id`'s CLI: once it has ended, its mark is cleared and the agent let
    /// go, told on the bus.
    pub(crate) async fn finish_cli(&self, id: AgentId, end: CliEnd, reservation: Reservation) {
        if let CliEnd::Live(end) = end {
            end.ended().await;
        }
        if let Err(e) = self
            .inner
            .store
            .clear_cli_mark(id, CliClear::default())
            .await
        {
            tracing::warn!(agent_id = %id, "the CLI's mark was not cleared: {e}");
        }
        match self.inner.store.get_agent(id).await {
            Ok(Some(agent)) => reservation.release_with(EventKind::AgentUpdated(agent)),
            _ => drop(reservation),
        }
    }
}

/// Whether the runtime's limits hold a CLI of an agent of `repo`: any hold on every start
/// but the spacing of queued starts (which paces the queue, not a person at the keyboard), a
/// disk hold of its repository, or a plan hold of Claude Code.
pub(crate) fn limits_hold(gate: &StartGate, repo: RepoId) -> bool {
    gate.all
        .iter()
        .any(|hold| !matches!(hold, Hold::Spacing { .. }))
        || gate.repos.contains(&repo)
        || gate.programs.contains(&AgentProgram::ClaudeCode)
}

/// A sign-in's or a hold's refusal of CLI, with its sentence.
fn unavailable(e: ServiceError) -> ServiceError {
    match e {
        ServiceError::AgentEnvUnresolved(sentence) | ServiceError::ProgramHeld(sentence) => {
            ServiceError::CliUnavailable(sentence)
        }
        e => e,
    }
}

#[cfg(test)]
mod tests;
