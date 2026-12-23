//! A call's run, in the order of a start: what it needs once its records and
//! repository are known (`prepare`), the program's checks (`admit`), its
//! row, and one new agent sent the message (`start_chat`), or, for the
//! `intent` outcome, one new intent seeded with it (`start_intent`). A
//! refusal before the row is written leaves nothing; one after it closes
//! the agent made, removes the records folder and marks the call failed. An
//! intent that was made is never discarded: its call names it. No log line
//! here holds a prompt, a record's text, a label, a path or a model.

use std::fmt;
use std::path::PathBuf;

use chrono::Utc;
use helmsmith_plugin_protocol::Role;
use helmsmith_protocol::agent::{Agent, AgentProgram, Isolation, Repo};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, OperationCallId, RepoId};
use helmsmith_protocol::intent::{
    CreateIntentRequest, IntentOrigin, OperationCallOrigin, SeedInput,
};
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallStarter, CallState, CallTarget, CapSetting, OperationCall, OperationOutcome,
    PromptOperation, MAX_CALL_RECORDS_SHOWN,
};
use helmsmith_protocol::sandbox::{SandboxChoice, SandboxKind};
use serde_json::Value;

use super::compose::{compose, Composed, RecordsPlace};
use super::files::{remove_call_dir, write_records};
use super::records::{gather, Gather, Gathered};
use super::rules::{automatic_place, check_call_prompt};
use super::service::OperationService;
use super::{OperationError, RUN_UNRECORDED};
use crate::rows::operations::OperationRows;
use helmsmith_agents_service::rows::agents::{AgentRows, AgentTurnSettings};
use helmsmith_agents_service::{refusal_sentence, ServiceError, StartGate};
use helmsmith_intents_service::{CreateExtras, IntentError};
use helmsmith_kernel::repo_identity::source_repo_for;
use helmsmith_kernel::store::StoreError;
use helmsmith_programs_service::{not_shown_to_polish, polishes, ProgramService, Use};
use helmsmith_repositories_service::rows::repos::RepoRows;
use helmsmith_secrets_service::AgentEnv;

/// The start of a failed call's reason; the agent service's sentence
/// follows.
const NOT_STARTED: &str = "the operation's agent could not be started: ";
/// The same for the `intent` outcome; the intent service's sentence
/// follows.
const NOT_MADE: &str = "the operation's intent could not be made: ";
/// The reason of a call whose intent was made but which could not then be
/// written `started`.
const INTENT_NOT_RECORDED: &str =
    "the operation's intent was made, but its call could not be recorded";

/// Everything a call needs once its records and repository are known.
pub(crate) struct Prepared {
    pub op: PromptOperation,
    /// The call's row, `starting`, its records the first of those handed.
    pub call: OperationCall,
    pub repo: Repo,
    pub program: AgentProgram,
    pub isolation: Isolation,
    pub sandbox: Option<SandboxKind>,
    pub composed: Composed,
    /// Where `composed` put the records, for an agent of `isolation` and
    /// `sandbox`; for the `intent` outcome, always the message.
    pub place: RecordsPlace,
    /// The records, kept to compose again for another place.
    pub gathered: Gathered,
    pub cap: Option<u32>,
}

impl fmt::Debug for Prepared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prepared")
            .field("operation", &self.op.id)
            .field("call", &self.call.id)
            .field("repo", &self.repo.id)
            .field("program", &self.program)
            .field("isolation", &self.isolation)
            .field("sandbox", &self.sandbox)
            .field("composed", &self.composed)
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

impl Prepared {
    /// Whether the agent runs a program of this computer: not in a
    /// container, nor in a sandbox that brings its own.
    pub fn host_program(&self) -> bool {
        self.isolation != Isolation::Container
            && !self.sandbox.is_some_and(SandboxKind::runs_its_own_program)
    }

    /// What `preview: true` answers.
    pub fn preview(&self) -> CallPreview {
        CallPreview {
            operation_id: self.op.id.clone(),
            repository: self.repo.id,
            records: self.call.record_count,
            left_out: self.call.left_out,
            records_in_file: self.composed.file.is_some(),
            outcome: self.op.outcome,
            message: self.composed.message.clone(),
        }
    }

