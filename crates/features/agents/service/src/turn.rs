use std::path::{Path, PathBuf};

use helmsmith_protocol::agent::{Effort, TurnMode, KEY_SOURCE_NOTICE, SETTINGS_KEY_NOTICE};
use helmsmith_protocol::chat::{ChatFrame, LiveKind};
use helmsmith_protocol::parts::{NoticeSeverity, PartKind};

use super::containers::is_container;
use super::key_source::KeyTurn;
use super::*;
use crate::copy_settings::{gather_deny, Gathered, OtherCopy};
use crate::rows::agents::AgentRows;
use crate::rows::messages::{MessageRows, NewMessage};
use crate::rows::working_copies::{unit_of, WorkingCopyRows};
use crate::turn_watch::{TurnOver, TurnStopping, STOPPED_BY_THE_FLOW};
use crate::working_copies::turn_folders;
use helmsmith_contracts::agent::{PackMount, ProgramBinding, TurnCopies, TurnPacks, TurnPlace};
use helmsmith_contracts::isolation::container::PACKS_INSIDE;
use helmsmith_isolation_service::sandbox::{inside_clone, SandboxTurnEnd};
use helmsmith_kernel::paths::write_turn_settings;
use helmsmith_programs_service::{ProgramService, Unusable};
use helmsmith_repositories_service::meta::{readable_meta_repo, ReadMeta};
use helmsmith_repositories_service::rows::repos::RepoRows;
use tokio_util::sync::CancellationToken;

/// The line the turn's start carries for each copy in `Gathered::unread`.
pub const DENY_RULES_UNREAD: &str =
    "Could not read {name}'s Claude Code settings, so its deny rules do not apply to this turn.";
/// The line the turn's start carries for each copy in `Gathered::partial`.
pub const DENY_RULES_PARTIAL: &str =
    "Some of {name}'s Claude Code deny rules could not be read, so they do not apply to this turn.";
/// The failure of a turn whose settings file could not be written: the program never starts
/// without the rules gathered for it.
pub const TURN_SETTINGS_UNWRITTEN: &str =
    "Could not prepare this turn's Claude Code settings, so the turn did not start.";

/// A turn's settings file could not be written ([`TURN_SETTINGS_UNWRITTEN`]); the error's
/// kind is logged where it happened. `own_model`: the agent's own model was chosen for it.
pub(crate) struct SettingsUnwritten {
    pub(crate) own_model: bool,
}

/// What a turn's process is assembled from, beside its prompt, mode and environment: the
/// one place a turn's and a CLI's are made. `Debug` prints counts and whether each is set.
pub(crate) struct TurnSetup {
    pub(crate) cwd: PathBuf,
    pub(crate) copies: TurnCopies,
    pub(crate) packs: TurnPacks,
    pub(crate) model: Option<String>,
    /// The model is the agent's own, not its program's.
    pub(crate) own_model: bool,
    pub(crate) effort: Option<Effort>,
    pub(crate) system_prompt_append: Option<String>,
}

impl std::fmt::Debug for TurnSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnSetup")
            .field("copies", &self.copies)
            .field("packs", &self.packs)
            .field("model", &self.model.is_some())
            .field("own_model", &self.own_model)
            .field("effort", &self.effort.is_some())
            .field("system_prompt_append", &self.system_prompt_append.is_some())
            .finish_non_exhaustive()
    }
}

/// What [`AgentService::send_message_once`] did with its message.
#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    /// Stored, and its turn started.
    Started(ChatMessage),
    /// The agent had it already: nothing was sent.
    AlreadySent(ChatMessage),
}

impl Sent {
    /// The message, stored now or before.
    pub fn into_message(self) -> ChatMessage {
        match self {
            Sent::Started(message) | Sent::AlreadySent(message) => message,
        }
    }
}

/// What a turn is started with, beside its agent and its claim.
struct TurnStart {
    program: AgentProgram,
    text: String,
    mode: TurnMode,
    env: AgentEnv,
    place: TurnPlace,
    /// The id its user message is stored under, when its caller chose one.
    once: Option<MessageId>,
}

impl AgentService {
    /// Records the user's message and starts a turn, returning the message.
    /// Agents in any open state may be messaged (a `Dead` agent resumes its
    /// session); only one turn per agent runs at a time, and only one among
    /// the agents that work in place in one plain folder: while another's
    /// runs, the message is refused with `FolderBusy` and not kept.
    ///
    /// A message to an agent whose program is held is refused with
    /// `ProgramHeld` and not kept (a probing program lets it through).
    ///
    /// Once the agent (and its folder) is claimed, the agent environment is
    /// resolved ([`Self::agent_env`]); while it does not resolve, the message
    /// is refused with `AgentEnvUnresolved` and not kept. The turn is given
    /// its variables, and what it prints is masked.
    ///
    /// The turn runs in Agent mode ([`Self::send_message_as`]).
    ///
    /// # Errors
    ///
    /// As [`Self::send_message_as`]; a mode is never refused.
    pub async fn send_message(
        &self,
        id: AgentId,
        text: String,
    ) -> Result<ChatMessage, ServiceError> {
        self.send_message_as(id, text, TurnMode::Agent).await
    }

    /// As `send_message`, with the person's mode.
    ///
    /// Once the agent is claimed and before anything else, a mode its
    /// program does not offer is refused with `ModeUnsupported`, and Ask or
    /// Plan for an agent in a Strands Box with `ModeUnavailable`: nothing is
    /// kept and nothing starts. The person's message is kept with its mode.
    ///
    /// # Errors
    ///
    /// `ModeUnsupported` and `ModeUnavailable` as above; then as
    /// `send_message`: `agent_not_found`, `agent_closed`, `turn_in_progress`,
    /// `FolderBusy`, `ProgramUnavailable`, `ProgramHeld`,
    /// `AgentEnvUnresolved`, a refusal of the agent's container or sandbox,
    /// and the store's.
    pub async fn send_message_as(
        &self,
        id: AgentId,
        text: String,
        mode: TurnMode,
    ) -> Result<ChatMessage, ServiceError> {
        self.send_as_once(id, text, mode, None)
            .await
            .map(Sent::into_message)
    }

    /// As `send_message`, with the user's message stored under `message_id`: when this
    /// agent already has a message of that id, nothing is sent and it is answered
    /// `AlreadySent`. It is looked for before the agent is claimed (so a send again while
    /// that message's turn runs is answered so, not `turn_in_progress`) and again under
    /// the claim. `env` given: as [`Self::send_message_with`], else as
    /// [`Self::send_message`].
    ///
    /// # Errors
    ///
    /// `MessageIdTaken` when another agent has a message of that id (never the store's
    /// raw refusal of a taken key); the rest as `send_message` or `send_message_with`.
    pub async fn send_message_once(
        &self,
        id: AgentId,
        text: String,
        message_id: MessageId,
        env: Option<AgentEnv>,
    ) -> Result<Sent, ServiceError> {
        if let Some(kept) = self.kept_once(id, Some(message_id)).await? {
            return Ok(Sent::AlreadySent(kept));
        }
        let sent = match env {
            Some(env) => self.send_with_once(id, text, env, Some(message_id)).await,
            None => {
                self.send_as_once(id, text, TurnMode::Agent, Some(message_id))
                    .await
            }
        };
        match sent {
            // Another writer took the id between the look and the store.
            Err(ServiceError::Store(e)) => match self.kept_once(id, Some(message_id)).await? {
                Some(kept) => Ok(Sent::AlreadySent(kept)),
                None => Err(ServiceError::Store(e)),
            },
            other => other,
        }
    }

    /// The message `once` names when this agent has it; `MessageIdTaken` when another
    /// agent has it; `None` when there is none, or no id.
    async fn kept_once(
        &self,
        id: AgentId,
        once: Option<MessageId>,
    ) -> Result<Option<ChatMessage>, ServiceError> {
        let Some(message_id) = once else {
            return Ok(None);
        };
        match self.inner.store.message_by_id(message_id).await? {
            Some(kept) if kept.agent_id == id => Ok(Some(kept)),
            Some(_) => Err(ServiceError::MessageIdTaken),
            None => Ok(None),
        }
    }

