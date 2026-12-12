//! A call's run, in the order of a start: what it needs once its records and
//! repository are known (`prepare`), the program's checks (`admit`), its
//! row, and one new agent sent the message (`start_chat`), or, for the
//! `intent` outcome, one new intent seeded with it (`start_intent`). A
//! refusal before the row is written leaves nothing; one after it closes
//! what was made, removes the records folder and marks the call failed. No
//! log line here holds a prompt, a record's text, a label, a path or a model.

use std::fmt;
use std::path::PathBuf;

use chrono::Utc;
use serde_json::Value;
use smithagents_core::agent::{Agent, AgentProgram, Isolation, Repo};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, OperationCallId, RepoId};
use smithagents_core::intent::{CreateIntentRequest, IntentOrigin, OperationCallOrigin, SeedInput};
use smithagents_core::prompt_operation::{
    CallPreview, CallStarter, CallState, CallTarget, CapSetting, OperationCall, OperationOutcome,
    PromptOperation, MAX_CALL_RECORDS_SHOWN,
};
use smithagents_core::sandbox::{SandboxChoice, SandboxKind};
use smithagents_plugin_protocol::Role;

use super::compose::{compose, Composed, RecordsPlace};
use super::files::{remove_call_dir, write_records};
use super::records::{gather, Gather, Gathered};
use super::service::OperationService;
use super::OperationError;
use crate::intents::CreateExtras;
use crate::programs::{ProgramService, Use};
use crate::repo_identity::source_repo_for;
use crate::secrets::AgentEnv;
use crate::service::{refusal_sentence, ServiceError, StartGate};
use crate::store::{AgentTurnSettings, StoreError};

/// The start of a failed call's reason; the agent service's sentence
/// follows.
const NOT_STARTED: &str = "the operation's agent could not be started: ";
/// The same for the `intent` outcome; the intent service's sentence
/// follows.
const NOT_MADE: &str = "the operation's intent could not be made: ";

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

/// The operation's records, its repository, its program and place, and the
/// message, with the call's row made but not written.
///
/// # Errors
///
/// The records' refusals ([`gather`]), the repository's
/// (`repo_not_found`, `RepositoryGone`, `NoRepository`), the place's and
/// the message's ([`compose`]), and the store's.
pub(crate) async fn prepare(
    svc: &OperationService,
    op: PromptOperation,
    target: &CallTarget,
    repository: Option<RepoId>,
    starter: CallStarter,
) -> Result<Prepared, OperationError> {
    let cap = match op.record_cap {
        CapSetting::Default => svc.store.operation_caps().await?.record_cap,
        CapSetting::NoLimit => None,
        CapSetting::Limit(n) => Some(n),
    };
    let g = Gather {
        store: &svc.store,
        plugins: &svc.plugins,
        monitors: svc.monitors.as_ref(),
        now: Utc::now(),
    };
    let gathered = gather(&g, &op, target, cap).await?;
    let repo = repository_of(svc, &op, repository, &gathered).await?;
    let program = match op.program {
        Some(program) => program,
        None => svc.store.agent_defaults().await?.program,
    };
    let (isolation, sandbox) = svc.agents.new_agent_place(&repo).await?;
    // An intent's polish reads only inside the repository, and its agent's
    // place is decided when it starts: its records are in the message.
    let place = match op.outcome {
        OperationOutcome::Chat => records_place(isolation, sandbox),
        OperationOutcome::Intent => RecordsPlace::Message,
    };
    let id = OperationCallId::new();
    let composed = compose(
        &op,
        &gathered,
        place,
        cap,
        &svc.intents.paths().operation_call_dir(id),
    )?;
    let now = Utc::now();
    let call = OperationCall {
        id,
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
        let sentence = format!(
            "{} is held on this runtime and is being tried again",
            program.name()
        );
        return Err(ServiceError::ProgramHeld(sentence).into());
    }
    Ok(())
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
/// # Errors
///
/// The agent service's refusals; a records file that cannot be written
/// (`Store(Io)`); the store's.
pub(crate) async fn start_chat(
    svc: &OperationService,
    mut prepared: Prepared,
    admitted: Admitted,
) -> Result<OperationCall, OperationError> {
    let mut made = None;
    let sent = match send(svc, &mut prepared, admitted, &mut made).await {
        Ok(()) => mark_started(svc, &mut prepared.call).await,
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
/// `RecordsPlace::Message`), its origin the call, its program the
/// operation's; marks the call started with the intent. Nothing of the
/// program is asked first: the intent's polish and its start ask, as for
/// every intent. A refusal marks the call failed.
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
    };
    let extras = CreateExtras {
        origin: Some(IntentOrigin::Operation(OperationCallOrigin {
            call_id: prepared.call.id,
            operation_id: prepared.op.id.clone(),
            label: prepared.op.label.clone(),
            records: prepared.call.records.clone(),
            record_count: prepared.call.record_count,
        })),
        program: prepared.op.program,
        ..CreateExtras::default()
    };
    let made = match svc.intents.create_with(req, extras).await {
        Ok(intent) => {
            prepared.call.intent_id = Some(intent.id);
            mark_started(svc, &mut prepared.call).await
        }
        Err(e) => Err(e.into()),
    };
    match made {
        Ok(()) => Ok(called(svc, prepared)),
        Err(e) => {
            let dir = prepared.dir(svc);
            Err(fail(svc, prepared.call, None, &dir, e).await)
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
/// made, so its clone never holds the gate.
async fn send(
    svc: &OperationService,
    p: &mut Prepared,
    admitted: Admitted,
    made: &mut Option<AgentId>,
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
    let agent = svc
        .agents
        .create_agent_with_sandbox(
            p.repo.id,
            None,
            Some(p.program),
            Some(p.isolation),
            Some(choice),
        )
        .await?;
    *made = Some(agent.id);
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

/// Closes the agent `made` (if one was), removes the call's folder, marks
/// the call failed with `e`'s sentence (after [`NOT_STARTED`], or
/// [`NOT_MADE`] for the `intent` outcome), publishes it and logs it by its
/// id and `e`'s fixed code; `e` back.
async fn fail(
    svc: &OperationService,
    mut call: OperationCall,
    made: Option<AgentId>,
    dir: &std::path::Path,
    e: OperationError,
) -> OperationError {
    if let Some(agent) = made {
        svc.intents.discard_agent(agent).await;
    }
    if let Err(removed) = remove_call_dir(dir) {
        not_removed(Some(call.id), removed.kind());
    }
    failed(call.id, e.reason());
    let lead = match call.outcome {
        OperationOutcome::Chat => NOT_STARTED,
        OperationOutcome::Intent => NOT_MADE,
    };
    call.state = CallState::Failed;
    call.agent_id = made;
    call.reason = Some(format!("{lead}{}", e.message()));
    call.updated_at = Utc::now();
    match svc.store.update_call(&call).await {
        Ok(()) => {
            svc.bus.publish(EventKind::OperationCallUpdated(call));
        }
        Err(stored) => failed(call.id, stored.class()),
    }
    e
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
async fn repository_of(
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
        if let Some(repo) = source_repo_for(&svc.store, &identity).await? {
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