    /// The folder of the call's records file.
    fn dir(&self, svc: &OperationService) -> PathBuf {
        svc.intents.paths().operation_call_dir(self.call.id)
    }
}

/// What `admit` gives `start_chat`: the agent's environment, resolved under
/// `gate`, the program's start gate on its shared side, held until the
/// message is sent; a container agent's until its making begins.
pub(crate) struct Admitted {
    pub env: AgentEnv,
    pub gate: StartGate,
}

/// What a call runs with once its records and repository are known, before
/// its message is composed.
pub(super) struct Found {
    pub op: PromptOperation,
    pub repo: Repo,
    pub program: AgentProgram,
    /// Where a new agent of `repo` works.
    pub place: (Isolation, Option<SandboxKind>),
    pub gathered: Gathered,
    pub cap: Option<u32>,
}

/// The operation's records, its repository, its program and place, and the
/// message, with the call's row made but not written.
///
/// # Errors
///
/// The records' refusals ([`gather`]), the prompt's placeholders checked
/// again against the records' resources, or the shape's
/// ([`check_call_prompt`]), the repository's (`repo_not_found`,
/// `RepositoryGone`, `NoRepository`), the place's and the message's
/// ([`compose`]), and the store's.
pub(crate) async fn prepare(
    svc: &OperationService,
    op: PromptOperation,
    target: &CallTarget,
    repository: Option<RepoId>,
    starter: CallStarter,
) -> Result<Prepared, OperationError> {
    let cap = record_cap(svc, &op).await?;
    let g = Gather {
        store: &svc.store,
        plugins: &svc.plugins,
        monitors: svc.monitors.as_ref(),
        now: Utc::now(),
    };
    let gathered = gather(&g, &op, target, cap).await?;
    check_call_prompt(&op, &gathered.sources, &svc.plugins.monitor_inputs().0)?;
    let repo = repository_of(svc, &op, repository, &gathered).await?;
    let program = program_of(svc, &op).await?;
    let place = svc.agents.new_agent_place(&repo).await?;
    let now = Utc::now();
    let call = OperationCall {
        id: OperationCallId::new(),
        operation_id: op.id.clone(),
        label: op.label.clone(),
        started_by: starter,
        state: CallState::Starting,
        outcome: op.outcome,
        agent_id: None,
        intent_id: None,
        records: Vec::new(),
        record_count: 0,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    };
    let found = Found {
        op,
        repo,
        program,
        place,
        gathered,
        cap,
    };
    composed(svc, call, found)
}

/// `call` with `found`'s message composed for where its records go, and its
/// records and counts from it: a call by hand's, made here, or an automatic
/// call's, claimed before.
///
/// # Errors
///
/// The message's refusals ([`compose`]).
pub(super) fn composed(
    svc: &OperationService,
    call: OperationCall,
    found: Found,
) -> Result<Prepared, OperationError> {
    let Found {
        op,
        repo,
        program,
        place: (isolation, sandbox),
        gathered,
        cap,
    } = found;
    // An intent's polish reads only inside the repository, and its agent's
    // place is decided when it starts: its records are in the message.
    let place = match op.outcome {
        OperationOutcome::Chat => records_place(isolation, sandbox),
        OperationOutcome::Intent => RecordsPlace::Message,
    };
    let dir = svc.intents.paths().operation_call_dir(call.id);
    let composed = compose(&op, &gathered, place, cap, &dir)?;
    let mut prepared = Prepared {
        op,
        call,
        repo,
        program,
        isolation,
        sandbox,
        composed,
        place,
        gathered,
        cap,
    };
    counted(&mut prepared.call, &prepared.composed);
    Ok(prepared)
}

/// The most records a call of `op` is given: its own cap, or this daemon's
/// default; `None` is no limit.
///
/// # Errors
///
/// The store's.
pub(super) async fn record_cap(
    svc: &OperationService,
    op: &PromptOperation,
) -> Result<Option<u32>, OperationError> {
    Ok(match op.record_cap {
        CapSetting::Default => svc.store.operation_caps().await?.record_cap,
        CapSetting::NoLimit => None,
        CapSetting::Limit(n) => Some(n),
    })
}