    /// Body of [`Self::send_message_as`], the user's message stored under `once` when
    /// given.
    async fn send_as_once(
        &self,
        id: AgentId,
        text: String,
        mode: TurnMode,
        once: Option<MessageId>,
    ) -> Result<Sent, ServiceError> {
        let (agent, reservation) = self.reserve_turn(id).await?;
        if let Some(kept) = self.kept_once(id, once).await? {
            return Ok(Sent::AlreadySent(kept));
        }
        if let Err(refused) = self.mode_refusal(&agent, mode) {
            // By its code and the mode's word, never the sentence.
            tracing::debug!(
                agent_id = %id,
                mode = mode.word(),
                code = refused.status_and_code().1,
                "a message was refused for its mode"
            );
            return Err(refused);
        }
        let mut binding = None;
        // Once the agent is claimed and before its environment resolves: a
        // program that cannot run keeps nothing, and the dropped reservation
        // releases the agent and its folder.
        if let Some(programs) = self.programs() {
            if let Err(unusable) = usable_for_message(&programs, &agent, &mut binding).await {
                let refused = ServiceError::ProgramUnavailable(unusable.for_message());
                self.log_refusal(id, &refused);
                return Err(refused);
            }
            self.inner
                .program_refusal_warned
                .store(false, Ordering::Relaxed);
            // A held program keeps nothing: refused before the message is
            // kept and before the environment resolves.
            if let Err(held) = programs.admit(agent.program, Use::Message) {
                let refused = ServiceError::ProgramHeld(refusal_sentence(agent.program, held));
                self.log_held_refusal(id, agent.program, &refused);
                return Err(refused);
            }
            self.inner
                .held_warned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&agent.program);
        }
        let env = match self.agent_env(agent.program).await {
            Ok(env) => env,
            Err(e @ ServiceError::ProgramHeld(_)) => {
                // A hold the source made while it resolved: logged as any
                // refusal for a hold, not as the environment's.
                self.log_held_refusal(id, agent.program, &e);
                return Err(e);
            }
            Err(e) => {
                self.log_refusal(id, &e);
                return Err(e);
            }
        };
        // A container agent's work, sign-in and engine are checked before its
        // message is kept; a refusal drops the reservation.
        let place = match self.turn_place(&agent, binding.as_ref(), &env, true).await {
            Ok(place) => place,
            Err(e) => {
                self.log_refusal(id, &e);
                return Err(e);
            }
        };
        let turn = TurnStart {
            program: agent.program,
            text,
            mode,
            env,
            place,
            once,
        };
        self.start_turn(id, turn, reservation)
            .await
            .map(Sent::Started)
    }

    /// Whether `agent` may run a turn in `mode`: a mode its program's
    /// manifest does not name is `ModeUnsupported` (with no program status
    /// connected, every mode passes), and Ask or Plan in a Strands Box is
    /// `ModeUnavailable`.
    fn mode_refusal(&self, agent: &Agent, mode: TurnMode) -> Result<(), ServiceError> {
        if self
            .programs()
            .is_some_and(|programs| !programs.modes_of(agent.program).contains(&mode))
        {
            return Err(ServiceError::ModeUnsupported);
        }
        let in_a_box = agent
            .sandbox
            .is_some_and(|sandbox| sandbox.provider == SandboxKind::StrandsBox);
        if mode != TurnMode::Agent && in_a_box {
            return Err(ServiceError::ModeUnavailable);
        }
        Ok(())
    }

    /// `send_message` with an environment resolved already: an intent's
    /// start resolves it once, before it makes anything, and gives it to its
    /// agent's first message, which does not ask the source again.
    ///
    /// # Errors
    ///
    /// As `send_message`'s, but for the environment's.
    pub async fn send_message_with(
        &self,
        id: AgentId,
        text: String,
        env: AgentEnv,
    ) -> Result<ChatMessage, ServiceError> {
        self.send_with_once(id, text, env, None)
            .await
            .map(Sent::into_message)
    }

    /// Body of [`Self::send_message_with`], the user's message stored under `once` when
    /// given.
    async fn send_with_once(
        &self,
        id: AgentId,
        text: String,
        env: AgentEnv,
        once: Option<MessageId>,
    ) -> Result<Sent, ServiceError> {
        let (agent, reservation) = self.reserve_turn(id).await?;
        if let Some(kept) = self.kept_once(id, once).await? {
            return Ok(Sent::AlreadySent(kept));
        }
        let mut binding = None;
        if let Some(programs) = self.programs() {
            // With no programs service the binding stays `None`, and `turn_place`
            // answers `NOT_INSTALLED` for a container agent: no engine is
            // connected either, so nothing could run its container.
            if is_container(&agent) {
                binding = Some(programs.binding(agent.program).map_err(|unusable| {
                    ServiceError::ProgramUnavailable(unusable.for_message())
                })?);
            }
        }
        // An intent's start is not a person's press: it takes the engine's
        // kept answer, as its making did. Its turns run in Agent mode.
        let place = self
            .turn_place(&agent, binding.as_ref(), &env, false)
            .await?;
        let turn = TurnStart {
            program: agent.program,
            text,
            mode: TurnMode::Agent,
            env,
            place,
            once,
        };
        self.start_turn(id, turn, reservation)
            .await
            .map(Sent::Started)
    }

    /// Claims open agent `id` for a turn, and the folder too for an agent
    /// that works in place; the agent it loaded comes beside the claim.
    pub(super) async fn reserve_turn(
        &self,
        id: AgentId,
    ) -> Result<(Agent, Reservation), ServiceError> {
        let mut reservation = self.reserve(id, Slot::Turn)?;
        // A CLI's given-up warning still owed is written before any turn runs.
        self.settle_owed_warning(id).await?;
        let agent = self.open_agent(id).await?;
        // An agent made while its repository had source control keeps its
        // own worktree, so only one that works in place takes the folder.
        if agent.works_in_place() {
            reservation.claim_folder(agent.repo_id)?;
        }
        Ok((agent, reservation))
    }

    /// Records the user's message, with its mode, under `turn.once` when given or else
    /// a new id, and spawns its turn, given `turn.env`. The id is made first, so the row
    /// goes on the hub under its own turn.
    async fn start_turn(
        &self,
        id: AgentId,
        turn: TurnStart,
        reservation: Reservation,
    ) -> Result<ChatMessage, ServiceError> {
        let TurnStart {
            program,
            text,
            mode,
            env,
            place,
            once,
        } = turn;
        let message_id = once.unwrap_or_else(MessageId::new);
        let appended = self.append_with_id(id, message_id, &text, mode).await;
        let message = match appended {
            Ok(message) => message,
            Err(e) => {
                // A sandbox was begun for this turn (its secrets given, its
                // sandbox started), and no turn will end to clear it up.
                if let TurnPlace::Sandboxed(run) = place {
                    self.clear_up_unsent_turn(run, reservation);
                }
                return Err(e);
            }
        };
        // Nothing below awaits before the spawn, so a caller that stops waiting
        // cannot leave a recorded message without a turn. The task sets `Working`.
        let svc = self.clone();
        let message_id = message.id;
        let stopping = self.register_turn_stop(id);
        self.inner.tasks.spawn(async move {
            svc.run_turn(
                id,
                program,
                message_id,
                text,
                mode,
                env,
                place,
                (reservation, stopping),
            )
            .await
        });
        Ok(message)
    }

    /// Logs a message refused for its environment by the failure's class and
    /// the agent, never its sentence: at `warn` for the first refusal since
    /// an environment last resolved, else at `debug`.
    pub(super) fn log_refusal(&self, id: AgentId, e: &ServiceError) {
        let logged = e.logged();
        let flag = match e {
            ServiceError::ProgramUnavailable(_) => &self.inner.program_refusal_warned,
            _ => &self.inner.refusal_warned,
        };
        if flag.swap(true, Ordering::Relaxed) {
            tracing::debug!(agent_id = %id, "{logged}");
        } else {
            tracing::warn!(agent_id = %id, "{logged}");
        }
    }

    /// Logs a message refused for its program's hold by the class and the
    /// agent, never the sentence (it holds the program's name and the hold's
    /// kind only; a log line is by class): at `warn` the first time for
    /// `program` since a message of it was last admitted, else at `debug`.
    /// Not [`Self::log_refusal`]: its flags are the environment's and the
    /// program's, and a held program has a set of its own.
    pub(super) fn log_held_refusal(&self, id: AgentId, program: AgentProgram, e: &ServiceError) {
        let logged = e.logged();
        let first = self
            .inner
            .held_warned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(program);
        if first {
            tracing::warn!(agent_id = %id, "{logged}");
        } else {
            tracing::debug!(agent_id = %id, "{logged}");
        }
    }

    /// Number of agents with a turn in flight (state `Working` or `Quiet`).
    pub fn running_agent_count(&self) -> usize {
        self.inner
            .reserved()
            .agents
            .values()
            .filter(|slot| **slot == Slot::Turn)
            .count()
    }

    /// The agents with a turn in flight, as [`Self::running_agent_count`]
    /// counts them.
    pub fn agents_with_turns(&self) -> Vec<AgentId> {
        self.inner
            .reserved()
            .agents
            .iter()
            .filter(|(_, slot)| **slot == Slot::Turn)
            .map(|(id, _)| *id)
            .collect()
    }

    /// Whether a turn is in flight for agent `id`: from the moment
    /// `send_message` accepts the message until the turn's final state is
    /// recorded. That is state `Working` or `Quiet`, plus the instant before
    /// the turn's task records `Working`.
    pub fn turn_in_flight(&self, id: AgentId) -> bool {
        self.inner.reserved().agents.get(&id) == Some(&Slot::Turn)
    }

    /// A turn is in flight among the in-place agents of `repo`: from the
    /// moment `send_message` accepts its message until its final state is
    /// recorded, as [`Self::turn_in_flight`] says of the agent.
    pub fn folder_busy(&self, repo: RepoId) -> bool {
        self.inner.reserved().folders.contains(&repo)
    }

    /// Whether agent `id` is held for its CLI: from the open until what CLI did is in the
    /// chat. It is no turn: [`Self::turn_in_flight`] is false meanwhile.
    pub fn in_cli(&self, id: AgentId) -> bool {
        self.inner.reserved().agents.get(&id) == Some(&Slot::Cli)
    }

    /// Holds agent `id`'s CLI until its first turn has ended: an operation made it, and sends
    /// its first message next. A refused open says [`AUTOMATIC_START`]. A close of the agent
    /// lets it go too.
    ///
    /// [`AUTOMATIC_START`]: helmsmith_protocol::cli::AUTOMATIC_START
    pub fn hold_cli_until_first_turn(&self, id: AgentId) {
        self.inner.reserved().starting.insert(id);
    }

    /// Whether agent `id`'s CLI waits for its first turn ([`Self::hold_cli_until_first_turn`]).
    pub fn cli_held_for_first_turn(&self, id: AgentId) -> bool {
        self.inner.reserved().starting.contains(&id)
    }

    /// Atomically claims `id` for `slot`, failing if it is already claimed.
    pub(super) fn reserve(&self, id: AgentId, slot: Slot) -> Result<Reservation, ServiceError> {
        self.reserve_named(id, slot, None)
    }

    /// Atomically claims `id` for its CLI, under `name` for the refusals meanwhile, failing
    /// if it is already claimed.
    pub(crate) fn reserve_cli(&self, id: AgentId, name: &str) -> Result<Reservation, ServiceError> {
        self.reserve_named(id, Slot::Cli, Some(name))
    }

    fn reserve_named(
        &self,
        id: AgentId,
        slot: Slot,
        name: Option<&str>,
    ) -> Result<Reservation, ServiceError> {
        let mut guard = self.inner.reserved();
        let reserved = &mut *guard;
        if slot == Slot::Cli && reserved.starting.contains(&id) {
            return Err(ServiceError::CliUnavailable(
                helmsmith_protocol::cli::AUTOMATIC_START.to_owned(),
            ));
        }
        match reserved.agents.entry(id) {
            Entry::Occupied(held) => Err(match held.get() {
                // A change of the program's sign-in folder answers as a
                // turn does: the caller tries again when it ends.
                Slot::Turn | Slot::SignInChange => ServiceError::TurnInProgress,
                Slot::Delivering => ServiceError::DeliveryInProgress,
                Slot::Cleaning => ServiceError::SandboxCleaning,
                Slot::Closing => ServiceError::AgentClosed,
                Slot::Cli => ServiceError::InCli {
                    name: reserved.cli_names.get(&id).cloned().unwrap_or_default(),
                },
            }),
            Entry::Vacant(free) => {
                free.insert(slot);
                if let Some(name) = name {
                    reserved.cli_names.insert(id, name.to_owned());
                }
                Ok(Reservation {
                    inner: Arc::clone(&self.inner),
                    id,
                    folder: None,
                    armed: true,
                })
            }
        }
    }

    /// Stores a row of `role` saying `text`, during the turn `turn`, and
    /// publishes it on the bus and the hub.
    pub(super) async fn append(
        &self,
        id: AgentId,
        turn: MessageId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, ServiceError> {
        let store = &self.inner.store;
        self.store_new_row(id, Some(turn), || {
            store.append_message_as(id, role, text, None)
        })
        .await
    }

    /// The user's message stored under `message_id`, with its mode, and
    /// published on the bus and on the hub under its own turn.
    async fn append_with_id(
        &self,
        id: AgentId,
        message_id: MessageId,
        text: &str,
        mode: TurnMode,
    ) -> Result<ChatMessage, ServiceError> {
        let store = &self.inner.store;
        self.store_new_row(id, Some(message_id), || {
            store.append_message_with_id(id, message_id, Role::User, text, Some(mode))
        })
        .await
    }

    /// Persists `state` and returns the updated agent, without publishing.
    pub(super) async fn persist_state(
        &self,
        id: AgentId,
        state: AgentState,
    ) -> Result<Agent, ServiceError> {
        self.inner.store.update_agent_state(id, state).await?;
        self.inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)
    }

    pub(super) async fn set_state(
        &self,
        id: AgentId,
        state: AgentState,
    ) -> Result<(), ServiceError> {
        let agent = self.persist_state(id, state).await?;
        self.inner.bus.publish(EventKind::AgentUpdated(agent));
        Ok(())
    }

    /// Owns the turn from start to final state. Store errors and panics inside
    /// the turn are recorded as a failure, so the agent always ends `Done` or `Dead`.
    ///
    /// The turn has one [`Masker`], made from `env`: it masks the turn's
    /// stream, and each failure that does not come through it, before that
    /// is kept or logged.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_turn(
        self,
        id: AgentId,
        program: AgentProgram,
        message_id: MessageId,
        prompt: String,
        mode: TurnMode,
        env: AgentEnv,
        place: TurnPlace,
        (reservation, stopping): (Reservation, TurnStopping),
    ) {
        let masker = Arc::new(Masker::new(&env));
        // Kept for the agent's file reads, in place of the one before.
        self.inner.maskers.keep(id, Arc::clone(&masker));
        let key_turn = self.key_turn(program, mode, &env, &place);
        let mut watch = RunWatch::default();
        // Read before `place` moves into the turn: a container's or a
        // sandbox's turn signs in with the token or the variable it carries,
        // so its sign-in readings are another's and are never noted (they
        // must not hold the host's agents). A container turn's limit and
        // failing readings count as any turn's; a sandboxed turn's usage
        // limit and answers count as a host turn's do, but its refusals, and
        // a failure before the program began, do not, since the sandbox
        // itself may have caused them.
        let signs_in_inside = place.signs_in_inside();
        // The run and the turn's start, kept for the tool's after-steps.
        let sandboxed = match &place {
            TurnPlace::Sandboxed(run) => Some((run.clone(), Utc::now())),
            _ => None,
        };
        let mut parts = TurnParts::new();
        let stop = stopping.token.clone();
        let started = ChatFrame::TurnStarted {
            turn: message_id,
            mode,
        };
        self.inner.deltas.publish(id, Some(message_id), started);
        let outcome = AssertUnwindSafe(self.drive_turn(
            id,
            message_id,
            prompt,
            mode,
            env,
            place,
            &masker,
            &mut watch,
            (&mut parts, &stop),
        ))
        .catch_unwind()
        .await;
        // What the run's end says is read before anything below can wake the
        // scheduler, and a store error or a panic counts nothing. However the
        // turn ended, the parts it left open are closed, before the sandbox's
        // after-steps and the end state.
        let (end, run_end, signal) = self
            .turn_outcome(
                id,
                message_id,
                outcome,
                mode,
                key_turn.as_ref(),
                &watch,
                &mut parts,
                &masker,
            )
            .await;
        // However the turn ended, and before the end state is published: the
        // tool's after-steps, and the record stored. The agent's slot is held
        // until they end.
        // The clearing up again the tool may ask for waits until the agent is
        // let go, below: its wait never begins while this turn holds the agent.
        let mut again = None;
        if let Some((run, started_at)) = sandboxed {
            let done = matches!(end, TurnEnd::Done);
            let turn = SandboxTurnEnd {
                done,
                ended_by_itself: done && watch.has_run_out(),
                stopping: self.inner.tasks.token().is_cancelled(),
            };
            again = self
                .after_sandboxed_turn(message_id, run, started_at, turn, &masker)
                .await;
        }
        // Before the agent is released: the release wakes the scheduler,
        // which must not start another intent into a program that this end
        // just held. The program's own hold reads the end first, then the
        // agents' source, so the more specific reason is the last word.
        self.record_run_end(program, run_end, id).await;
        if let Some(signal) = signal.filter(|_| !signs_in_inside) {
            self.note_turn(program, signal).await;
        }
        self.touch_unit_copies(id).await;
        let over = match end {
            TurnEnd::Done => TurnOver::Done,
            TurnEnd::Dead => TurnOver::Dead,
            TurnEnd::Stopped => TurnOver::Stopped,
        };
        match self.persist_state(id, end.state()).await {
            Ok(agent) => {
                let ended = end.frame(message_id);
                reservation.release_turn(EventKind::AgentUpdated(agent.clone()), message_id, ended);
                self.tell_ended(&agent, message_id, over).await;
            }
            Err(e) => {
                tracing::error!(
                    agent_id = %id,
                    "could not record the end of a turn: {}",
                    masker.mask_for_log(&e.logged())
                );
                reservation.release_turn_ending(message_id, TurnEnd::Dead.frame(message_id));
            }
        }
        self.inner.deltas.prune(id);
        // Its end is kept: a stop waiting on it returns.
        drop(stopping);
        if let Some(again) = again {
            self.clean_again_later(again);
        }
    }

    /// At a turn's end, however it ended: for an agent that works in its
    /// unit's working copies, every live copy of the unit is marked used now.
    /// A failure is logged by the agent's id and the store error's kind, and
    /// changes nothing else.
    async fn touch_unit_copies(&self, id: AgentId) {
        let store = &self.inner.store;
        let touched = match store.get_agent(id).await {
            Ok(Some(agent)) if agent.has_set => match unit_of(&agent) {
                Some(unit) => store.touch_copies(unit, Utc::now()).await.map(drop),
                None => Ok(()),
            },
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = touched {
            tracing::warn!(
                agent_id = %id,
                class = e.class(),
                "could not mark the working copies used at a turn's end"
            );
        }
    }

    /// What `drive_turn` gave, as the turn's end and what it says to the
    /// program's hold and the agents' source: a store error or a panic is
    /// recorded as a failure ([`Self::abort_turn`]) and counts nothing; a
    /// turn that ended tells what it read of its key
    /// ([`Self::tell_key_source`]). Then, however it ended, the parts the turn
    /// fenced by `fence` left open are closed ([`Self::end_turn_parts`]).
    #[allow(clippy::too_many_arguments)]
    async fn turn_outcome(
        &self,
        id: AgentId,
        fence: MessageId,
        outcome: Result<Result<TurnEnd, ServiceError>, Box<dyn std::any::Any + Send>>,
        mode: TurnMode,
        key_turn: Option<&KeyTurn>,
        watch: &RunWatch,
        parts: &mut TurnParts,
        masker: &Masker,
    ) -> (TurnEnd, RunEnd, Option<TurnSignal>) {
        let ended = match outcome {
            Ok(Ok(end)) => {
                let run_end = self.run_end_of(&end, watch, mode);
                let signal = self.signal_of(&end, watch, mode);
                // After the turn's reply or its failure, before its end.
                self.tell_key_source(id, fence, key_turn, watch, masker)
                    .await;
                (end, run_end, signal)
            }
            Ok(Err(e)) => {
                let (cause, logged) = (e.to_string(), e.logged());
                let end = self
                    .abort_turn(id, fence, parts, &cause, &logged, masker)
                    .await;
                (end, RunEnd::NotCounted, None)
            }
            Err(panic) => {
                let cause = helmsmith_kernel::lifecycle::panic_message(&*panic);
                let end = self
                    .abort_turn(id, fence, parts, &cause, &cause, masker)
                    .await;
                (end, RunEnd::NotCounted, None)
            }
        };
        self.end_turn_parts(id, fence, parts, masker).await;
        ended
    }

    /// How a turn's end reads for its program's hold: a turn that completed
    /// answered; one that died is read from what its events said, unless the
    /// daemon was stopping (a stop is not the program's fault), or it is a
    /// refusal that [`signed_in_apart`] sets aside.
    pub(crate) fn run_end_of(&self, end: &TurnEnd, watch: &RunWatch, mode: TurnMode) -> RunEnd {
        match end {
            TurnEnd::Done => watch.completed(),
            TurnEnd::Stopped => RunEnd::NotCounted,
            TurnEnd::Dead if self.inner.tasks.token().is_cancelled() => RunEnd::NotCounted,
            TurnEnd::Dead => match watch.failed() {
                RunEnd::Refused if signed_in_apart(mode, watch) => RunEnd::NotCounted,
                run_end => run_end,
            },
        }
    }

    /// What a turn's end tells the agents' source: what its stream read, unless
    /// the daemon was stopping (a stop is not the program's fault), the
    /// stream never started, or [`signed_in_apart`] sets the turn aside.
    pub(crate) fn signal_of(
        &self,
        end: &TurnEnd,
        watch: &RunWatch,
        mode: TurnMode,
    ) -> Option<TurnSignal> {
        match end {
            TurnEnd::Dead if self.inner.tasks.token().is_cancelled() => None,
            TurnEnd::Stopped => None,
            _ if signed_in_apart(mode, watch) => None,
            TurnEnd::Done | TurnEnd::Dead => watch.signal(),
        }
    }

    /// A turn's model: the agent's own (`own`), else Agent defaults' for
    /// `program` (`defaults`), each only when it is a model name; with
    /// neither, the harness gives the provider's default. With it, whether
    /// the model is the agent's own and differs from the program's default:
    /// Agent defaults' model when it is a model name, else the provider's
    /// default model (none without a program status connected). A stored
    /// default is compared without being logged: it is logged, as before,
    /// only when the turn falls back to it.
    fn turn_model(
        &self,
        program: AgentProgram,
        own: Option<String>,
        defaults: Option<String>,
    ) -> (Option<String>, bool) {
        let notes = &self.inner.model_notes;
        let Some(own) = helmsmith_contracts::agent::read_model(own, "a turn", notes) else {
            return (
                helmsmith_contracts::agent::read_model(defaults, "a turn", notes),
                false,
            );
        };
        let default = defaults
            .filter(|model| helmsmith_protocol::agent::is_model_name(model))
            .or_else(|| {
                self.programs()
                    .and_then(|programs| programs.default_model(program))
            });
        let differs = default.as_deref() != Some(own.as_str());
        (Some(own), differs)
    }

    /// What a turn of `program` in `mode` runs under, as the key-source
    /// notice compares it: the names of the program's sign-in variables in
    /// `env`, never a value. `None` for a turn in a container or a sandbox
    /// ([`TurnPlace::signs_in_inside`]): it signs in with what its container
    /// or sandbox carries, and its sign-in readings are never noted either.
    fn key_turn(
        &self,
        program: AgentProgram,
        mode: TurnMode,
        env: &AgentEnv,
        place: &TurnPlace,
    ) -> Option<KeyTurn> {
        if place.signs_in_inside() {
            return None;
        }
        let rules = self.programs().map(|programs| programs.rules());
        let sign_in = env
            .names()
            .filter(|name| rules.as_ref().and_then(|rules| rules.program_of(name)) == Some(program))
            .map(str::to_owned)
            .collect();
        Some(KeyTurn {
            program,
            mode,
            sign_in,
        })
    }

    /// Keeps what the turn read of its key (`watch`), and after an Ask or
    /// Plan turn that read another source than the agent's Agent turns,
    /// keeps the notice ([`KEY_SOURCE_NOTICE`]; [`super::key_source`]). An
    /// Ask or Plan turn that found no sign-in ([`signed_in_apart`]) read no
    /// source: it did not sign in at all, so it never says it signed in
    /// another way; once for the agent, whether or not its Agent turns read
    /// one, it says the reason alone ([`SETTINGS_KEY_NOTICE`]). Either line
    /// is a `notice` part of the daemon's own, a warning from the `sign_in`,
    /// on the stream of the turn fenced by `fence`. Nothing for a turn with
    /// no [`KeyTurn`] (in a container or a sandbox), nor while the daemon
    /// stops. A line that cannot be kept is logged and the turn ends as it
    /// would have.
    async fn tell_key_source(
        &self,
        id: AgentId,
        fence: MessageId,
        turn: Option<&KeyTurn>,
        watch: &RunWatch,
        masker: &Masker,
    ) {
        let Some(turn) = turn else {
            return;
        };
        if self.inner.tasks.token().is_cancelled() {
            return;
        }
        let line = if signed_in_apart(turn.mode, watch) {
            self.inner
                .key_sources()
                .found_no_sign_in(id, turn)
                .then_some((SETTINGS_KEY_NOTICE, "a turn found no sign-in"))
        } else {
            self.inner
                .key_sources()
                .turn_ended(id, turn, watch.key_source())
                .then_some((
                    KEY_SOURCE_NOTICE,
                    "a turn signed in another way than the agent's Agent turns",
                ))
        };
        let Some((line, said)) = line else {
            return;
        };
        tracing::debug!(agent_id = %id, mode = turn.mode.word(), "{said}");
        let kept = self
            .append_notice(id, Some(fence), line, NoticeSeverity::Warning, "sign_in")
            .await;
        if let Err(e) = kept {
            tracing::error!(
                agent_id = %id,
                "could not record the key-source line: {}",
                masker.mask_for_log(&e.logged())
            );
        }
    }

    /// Where a turn of `agent` at `place` runs, and what it is given of its
    /// set ([`Self::turn_copies`]). On the host, an agent with a set and a
    /// start copy starts in that copy; a start copy whose folder is gone is
    /// still its folder, so the turn fails as any turn whose folder is gone
    /// does. A Docker Sandboxes agent with a set is given its other clones
    /// inside its sandbox ([`sandbox_set_copies`]). Any other turn runs in
    /// `worktree_path` with nothing beside it. The inner error ends the turn
    /// before its program starts.
    async fn turn_folders_of(
        &self,
        agent: &Agent,
        (place, mode): (&TurnPlace, TurnMode),
        fence: Option<MessageId>,
    ) -> Result<Result<(PathBuf, TurnCopies), SettingsUnwritten>, ServiceError> {
        if let Some(copies) = sandbox_set_copies(agent, place).await {
            let (cwd, _) = turn_folders(agent, None);
            return Ok(Ok((cwd, copies)));
        }
        let start = if matches!(place, TurnPlace::Host) && agent.has_set {
            self.inner.store.agent_start_copy(agent.id).await?
        } else {
            None
        };
        let (cwd, _) = turn_folders(agent, start.as_deref());
        let copies = self
            .turn_copies(agent, fence, start.as_deref(), mode)
            .await?;
        Ok(copies.map(|copies| (cwd, copies)))
    }

    /// The turn's other folders, its gathered rules and their file, for an agent with a start
    /// copy (`TurnCopies::default()` and no notice for any other); appends the notices of
    /// `unread` and `partial` before it returns. Reached through `turn_folders_of`, which
    /// `drive_turn` calls.
    ///
    /// Each other copy whose folder is there now is given beside the start copy, and the
    /// turn's links are made from the set's folder. For a Claude Code agent alone, the other
    /// copies' deny rules, but META's, are gathered ([`gather_deny`]) into a file of the
    /// turn's own; a file that cannot be written is the inner error, so the program never runs
    /// without the rules gathered for it. An Ask or a Plan turn's file also turns every hook
    /// off, as its line's own `--settings` would.
    async fn turn_copies(
        &self,
        agent: &Agent,
        fence: Option<MessageId>,
        start: Option<&str>,
        mode: TurnMode,
    ) -> Result<Result<TurnCopies, SettingsUnwritten>, ServiceError> {
        let Some(start) = start else {
            return Ok(Ok(TurnCopies::default()));
        };
        let (_, folders) = turn_folders(agent, Some(start));
        let mut add_dirs = Vec::with_capacity(folders.len());
        for folder in folders {
            if tokio::fs::metadata(&folder).await.is_ok_and(|m| m.is_dir()) {
                add_dirs.push(folder);
            }
        }
        let mut copies = TurnCopies {
            add_dirs,
            links_from_set: true,
            ..TurnCopies::default()
        };
        // Only Claude Code reads the gathered rules: another program's turn is told nothing
        // of them, which would not apply to it.
        if agent.program != AgentProgram::ClaudeCode {
            return Ok(Ok(copies));
        }
        let others = self.others_to_gather(agent, start).await?;
        let gathered = gather_deny(&others).await;
        self.tell_deny_rules(agent.id, fence, &others, &gathered)
            .await?;
        if gathered.deny.is_empty() {
            return Ok(Ok(copies));
        }
        let dir = self.inner.paths.turn_settings_dir();
        match write_turn_settings(&dir, &gathered.deny, mode != TurnMode::Agent) {
            Ok(file) => {
                copies.settings_file = Some(file.path().to_owned());
                copies.keep = Some(Arc::new(file));
                copies.deny = gathered.deny;
                Ok(Ok(copies))
            }
            Err(e) => {
                tracing::warn!(agent_id = %agent.id, kind = ?e.kind(), "the turn's settings file was not written");
                Ok(Err(SettingsUnwritten { own_model: false }))
            }
        }
    }

    /// The other copies whose deny rules a turn of `agent` gathers: its live copies but its
    /// start copy and the runtime's META's (a META that cannot be told leaves none out), in
    /// the set's order, each at its canonical folder (one that cannot be made canonical is
    /// left out) with its repository's folder (`None` when its row cannot be read or is gone).
    async fn others_to_gather(
        &self,
        agent: &Agent,
        start: &str,
    ) -> Result<Vec<OtherCopy>, ServiceError> {
        let store = &self.inner.store;
        let read = store.readable_repos().await?;
        let meta = match readable_meta_repo(store, &read).await? {
            ReadMeta::Known(meta) => meta,
            ReadMeta::Unreadable => None,
        };
        let mut others = Vec::new();
        for copy in &agent.working_copies {
            if copy.name == start || meta == Some(copy.repo_id) {
                continue;
            }
            let folder = agent.worktree_path.join(&copy.name);
            let Ok(folder) = tokio::fs::canonicalize(&folder).await else {
                continue;
            };
            let repository = store.get_repo(copy.repo_id).await.ok().flatten();
            others.push(OtherCopy {
                name: copy.name.clone(),
                copy: folder,
                repository: repository.map(|repo| repo.path),
            });
        }
        Ok(others)
    }

    /// Says, on the stream of the turn fenced by `fence` (outside any turn for a CLI's open),
    /// which of `others`' rules do not apply: for each in the set's order, [`DENY_RULES_UNREAD`] when a file of it could not be
    /// read and none was, [`DENY_RULES_PARTIAL`] when some of its rules could not. The log gets
    /// codes and counts alone ([`log_deny_rules`]), then the gathering's counts.
    async fn tell_deny_rules(
        &self,
        id: AgentId,
        fence: Option<MessageId>,
        others: &[OtherCopy],
        gathered: &Gathered,
    ) -> Result<(), ServiceError> {
        for other in others {
            let line = if gathered.unread.contains(&other.name) {
                DENY_RULES_UNREAD
            } else if gathered.partial.contains(&other.name) {
                DENY_RULES_PARTIAL
            } else {
                continue;
            };
            let sentence = line.replace("{name}", &other.name);
            self.append_notice(id, fence, &sentence, NoticeSeverity::Warning, "settings")
                .await?;
        }
        log_deny_rules(id, gathered);
        tracing::debug!(
            agent_id = %id,
            rules = gathered.deny.len(),
            files_left = gathered.files_left,
            rules_left = gathered.rules_left,
            "deny rules gathered"
        );
        Ok(())
    }

    /// The skill packs a turn is given: none for a program other than Claude
    /// Code, with no skill packs service, for an Ask turn (its tools only
    /// read, so a pack would bring it nothing but its hooks), or in a sandbox
    /// (its program's version is not known); on the host, each pack the
    /// service gives (each a folder now, with no link in its path), in order;
    /// a Plan turn only those that declare no MCP or LSP server, which it
    /// could start though the turn promises to change nothing. In a container,
    /// each such folder is mounted at `PACKS_INSIDE/<pack>` and the program
    /// is pointed at that path; a folder whose path holds `:` or is not
    /// UTF-8 cannot be a volume's, and is left out.
    pub(crate) async fn turn_packs(
        &self,
        program: AgentProgram,
        place: &TurnPlace,
        mode: TurnMode,
    ) -> TurnPacks {
        if program != AgentProgram::ClaudeCode || mode == TurnMode::Ask {
            return TurnPacks::default();
        }
        let Some(service) = self.skill_packs() else {
            return TurnPacks::default();
        };
        let in_container = match place {
            TurnPlace::Host => false,
            TurnPlace::Container(_) => true,
            TurnPlace::Sandboxed(_) => return TurnPacks::default(),
        };
        let mut packs = TurnPacks::default();
        // Each a folder now, with no link from `skill-packs` down.
        for pack in service.turn_packs() {
            if mode == TurnMode::Plan && pack.declares_servers {
                continue;
            }
            if !in_container {
                packs.plugin_dirs.push(pack.folder);
                packs.names.push(pack.pack);
                continue;
            }
            if pack.folder.to_str().is_none_or(|path| path.contains(':')) {
                tracing::warn!("a pack folder could not be mounted");
                continue;
            }
            let inside = Path::new(PACKS_INSIDE).join(&pack.pack);
            packs.plugin_dirs.push(inside.clone());
            packs.names.push(pack.pack);
            packs.mounts.push(PackMount {
                host: pack.folder,
                inside,
            });
        }
        packs
    }

    /// What a turn of `agent` at `place` in `mode` is assembled from, as things are now: the
    /// agent's own model and effort, else its program's (a change of either reaches the next
    /// turn; a stored model that is not a model name is no model, logged by its kind alone,
    /// and an own one gives way to the program's), its folders and their deny rules (their
    /// notices fenced by `fence`, or outside any turn without one), its packs and its
    /// appended prompt. The inner error: the settings file could not be written.
    pub(crate) async fn turn_setup(
        &self,
        agent: &Agent,
        place: &TurnPlace,
        mode: TurnMode,
        fence: Option<MessageId>,
    ) -> Result<Result<TurnSetup, SettingsUnwritten>, ServiceError> {
        let defaults = self.inner.store.agent_defaults().await?;
        let settings = defaults.programs.of(agent.program);
        let own = self.inner.store.agent_turn_settings(agent.id).await?;
        let (model, own_model) = self.turn_model(agent.program, own.model, settings.model.clone());
        let (cwd, copies) = match self.turn_folders_of(agent, (place, mode), fence).await? {
            Ok(folders) => folders,
            Err(SettingsUnwritten { .. }) => return Ok(Err(SettingsUnwritten { own_model })),
        };
        let packs = self.turn_packs(agent.program, place, mode).await;
        Ok(Ok(TurnSetup {
            cwd,
            copies,
            packs,
            model,
            own_model,
            effort: own.effort.or(settings.effort),
            system_prompt_append: self
                .inner
                .store
                .agent_system_prompt_append(agent.id)
                .await?,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn drive_turn(
        &self,
        id: AgentId,
        message_id: MessageId,
        prompt: String,
        mode: TurnMode,
        env: AgentEnv,
        place: TurnPlace,
        masker: &Arc<Masker>,
        watch: &mut RunWatch,
        (parts, stop): (&mut TurnParts, &CancellationToken),
    ) -> Result<TurnEnd, ServiceError> {
        if matches!(place, TurnPlace::Container(_)) {
            // The engine's and the image's failures are not the program's.
            watch.in_container();
        }
        if matches!(place, TurnPlace::Sandboxed(_)) {
            // The sandbox's proxy, its pack or the tool itself may fail a run.
            watch.sandboxed();
        }
        self.set_state(id, AgentState::Working).await?;
        // Read fresh: the previous turn may have recorded a new session id.
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        // Its message kept and the agent `Working`: told before the turn runs.
        self.tell_began(&agent, message_id).await;
        let mut session = agent.harness_session_id.clone();
        parts.set_session(session.clone());
        let mut recorder = TurnRecorder {
            monitor: self.limits(),
            program: agent.program,
            agent_id: id,
            intent_id: agent.intent_id,
            usage_reported: false,
        };
        let setup = match self
            .turn_setup(&agent, &place, mode, Some(message_id))
            .await?
        {
            Ok(setup) => setup,
            // As a program that could not be started ends its turn.
            Err(SettingsUnwritten { own_model }) => {
                if own_model {
                    watch.own_model();
                }
                return self
                    .record_failure(id, message_id, None, TURN_SETTINGS_UNWRITTEN)
                    .await;
            }
        };
        if setup.own_model {
            // A failure that is the model's own holds no program.
            watch.own_model();
        }
        let request = TurnRequest {
            program: agent.program,
            prompt,
            cwd: setup.cwd,
            resume_session_id: agent.harness_session_id,
            model: setup.model,
            effort: setup.effort,
            system_prompt_append: setup.system_prompt_append,
            env,
            place,
            mode,
            copies: setup.copies,
            packs: setup.packs,
        };
        // Everything that reads the turn's events reads them masked: the loop
        // below, and `wait_for_exit` after the turn's end.
        let started = tokio::select! {
            biased;
            _ = self.inner.tasks.cancelled() => {
                return self.record_failure(id, message_id, None, "daemon shutting down").await;
            }
            () = stop.cancelled() => {
                return self.record_flow_stop(id, message_id, parts, None).await;
            }
            res = self.inner.harness.run_turn(request) => res,
        };
        let mut stream = match started {
            Ok(stream) => {
                watch.streaming();
                masked_events(stream, Arc::clone(masker))
            }
            // Before any event: the error's text, masked on its own.
            Err(e) => {
                let reason = masker.mask(&e.to_string());
                return self.record_failure(id, message_id, None, &reason).await;
            }
        };
        let mut reply = Reply::default();
        let mut quiet = false;
        let cancel = self.inner.tasks.token();
        // Everything the turn streams is fenced by the message that started it.
        let fence = message_id;
        loop {
            let due = parts.next_due();
            let next = match self
                .next_event(&mut stream, quiet, (cancel, stop), due)
                .await
            {
                Next::Event(next) => next,
                Next::Stopped => {
                    drop(stream);
                    return self.record_flow_stop(id, fence, parts, reply.take()).await;
                }
                Next::WriteDue => {
                    self.flush_due(id, fence, parts).await?;
                    continue;
                }
                Next::ShuttingDown => {
                    drop(stream);
                    return self
                        .fail_turn(id, fence, parts, reply.take(), "daemon shutting down")
                        .await;
                }
                Next::WentQuiet => {
                    quiet = true;
                    self.set_state(id, AgentState::Quiet).await?;
                    continue;
                }
            };
            let Some(event) = next else {
                watch.ran_out();
                return self
                    .fail_turn(id, fence, parts, reply.take(), STREAM_ENDED)
                    .await;
            };
            if quiet {
                quiet = false;
                self.set_state(id, AgentState::Working).await?;
            }
            watch.see(&event);
            match event {
                HarnessEvent::SessionStarted { session_id } => {
                    self.save_session(id, &mut session, session_id).await?;
                    parts.set_session(session.clone());
                }
                HarnessEvent::TextBlockStarted => reply.start_block(),
                HarnessEvent::AssistantText { text } => {
                    if !text.is_empty() {
                        // A thought this text follows keeps its place before it.
                        self.store_thought(id, fence, parts).await?;
                    }
                    if let Some(pushed) = reply.push(&text) {
                        if pushed.started {
                            let started = ChatFrame::PartStarted {
                                id: pushed.id,
                                kind: LiveKind::Text,
                            };
                            self.inner.deltas.publish(id, Some(fence), started);
                        }
                        let delta = ChatFrame::PartDelta {
                            id: pushed.id,
                            text: pushed.text,
                        };
                        self.inner.deltas.publish(id, Some(fence), delta);
                    }
                }
                HarnessEvent::ToolUse { name, summary } => {
                    // The thought and the text so far came before this call.
                    self.store_thought(id, fence, parts).await?;
                    self.save_reply(id, fence, &mut reply).await?;
                    let text = if summary.is_empty() {
                        name
                    } else {
                        format!("{name}: {summary}")
                    };
                    self.append(id, fence, Role::Tool, &text).await?;
                }
                HarnessEvent::TurnCompleted {
                    session_id,
                    is_error,
                    result_text,
                } => {
                    self.save_session(id, &mut session, session_id).await?;
                    self.store_thought(id, fence, parts).await?;
                    if is_error {
                        let reason = result_text
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| "the turn ended with an error".into());
                        let partial = reply.take();
                        let end = self.record_failure(id, fence, partial, &reason).await?;
                        let grace = self.inner.exit_grace();
                        wait_for_exit(id, stream, &mut recorder, watch, cancel, grace).await;
                        return Ok(end);
                    }
                    self.save_reply(id, fence, &mut reply).await?;
                    // The result repeats the final text, which normally
                    // streamed already; it is only used when nothing did.
                    if !reply.taken_any {
                        if let Some(text) = result_text.filter(|t| !t.trim().is_empty()) {
                            self.append(id, fence, Role::Assistant, &text).await?;
                        }
                    }
                    // The reply is complete, but a process that then fails still failed.
                    let grace = self.inner.exit_grace();
                    return match wait_for_exit(id, stream, &mut recorder, watch, cancel, grace)
                        .await
                    {
                        Some(failure) => self.record_failure(id, fence, None, &failure).await,
                        None => Ok(TurnEnd::Done),
                    };
                }
                HarnessEvent::Failed { message } => {
                    let partial = reply.take();
                    return self.fail_turn(id, fence, parts, partial, &message).await;
                }
                HarnessEvent::Usage(usage) => recorder.usage(&usage).await,
                HarnessEvent::RateLimit(reading) => recorder.plan(&reading).await,
                // The watch read it above.
                HarnessEvent::Refusal(_)
                | HarnessEvent::SignIn(_)
                | HarnessEvent::Stopped
                | HarnessEvent::OptionRefused
                | HarnessEvent::CallNotShown => {}
                HarnessEvent::Part(event) => {
                    self.take_part(id, fence, parts, &mut reply, event).await?;
                }
            }
        }
    }

    /// Waits for what comes next in a turn: the daemon's stop first, then
    /// the time `due` of a part's held change, then the stream's next event,
    /// which, unless the turn is `quiet` already, is waited for
    /// `quiet_after` at most. After a held change is written the wait starts
    /// again, so a turn can turn quiet up to 500 ms later than that.
    async fn next_event(
        &self,
        stream: &mut BoxStream<'static, HarnessEvent>,
        quiet: bool,
        (cancel, stop): (&CancellationToken, &CancellationToken),
        due: Option<tokio::time::Instant>,
    ) -> Next {
        let read = async {
            if quiet {
                Some(stream.next().await)
            } else {
                tokio::time::timeout(self.inner.quiet_after, stream.next())
                    .await
                    .ok()
            }
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Next::ShuttingDown,
            () = stop.cancelled() => Next::Stopped,
            () = sleep_until_due(due), if due.is_some() => Next::WriteDue,
            read = read => match read {
                Some(next) => Next::Event(next),
                None => Next::WentQuiet,
            },
        }
    }

    pub(super) async fn save_session(
        &self,
        id: AgentId,
        current: &mut Option<String>,
        session_id: String,
    ) -> Result<(), ServiceError> {
        if session_id.is_empty() || current.as_deref() == Some(session_id.as_str()) {
            return Ok(());
        }
        self.inner
            .store
            .set_harness_session(id, &session_id)
            .await?;
        *current = Some(session_id);
        Ok(())
    }

    /// Saves the pending assistant text, if any, as its own message, under
    /// the id it streamed with.
    pub(super) async fn save_reply(
        &self,
        id: AgentId,
        fence: MessageId,
        reply: &mut Reply,
    ) -> Result<(), ServiceError> {
        if let Some(text) = reply.take() {
            self.insert_reply(id, fence, text).await?;
        }
        Ok(())
    }

    /// Stores `reply` as an assistant text row under its id, and publishes
    /// it on the bus and on the hub of the turn fenced by `fence`, where the
    /// row ends the live text of its id.
    async fn insert_reply(
        &self,
        id: AgentId,
        fence: MessageId,
        reply: ReplyText,
    ) -> Result<(), ServiceError> {
        let new = NewMessage {
            id: reply.id,
            role: Role::Assistant,
            text: reply.text,
            kind: PartKind::Text,
            part: None,
            open: false,
            from_cli: false,
        };
        let store = &self.inner.store;
        self.store_new_row(id, Some(fence), || store.insert_message(id, new))
            .await?;
        Ok(())
    }

    /// Keeps the text streamed but not yet saved (`partial`), under its id,
    /// then records the failure. The session id is kept.
    ///
    /// Both are masked already, each on its own (never the two joined: a
    /// failure's stderr tail is found by the harness's words, which an agent
    /// can write too); the daemon's prefix goes before `reason` after that.
    pub(super) async fn record_failure(
        &self,
        id: AgentId,
        fence: MessageId,
        partial: Option<ReplyText>,
        reason: &str,
    ) -> Result<TurnEnd, ServiceError> {
        if let Some(partial) = partial {
            self.insert_reply(id, fence, partial).await?;
        }
        self.append(
            id,
            fence,
            Role::Assistant,
            &format!("{FAILURE_PREFIX}{reason}"),
        )
        .await?;
        Ok(TurnEnd::Dead)
    }

    /// Ends a turn the flow stopped: the running thought and what the reply
    /// had so far kept, then the notice [`STOPPED_BY_THE_FLOW`] (its own kind:
    /// nothing failed). The agent ends `Done`.
    async fn record_flow_stop(
        &self,
        id: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        partial: Option<ReplyText>,
    ) -> Result<TurnEnd, ServiceError> {
        self.store_thought(id, fence, parts).await?;
        if let Some(partial) = partial {
            self.insert_reply(id, fence, partial).await?;
        }
        self.append_notice(
            id,
            Some(fence),
            STOPPED_BY_THE_FLOW,
            NoticeSeverity::Info,
            "flow",
        )
        .await?;
        Ok(TurnEnd::Stopped)
    }

    /// Stores the running thought, then records the failure
    /// ([`Self::record_failure`]): the thought keeps its place before the
    /// failure line.
    async fn fail_turn(
        &self,
        id: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        partial: Option<ReplyText>,
        reason: &str,
    ) -> Result<TurnEnd, ServiceError> {
        self.store_thought(id, fence, parts).await?;
        self.record_failure(id, fence, partial, reason).await
    }

    /// Best-effort failure record for a turn that could not finish normally,
    /// of `cause` (an error's text, or a panic's): kept masked by name, and
    /// logged as `logged` (the error's [`ServiceError::logged`]) masked for
    /// the log, which names no variable. Each is masked on its own, before
    /// the daemon's words go before it. A running thought is stored first,
    /// so it keeps its place before the failure line.
    pub(super) async fn abort_turn(
        &self,
        id: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        cause: &str,
        logged: &str,
        masker: &Masker,
    ) -> TurnEnd {
        tracing::error!(agent_id = %id, "turn aborted: {}", masker.mask_for_log(logged));
        self.keep_thought(id, fence, parts, masker).await;
        let reason = format!("turn aborted: {}", masker.mask(cause));
        if let Err(e) = self.record_failure(id, fence, None, &reason).await {
            tracing::error!(
                agent_id = %id,
                "could not record turn failure: {}",
                masker.mask_for_log(&e.logged())
            );
        }
        TurnEnd::Dead
    }
}

/// What came next in a turn ([`AgentService::next_event`]).
enum Next {
    /// The stream's next event; `None` when the stream ended.
    Event(Option<HarnessEvent>),
    /// The daemon is stopping.
    ShuttingDown,
    /// The turn was stopped from outside ([`AgentService::stop_turn`]).
    Stopped,
    /// Nothing came for `quiet_after`.
    WentQuiet,
    /// A part's held change is due ([`AgentService::flush_due`]).
    WriteDue,
}

/// What a turn of a Docker Sandboxes `agent` with a set at `place` is given beside its own
/// clone: each clone its sandbox's record lists as made in it
/// ([`helmsmith_isolation_service::sandbox::SandboxAdapter::clones`]), at its place inside ([`inside_clone`]), in
/// the set's order, as the program's other folders; never a copy of the unit that is not in
/// this sandbox. No deny rules (each copy's settings are inside the sandbox, which the
/// daemon does not read) and no links from the set. `None` for any other agent or place.
/// A record that lists no clone (a set always has another repository; a record that cannot
/// be read refuses the turn's start before this) gives the turn none, and the agent's id is
/// logged with a fixed code.
async fn sandbox_set_copies(agent: &Agent, place: &TurnPlace) -> Option<TurnCopies> {
    let TurnPlace::Sandboxed(run) = place else {
        return None;
    };
    if run.agent.kind != SandboxKind::DockerSandboxes || !agent.has_set {
        return None;
    }
    let clones = run.adapter.clones(&run.agent).await;
    if clones.is_empty() {
        tracing::warn!(agent_id = %agent.id, code = "sandbox_record_names_no_clone", "a sandbox's record named none of its clones; its turn is given none");
    }
    let add_dirs = clones.iter().map(|name| inside_clone(name)).collect();
    Some(TurnCopies {
        add_dirs,
        ..TurnCopies::default()
    })
}

/// Logs, for agent `id`, that other copies' settings could not be read
/// (`deny_rules_unreadable`) or some of their rules were left out
/// (`deny_rules_left`): codes and counts, never a name, a path or a rule.
fn log_deny_rules(id: AgentId, gathered: &Gathered) {
    if !gathered.unread.is_empty() {
        tracing::warn!(agent_id = %id, code = "deny_rules_unreadable", copies = gathered.unread.len(), "another working copy's Claude Code settings could not be read");
    }
    if !gathered.partial.is_empty() {
        tracing::warn!(agent_id = %id, code = "deny_rules_left", copies = gathered.partial.len(), rules = gathered.rules_left, "some of another working copy's Claude Code deny rules were left out");
    }
}

/// Sleeps until `due`; with none, never wakes.
async fn sleep_until_due(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

/// Whether a turn in `mode` found no sign-in at all and showed no other
/// refusal ([`RunWatch::not_signed_in`]) in a mode other than Agent. Ask and
/// Plan leave out the person's own Claude Code settings, so a key or key
/// helper set there reaches Agent turns only: such a turn says nothing of
/// the sign-in the Agent turns use. It is not counted toward the program's
/// hold and tells the agents' source nothing; the chat shows the turn's own
/// failure, in the program's words, and after it, once for the agent, the
/// reason ([`SETTINGS_KEY_NOTICE`]).
fn signed_in_apart(mode: TurnMode, watch: &RunWatch) -> bool {
    mode != TurnMode::Agent && watch.not_signed_in()
}

/// Whether a message to `agent` may be kept as far as its program goes. A
/// program that runs on this computer must be runnable here. One that runs in
/// a container needs only its binding (what the container is given); the
/// binding is left in `binding`, which the container's checks take. So does
/// one in a sandbox that brings its own program, but its binding is not kept:
/// nothing of the sandbox's checks takes it.
async fn usable_for_message(
    programs: &ProgramService,
    agent: &Agent,
    binding: &mut Option<ProgramBinding>,
) -> Result<(), Unusable> {
    if is_container(agent) {
        *binding = Some(programs.binding(agent.program)?);
        return Ok(());
    }
    if agent
        .sandbox
        .is_some_and(|sandbox| sandbox.provider.runs_its_own_program())
    {
        return programs.binding(agent.program).map(|_| ());
    }
    programs.runnable(agent.program).await.map(|_| ())
}

/// Drains the rest of a completed turn's stream, bounded by `grace` (the
/// service's [`EXIT_GRACE`] unless a test shortened it), and returns the
/// first failure reported (such as a non-zero exit). The order of the CLI's
/// lines is not documented, so a usage report or a reading of the plan that
/// comes after the result is recorded too. Only the wait for the next event
/// is bounded, so a record is never cut off half saved.
pub(super) async fn wait_for_exit(
    id: AgentId,
    mut stream: BoxStream<'static, HarnessEvent>,
    recorder: &mut TurnRecorder,
    watch: &mut RunWatch,
    cancel: &tokio_util::sync::CancellationToken,
    grace: Duration,
) -> Option<String> {
    let deadline = tokio::time::Instant::now() + grace;
    let mut failure = None;
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                tracing::debug!(agent_id = %id, "stopping harness exit drain on shutdown");
                return failure;
            }
            res = tokio::time::timeout_at(deadline, stream.next()) => {
                match res {
                    Ok(Some(event)) => {
                        watch.see(&event);
                        match event {
                            HarnessEvent::Failed { message } => {
                                failure.get_or_insert(message);
                            }
                            HarnessEvent::Usage(usage) => recorder.usage(&usage).await,
                            HarnessEvent::RateLimit(reading) => recorder.plan(&reading).await,
                            // A part after the completion is dropped with the
                            // rest: Claude Code's result line is its last.
                            _ => {}
                        }
                    }
                    Ok(None) => {
                        watch.ran_out();
                        return failure;
                    }
                    Err(_) => {
                        tracing::warn!(agent_id = %id, "harness still running {grace:?} after the turn; stopping it");
                        return None;
                    }
                }
            }
        }
    }
}
