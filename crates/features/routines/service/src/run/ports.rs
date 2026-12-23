//! What a routine's run needs of the rest of the daemon, as ports: the shared
//! gate of automatic starts, and the intents and agents a Solo run starts.
//! The daemon fills them; the routines' own tests use fakes.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_intents_service::{NewRoutineIntent, Withdrawn};
use helmsmith_kernel::store::StoreError;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_operations_service::{AutomaticGate, GateRefusal, SlotUser};
use helmsmith_protocol::agent::{AgentProgram, Isolation};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId, RoutineId};
use helmsmith_protocol::intent::{Intent, IntentState};

use crate::rows::StoredRoutine;

/// The shared gate, as a routine's run checks it.
#[async_trait]
pub trait RunGate: Send + Sync + 'static {
    /// The lock every automatic start checks and claims under.
    fn starts(&self) -> Arc<tokio::sync::Mutex<()>>;
    /// This daemon's default program.
    async fn default_program(&self) -> Result<AgentProgram, StoreError>;
    /// Any hold on `program`, a probing one included.
    fn program_refusal(&self, program: AgentProgram) -> Option<GateRefusal>;
    /// A hold on every start, `program`'s plan, `repo`'s disk.
    async fn limits_refusal(
        &self,
        program: AgentProgram,
        repo: RepoId,
    ) -> Result<Option<GateRefusal>, StoreError>;
    /// The slot, for a routine's run: "automatic_at_once", "alert_waits" or
    /// "queue_limit".
    async fn slot_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError>;
    /// The day's 50.
    async fn day_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError>;
}

#[async_trait]
impl RunGate for AutomaticGate {
    fn starts(&self) -> Arc<tokio::sync::Mutex<()>> {
        AutomaticGate::starts(self).mutex()
    }

    async fn default_program(&self) -> Result<AgentProgram, StoreError> {
        AutomaticGate::default_program(self).await
    }

    fn program_refusal(&self, program: AgentProgram) -> Option<GateRefusal> {
        AutomaticGate::program_refusal(self, program)
    }

    async fn limits_refusal(
        &self,
        program: AgentProgram,
        repo: RepoId,
    ) -> Result<Option<GateRefusal>, StoreError> {
        AutomaticGate::limits_refusal(self, program, Some(repo)).await
    }

    async fn slot_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError> {
        AutomaticGate::slot_refusal(self, now, SlotUser::Routine).await
    }

    async fn day_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError> {
        AutomaticGate::day_refusal(self, now).await
    }
}

/// A run's intent, as the run reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunIntent {
    pub state: IntentState,
    pub agent: Option<AgentId>,
    /// Its agent is there and not closed.
    pub agent_open: bool,
}

/// What a Solo run's make-and-send came to.
#[derive(Debug)]
pub enum SoloStart {
    /// Sent: its agent is made.
    Sent(Intent),
    /// Made, and waiting in the queue: it counts as going.
    Queued(Intent),
    /// The intent could not be made.
    NotMade,
    /// Made, and its Send refused: the intent is left `Complete`.
    Refused(Intent),
}

/// What holds a plain folder: a `Sent` intent with an open agent there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderHolder {
    /// An intent with no routine origin: a person's own.
    Person,
    /// A run of a routine (this one or another), by its intent and agent.
    Routine {
        routine: RoutineId,
        intent: IntentId,
        agent: Option<AgentId>,
    },
}

/// The intents and agents a Solo run reads and starts.
#[async_trait]
pub trait SoloRuns: Send + Sync + 'static {
    /// The run's intent `id`, if there.
    async fn intent_of(&self, id: IntentId) -> Result<Option<RunIntent>, StoreError>;
    /// Whether `agent` has a turn in flight.
    fn turn_in_flight(&self, agent: AgentId) -> bool;
    /// Whether `agent` waits on the person: a question or an approval.
    fn waits_for_person(&self, agent: AgentId) -> bool;
    /// What holds the plain folder `repo` now, if anything. Reads only.
    async fn folder_holder(&self, repo: RepoId) -> Result<Option<FolderHolder>, StoreError>;
    /// None: the queue would start an intent of `routine` now; Some: it would
    /// not ("queue_waits", every start alike unless only the folder is busy).
    /// `freeing` is the intent the run resolves first. Reads only.
    async fn queue_refusal(
        &self,
        routine: &StoredRoutine,
        freeing: Option<IntentId>,
    ) -> Result<Option<GateRefusal>, StoreError>;
    /// Makes the run's intent and sends it.
    async fn make_and_send(&self, new: NewRoutineIntent) -> SoloStart;
    /// Ends a routine's intent that has not started, in one step under the
    /// intents' start lock.
    async fn withdraw_and_resolve(&self, id: IntentId) -> Result<Withdrawn, StoreError>;
    /// Resolves a `Complete` routine intent: made and never sent.
    async fn resolve_made(&self, id: IntentId) -> Result<(), StoreError>;
    /// Resolves a `Sent` intent, then closes `agent`, keeping its worktree;
    /// a fixed code when either refuses.
    async fn resolve_and_close(
        &self,
        id: IntentId,
        agent: Option<AgentId>,
    ) -> Result<(), &'static str>;
    /// Where a new agent of `routine`'s repository works.
    async fn place_of(&self, routine: &StoredRoutine) -> Result<Isolation, StoreError>;
}

/// What an agent's copies hold that is not pushed or merged, as a work read
/// sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkSeen {
    Waiting,
    Clean,
    Unread,
    /// A plain folder's: its work is in the person's own folder, not counted.
    LeftOut,
}

/// What a routine's work read asks of each run's agent.
#[async_trait]
pub trait WorkReads: Send + Sync + 'static {
    /// What the agent's copies hold that is not pushed or merged, open or
    /// closed. `LeftOut` for a plain folder; `Clean` for a container agent
    /// that delivered.
    async fn work_of(&self, agent: AgentId) -> WorkSeen;
}

/// What a routine's runs are wired with.
#[derive(Clone)]
pub struct RunParts {
    pub gate: Arc<dyn RunGate>,
    pub solo: Arc<dyn SoloRuns>,
    /// The work read's port.
    pub work: Arc<dyn WorkReads>,
    /// Where each run's carrier goes on, off every lock.
    pub tasks: TaskScope,
}