/// The program a call of `op` runs: its own, else this daemon's default.
///
/// # Errors
///
/// The store's.
pub(super) async fn program_of(
    svc: &OperationService,
    op: &PromptOperation,
) -> Result<AgentProgram, OperationError> {
    Ok(match op.program {
        Some(program) => program,
        None => svc.store.agent_defaults().await?.program,
    })
}

/// The checks of a start's order: the program runnable (`host_program`)
/// or its binding, its hold, then `svc.agents.start_gate(program)` taken
/// before `agent_env`, then the hold again. With `automatic`, any hold
/// refuses, probing included. With no program status connected only the
/// gate and the environment are asked.
///
/// # Errors
///
/// `ProgramUnavailable`, `ProgramHeld`, and the environment's refusal.
pub(crate) async fn admit(
    svc: &OperationService,
    program: AgentProgram,
    host_program: bool,
    automatic: bool,
) -> Result<Admitted, OperationError> {
    let programs = svc.agents.programs();
    if let Some(programs) = &programs {
        let unusable = if host_program {
            programs.runnable(program).await.err()
        } else {
            programs.binding(program).err()
        };
        if let Some(unusable) = unusable {
            return Err(ServiceError::ProgramUnavailable(unusable.for_new_agent()).into());
        }
        not_held(programs, program, automatic)?;
    }
    let gate = svc.agents.start_gate(program).await;
    let env = svc.agents.agent_env(program).await?;
    if let Some(programs) = &programs {
        not_held(programs, program, automatic)?;
    }
    Ok(Admitted { env, gate })
}

/// Whether `program` runs polish passes: only a program shown to keep its
/// reads inside the repository's folder does. Asked whatever program status
/// is connected, as the polish pass itself asks it.
///
/// # Errors
///
/// `ProgramUnavailable`, with the program's own sentence.
pub(crate) fn polishes_under(program: AgentProgram) -> Result<(), OperationError> {
    if polishes(program) {
        Ok(())
    } else {
        Err(ServiceError::ProgramUnavailable(not_shown_to_polish(program)).into())
    }
}

/// An automatic `intent` run's check of the program its polish runs (this
/// daemon's default program): one that polishes ([`polishes_under`]), then,
/// with a program status connected, runnable and with no hold at all,
/// probing included.
///
/// # Errors
///
/// `ProgramUnavailable`, `ProgramHeld`.
pub(crate) async fn admit_polish(
    svc: &OperationService,
    program: AgentProgram,
) -> Result<(), OperationError> {
    polishes_under(program)?;
    let Some(programs) = svc.agents.programs() else {
        return Ok(());
    };
    // A polish pass is a structured run of the program on this computer.
    if let Err(unusable) = programs.runnable(program).await {
        return Err(ServiceError::ProgramUnavailable(unusable.for_new_agent()).into());
    }
    not_held(&programs, program, true)
}

/// Refuses a call while `program` is held: as a message is (a probing
/// program is let through), or, `automatic`, while it has any hold.
fn not_held(
    programs: &ProgramService,
    program: AgentProgram,
    automatic: bool,
) -> Result<(), OperationError> {
    if let Err(refused) = programs.admit(program, Use::Message) {
        return Err(ServiceError::ProgramHeld(refusal_sentence(program, refused)).into());
    }
    if automatic && programs.hold_record(program).is_some() {
        return Err(ServiceError::ProgramHeld(probing_sentence(program)).into());
    }
    Ok(())
}

/// Why an automatic run does not start while `program` is probing: a
/// person's message would be its probe.
pub(super) fn probing_sentence(program: AgentProgram) -> String {
    format!(
        "{} is held on this runtime and is being tried again",
        program.name()
    )
}

/// Writes the call's row, `starting`, with its records.
///
/// # Errors
///
/// The store's.
pub(crate) async fn record(
    svc: &OperationService,
    prepared: &Prepared,
) -> Result<bool, OperationError> {
    let automatic = matches!(
        prepared.call.started_by,
        CallStarter::Alert {
            automatic: true,
            ..
        }
    );
    Ok(svc
        .store
        .insert_call(&prepared.call, &prepared.composed.handed, automatic)
        .await?)
}

/// Makes the agent and writes it on the call's row, writes its own model
/// and thinking level and the records file, and sends the message; the
/// call is then `started`. On any failure after the agent is made, closes
/// it, removes the folder and marks the call failed.
///
/// An `automatic` call's agent made anywhere an automatic run may not start
/// one ([`automatic_place`]) is closed before anything is sent to it, and
/// the call failed; once its message is sent, the start is noted to this
/// daemon's limits before the call is written `started`, so their spacing
/// and readings catch up.
///
/// # Errors
///
/// The agent service's refusals; `MisplacedAgent`; a records file that
/// cannot be written (`Store(Io)`); the store's.
pub(crate) async fn start_chat(
    svc: &OperationService,
    mut prepared: Prepared,
    admitted: Admitted,
    automatic: bool,
) -> Result<OperationCall, OperationError> {
    let mut made = None;
    let sent = match send(svc, &mut prepared, admitted, &mut made, automatic).await {
        Ok(()) => {
            if let Some(limits) = svc.agents.limits().filter(|_| automatic) {
                limits.note_start().await;
            }
            mark_started(svc, &mut prepared.call).await
        }
        Err(e) => Err(e),
    };
    match sent {
        Ok(()) => Ok(called(svc, prepared)),
        Err(e) => {
            let dir = prepared.dir(svc);
            Err(fail(svc, prepared.call, made, &dir, e).await)
        }
    }
}

/// Creates the intent (records always in the message:
/// `RecordsPlace::Message`), its origin the call, its program the one read
/// at the call (the operation's, else this daemon's default); marks the
/// call started with the intent. Nothing of the program is asked first: the
/// intent's polish and its start ask, as for every intent. A refusal marks
/// the call failed; an intent made whose call cannot be written `started`
/// is kept, and the call, failed, names it.
///
/// # Errors
///
/// The intent service's refusals; the store's.
pub(crate) async fn start_intent(
    svc: &OperationService,
    mut prepared: Prepared,
) -> Result<OperationCall, OperationError> {
    // The composed message unchanged: it already holds at most an intent's
    // seed (`MAX_SEED_BYTES`).
    let req = CreateIntentRequest {
        repo_id: Some(prepared.repo.id),
        kind: None,
        seed: SeedInput::Text(prepared.composed.message.clone()),
        more_repo_ids: Vec::new(),
        references: vec![],
    };
    let extras = CreateExtras {
        origin: Some(IntentOrigin::Operation(OperationCallOrigin {
            call_id: prepared.call.id,
            operation_id: prepared.op.id.clone(),
            label: prepared.op.label.clone(),
            records: prepared.call.records.clone(),
            record_count: prepared.call.record_count,
        })),
        program: Some(prepared.program),
        ..CreateExtras::default()
    };
    let dir = prepared.dir(svc);
    let intent = match svc.intents.create_with(req, extras).await {
        Ok(intent) => intent,
        Err(e) => return Err(fail(svc, prepared.call, None, &dir, e.into()).await),
    };
    prepared.call.intent_id = Some(intent.id);
    match mark_started(svc, &mut prepared.call).await {
        Ok(()) => Ok(called(svc, prepared)),
        Err(e) => {
            let reason = INTENT_NOT_RECORDED.to_owned();
            Err(fail_as(svc, prepared.call, None, &dir, e, reason).await)
        }
    }
}

/// Publishes the call, `started`, and logs it by its ids and counts; the
/// call back.
fn called(svc: &OperationService, prepared: Prepared) -> OperationCall {
    svc.bus
        .publish(EventKind::OperationCallUpdated(prepared.call.clone()));
    tracing::info!(
        operation = %prepared.op.id,
        call = %prepared.call.id,
        scope = ?prepared.op.applies_to.scope,
        outcome = ?prepared.op.outcome,
        records = prepared.call.record_count,
        left_out = prepared.call.left_out,
        "a prompt-based operation was called"
    );
    prepared.call
}

/// The agent made at the place decided, its message sent with `admitted`'s
/// environment; `made` is its id once it is made, and the call's row names
/// it before the message is sent (with its records, when composed again).
/// The start gate is given back when this returns, on every path; for a
/// container agent, whose environment is resolved already, before it is
/// made, so its clone never holds the gate. An `automatic` call's agent
/// made where an automatic run may not start one goes no further.
async fn send(
    svc: &OperationService,
    p: &mut Prepared,
    admitted: Admitted,
    made: &mut Option<AgentId>,
    automatic: bool,
) -> Result<(), OperationError> {
    let Admitted { env, gate } = admitted;
    let gate = match p.isolation {
        Isolation::Container => {
            drop(gate);
            None
        }
        Isolation::Folder | Isolation::Worktree => Some(gate),
    };
    let choice = match p.sandbox {
        Some(SandboxKind::StrandsBox) => SandboxChoice::StrandsBox,
        Some(SandboxKind::DockerSandboxes) => SandboxChoice::DockerSandboxes,
        None => SandboxChoice::None,
    };
    // The environment resolved for this call: a container's check and a
    // sandbox's use it, so it is resolved once.
    let agent = svc
        .agents
        .create_agent_with_env(
            p.repo.id,
            None,
            Some(p.program),
            (Some(p.isolation), Some(choice)),
            Some(env.clone()),
        )
        .await?;
    // Its first message is sent below: a CLI opened meanwhile would refuse it.
    svc.agents.hold_cli_until_first_turn(agent.id);
    *made = Some(agent.id);
    let provider = agent.sandbox.as_ref().map(|s| s.provider);
    if automatic && !automatic_place(agent.isolation, provider) {
        return Err(OperationError::MisplacedAgent);
    }
    p.call.agent_id = Some(agent.id);
    p.call.updated_at = Utc::now();
    let place = agent_place(&agent);
    if place == p.place {
        svc.store.update_call(&p.call).await?;
    } else {
        // The repository decided another place: composed again for it.
        p.composed = compose(&p.op, &p.gathered, place, p.cap, &p.dir(svc))?;
        p.place = place;
        counted(&mut p.call, &p.composed);
        svc.store
            .update_call_with_records(&p.call, &p.composed.handed)
            .await?;
    }
    if p.op.model.is_some() || p.op.effort.is_some() {
        let own = AgentTurnSettings {
            model: p.op.model.clone(),
            effort: p.op.effort,
        };
        svc.store.set_agent_turn_settings(agent.id, &own).await?;
    }
    if let Some(file) = &p.composed.file {
        write_records(&p.dir(svc), file).map_err(|e| OperationError::Store(StoreError::Io(e)))?;
    }
    svc.agents
        .send_message_with(agent.id, p.composed.message.clone(), env)
        .await?;
    drop(gate);
    Ok(())
}

/// Writes the call `started`, with the agent or the intent it was given.
async fn mark_started(
    svc: &OperationService,
    call: &mut OperationCall,
) -> Result<(), OperationError> {
    call.state = CallState::Started;
    call.updated_at = Utc::now();
    Ok(svc.store.update_call(call).await?)
}

/// [`fail_as`] with [`failed_reason`]'s sentence.
async fn fail(
    svc: &OperationService,
    call: OperationCall,
    made: Option<AgentId>,
    dir: &std::path::Path,
    e: OperationError,
) -> OperationError {
    let reason = failed_reason(call.outcome, &e);
    fail_as(svc, call, made, dir, e, reason).await
}

/// Closes the agent `made` (if one was), then [`write_failed`] by `e`'s
/// fixed code; `e` back.
async fn fail_as(
    svc: &OperationService,
    call: OperationCall,
    made: Option<AgentId>,
    dir: &std::path::Path,
    e: OperationError,
    reason: String,
) -> OperationError {
    if let Some(agent) = made {
        svc.intents.discard_agent(agent).await;
    }
    write_failed(svc, call, made, dir, e.reason(), reason).await;
    e
}

/// Settles an automatic call its run left `starting`, as a start settles
/// one the last daemon left: an `intent` call whose intent was made (the
/// call names it, or the newest intent whose stored origin names the call)
/// is written `started` and names it; any other is [`fail_unrecorded`].
///
/// # Errors
///
/// [`OperationError::Store`] when the intent cannot be looked up or the call
/// written `started`: the call is left `starting`, and the next start
/// settles it.
pub(super) async fn settle_unrecorded(
    svc: &OperationService,
    mut call: OperationCall,
) -> Result<(), OperationError> {
    let made = match (call.outcome, call.intent_id) {
        (OperationOutcome::Intent, Some(intent)) => Some(intent),
        (OperationOutcome::Intent, None) => svc.store.intent_of_call(call.id).await?,
        (OperationOutcome::Chat, _) => None,
    };
    let Some(intent) = made else {
        fail_unrecorded(svc, call).await;
        return Ok(());
    };
    call.intent_id = Some(intent);
    mark_started(svc, &mut call).await?;
    tracing::info!(
        call = %call.id,
        intent = %intent,
        "a call of a prompt-based operation left starting names the intent it made, so it was marked started"
    );
    svc.bus.publish(EventKind::OperationCallUpdated(call));
    Ok(())
}

/// Writes an automatic call its run left `starting` failed with
/// [`RUN_UNRECORDED`], as [`write_failed`] does: the agent it names closed,
/// unless the run's own failure closed it already, and its folder removed.
async fn fail_unrecorded(svc: &OperationService, call: OperationCall) {
    let dir = svc.intents.paths().operation_call_dir(call.id);
    let made = call.agent_id;
    if let Some(agent) = made {
        if !closed_already(svc, agent).await {
            svc.intents.discard_agent(agent).await;
        }
    }
    let reason = RUN_UNRECORDED.to_owned();
    write_failed(svc, call, made, &dir, "run_unrecorded", reason).await;
}

/// Whether the agent `agent` is closed, or gone. One that cannot be read is
/// taken as open, so its close is tried and any refusal logged.
async fn closed_already(svc: &OperationService, agent: AgentId) -> bool {
    match svc.store.get_agent(agent).await {
        Ok(Some(found)) => found.closed_at.is_some(),
        Ok(None) => true,
        Err(_) => false,
    }
}

/// Removes the call's folder, marks the call failed with `reason`, naming
/// the agent `made` (if one was), publishes it and logs it by its id and
/// the fixed `code`. An intent the call names is kept. A write that fails
/// is logged by its class.
async fn write_failed(
    svc: &OperationService,
    mut call: OperationCall,
    made: Option<AgentId>,
    dir: &std::path::Path,
    code: &'static str,
    reason: String,
) {
    if let Err(removed) = remove_call_dir(dir) {
        not_removed(Some(call.id), removed.kind());
    }
    failed(call.id, code);
    call.state = CallState::Failed;
    call.agent_id = made;
    call.reason = Some(reason);
    call.updated_at = Utc::now();
    match svc.store.update_call(&call).await {
        Ok(()) => {
            svc.bus.publish(EventKind::OperationCallUpdated(call));
        }
        Err(stored) => failed(call.id, stored.class()),
    }
}

/// A failed call's reason: [`NOT_STARTED`] and the agent service's
/// sentence, or, for the `intent` outcome, [`NOT_MADE`] and only a sentence
/// making an intent from a message gives (an empty or too long seed, a
/// repository gone, the store's fixed ones); any other is `internal error`,
/// since its text can name a file or carry another service's words.
fn failed_reason(outcome: OperationOutcome, e: &OperationError) -> String {
    match outcome {
        // Its agent was made, and closed: its sentence says so alone.
        OperationOutcome::Chat if matches!(e, OperationError::MisplacedAgent) => e.message(),
        OperationOutcome::Chat => format!("{NOT_STARTED}{}", e.message()),
        OperationOutcome::Intent => {
            let sentence = match e {
                OperationError::Intent(
                    IntentError::Invalid(_) | IntentError::RepoNotFound | IntentError::Panicked,
                )
                | OperationError::Store(_) => e.message(),
                _ => "internal error".to_owned(),
            };
            format!("{NOT_MADE}{sentence}")
        }
    }
}

/// Logs that `call` failed, by a fixed code.
fn failed(call: OperationCallId, reason: &'static str) {
    tracing::warn!(%call, reason, "a call of a prompt-based operation failed");
}

/// Logs that a records folder could not be removed: by its call, when it
/// names one, and the error's kind.
pub(super) fn not_removed(call: Option<OperationCallId>, kind: std::io::ErrorKind) {
    let call = call.map(|id| id.to_string());
    tracing::warn!(
        call = call.as_deref(),
        ?kind,
        "a records folder of a call could not be removed"
    );
}

/// The records' count, those left out and the first shown on `call`, from
/// `composed`.
fn counted(call: &mut OperationCall, composed: &Composed) {
    call.records = composed
        .handed
        .iter()
        .take(MAX_CALL_RECORDS_SHOWN)
        .cloned()
        .collect();
    call.record_count = u64::try_from(composed.handed.len()).unwrap_or(u64::MAX);
    call.left_out = composed.left_out;
}

/// Where the records go for an agent at this place: a file for a folder or
/// worktree agent with no sandbox, else the message.
fn records_place(isolation: Isolation, sandbox: Option<SandboxKind>) -> RecordsPlace {
    match (isolation, sandbox) {
        (Isolation::Folder | Isolation::Worktree, None) => RecordsPlace::File,
        _ => RecordsPlace::Message,
    }
}

/// [`records_place`] of the agent made.
fn agent_place(agent: &Agent) -> RecordsPlace {
    records_place(agent.isolation, agent.sandbox.as_ref().map(|s| s.provider))
}

/// The repository the call runs in: the call's own, the operation's own,
/// the records', then the one this daemon used last.
///
/// # Errors
///
/// `repo_not_found` for a call's own gone, `RepositoryGone`,
/// `NoRepository`, and the store's.
pub(super) async fn repository_of(
    svc: &OperationService,
    op: &PromptOperation,
    asked: Option<RepoId>,
    gathered: &Gathered,
) -> Result<Repo, OperationError> {
    if let Some(id) = asked {
        return svc
            .store
            .get_repo(id)
            .await?
            .ok_or(OperationError::Agent(ServiceError::RepoNotFound));
    }
    if let Some(id) = op.repository {
        return svc
            .store
            .get_repo(id)
            .await?
            .ok_or(OperationError::RepositoryGone);
    }
    if let Some(identity) = records_identity(gathered) {
        if let Some(repo) = source_repo_for(svc.store.list_repos(), &identity).await? {
            return Ok(repo);
        }
    }
    match svc.store.last_used_repo().await? {
        Some(id) => svc
            .store
            .get_repo(id)
            .await?
            .ok_or(OperationError::NoRepository),
        None => Err(OperationError::NoRepository),
    }
}

/// The repository the records handed over name (their `repository` role,
/// in lower case), when every one of them names the same. None when there
/// are none, when one names none, or when two differ: one record among
/// many never chooses where the agent works.
fn records_identity(g: &Gathered) -> Option<String> {
    let mut named = g.records.iter().map(|(at, item)| {
        g.sources
            .get(*at)?
            .decl
            .role_field(Role::Repository)
            .and_then(|field| item.fields.get(&field.key))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_lowercase)
    });
    let first = named.next()??;
    named
        .all(|other| other.as_ref() == Some(&first))
        .then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_intent_call_s_reason_keeps_only_the_sentences_making_an_intent_gives() {
        let reason = |e: OperationError| failed_reason(OperationOutcome::Intent, &e);
        let said = |sentence: &str| format!("{NOT_MADE}{sentence}");
        assert_eq!(
            reason(IntentError::Invalid("seed text is empty".into()).into()),
            said("seed text is empty")
        );
        assert_eq!(
            reason(IntentError::RepoNotFound.into()),
            said("repo not found")
        );
        assert_eq!(reason(IntentError::Panicked.into()), said("internal error"));
        assert_eq!(
            reason(StoreError::Sqlx(sqlx::Error::PoolTimedOut).into()),
            said("internal error")
        );
        // Any other is said as an internal error: its own text can name a file a
        // flag gave, or carry another service's words.
        for other in [
            IntentError::ProgramUnavailable("/path/to/claude cannot run".into()),
            IntentError::ProgramHeld("/path/to/claude is held".into()),
            IntentError::Service(ServiceError::ProgramUnavailable(
                "/path/to/claude cannot run".into(),
            )),
        ] {
            assert_eq!(reason(other.into()), said("internal error"));
        }
        // A chat call's reason is the agent service's sentence, as it was.
        assert_eq!(
            failed_reason(OperationOutcome::Chat, &OperationError::NoRepository),
            format!("{NOT_STARTED}{}", OperationError::NoRepository.message())
        );
    }

    #[test]
    fn an_automatic_call_s_agent_made_out_of_place_is_said_alone() {
        assert_eq!(
            failed_reason(OperationOutcome::Chat, &OperationError::MisplacedAgent),
            "the operation's agent was not made where an automatic run may start one, so it was \
             closed"
        );
    }
}
