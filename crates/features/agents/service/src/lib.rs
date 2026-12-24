//! Agent service: repos, agent lifecycle and turn orchestration.
//!
//! Each agent has at most one operation in flight that excludes others (a turn
//! or a close), tracked in a reservation map behind a `std::sync::Mutex` that is
//! never held across an `await`. A turn runs in its own task; its reservation is
//! released by a drop guard, so neither a panic nor an early return can leave
//! the agent unable to take another message. A turn of an agent that works in
//! place in a plain folder claims that folder in the same map, and the same
//! guard frees it: one such turn runs in a folder at a time.
//!
//! A message is kept only once the agent environment resolves: the source
//! passed in [`AgentServiceConfig`] is asked again at each message. The
//! turn's process is given those variables, and each value is masked
//! ([`Masker`]) in everything the turn prints before it is kept, published or
//! logged.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::StatusCode;
use chrono::Utc;
use futures::stream::BoxStream;
use futures::{FutureExt, StreamExt};
use helmsmith_protocol::agent::{
    next_agent_name, next_color, AddSourceControl, Agent, AgentProgram, AgentState, ChatMessage,
    Isolation, Repo, Role, INVALID_ISOLATION, PLANETS,
};
use helmsmith_protocol::chat::{ChatFrame, TurnError, TurnOutcome};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, IntentId, MessageId, RepoId};
use helmsmith_protocol::limits::{RateLimitReading, TurnUsage};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::sandbox::SandboxKind;

use helmsmith_contracts::agent::{Harness, HarnessEvent, ModelNotes, TurnRequest, TurnSignal};
use helmsmith_kernel::events::{DeltaHub, EventBus};
use helmsmith_kernel::git::{self, GitError};
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_limits_service::program_hold::{RunEnd, RunWatch};
use helmsmith_limits_service::LimitsMonitor;
use helmsmith_programs_service::{ProgramService, Use};
use helmsmith_repositories_service::repo_coord::RepoCoordinator;
use helmsmith_secrets_service::{
    masked_events, AgentEnv, AgentEnvSource, EnvRefusal, Masker, AGENT_ENV_CLASS,
};
use key_source::KeySources;

/// Prefix of the assistant message recorded when a turn fails.
pub(crate) const FAILURE_PREFIX: &str = "Agent process failed: ";
pub(crate) const STREAM_ENDED: &str = "stream ended before the turn completed";
/// After `TurnCompleted`, how long to let the harness process exit on its own
/// (so it can finish writing its session) before dropping, and so killing, it.
pub(crate) const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Optional settings for `create_agent_with`.
///
/// Which agents work in a set of working copies: an agent with no sandbox
/// and not in a container, of a repository with source control, with no
/// `intent_id`, no `branch`, and either no `base` or a commit given to
/// `create_agent_at` (an agent made from a branch), is a chat agent and works
/// in a working copy of every repository with source control of the runtime,
/// in a session of its own. An agent whose caller fixed `branch`, or gave
/// `base` with no commit, a plain repository's agent and an intent's agent
/// get one folder or worktree.
#[derive(Debug, Default, Clone)]
pub struct CreateAgentOptions {
    pub branch: Option<String>,
    pub intent_id: Option<IntentId>,
    /// Saved with the agent and passed with every turn. A chat agent in a
    /// set ignores it: its append is its set's own text, naming its working
    /// copies. An intent's agent keeps its own.
    pub system_prompt_append: Option<String>,
    /// The local branch to start from (read as `refs/heads/<base>`, never
    /// fetched); `None`: the repository's default branch. The caller checks
    /// the name first.
    pub base: Option<String>,
    /// The agent program the agent runs as, for its whole life; the default
    /// is Claude Code.
    pub program: AgentProgram,
    /// `Worktree` (the default) or `Container`; a plain repository's agent is
    /// a folder one whatever this says.
    pub isolation: Isolation,
    /// For a container agent: the environment the caller already resolved,
    /// which the container check uses instead of resolving it a second time
    /// (a secret provider's command runs once for one start). `None`: the
    /// check resolves it.
    pub env: Option<helmsmith_secrets_service::AgentEnv>,
    /// The sandbox the agent is made in; `None`: none. Decided by the caller
    /// (`new_agent_sandbox`, `intent_sandbox`).
    pub sandbox: Option<SandboxKind>,
    /// The role the agent plays, stored with it for its life; `None`: none.
    pub role: Option<helmsmith_protocol::skill_packs::RoleName>,
    /// `None`: the unit's `.references` is not touched. `Some`: it is
    /// replaced by these copies (none: only removed). Only a set made with no
    /// sandbox writes them ([`AgentService::make_set_agent`]); a Strands Box
    /// set removes an old folder and writes none.
    pub references: Option<ReferenceCopies>,
}

/// The skills an agent is pointed at ([`AgentService::skills_of`]): those
/// found, and the names asked for that no pack here holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedSkills {
    pub found: Vec<helmsmith_skill_packs_service::ResolvedSkill>,
    pub missing: Vec<String>,
}

/// The commit a new agent made from a branch is cut from (what that branch, which someone
/// else may have written, pointed at), and how its checkout on this computer runs:
/// [`git::Checkout::Untrusted`], or [`git::Checkout::FromSandbox`] for a branch a sandboxed
/// or container agent may have written
/// ([`Store::branch_worked_in_sandbox_or_container`]).
#[derive(Debug, Clone)]
pub(crate) struct FromCommit {
    /// The commit's id.
    pub(crate) id: String,
    pub(crate) checkout: git::Checkout,
}

pub(crate) struct Inner {
    pub(crate) store: Store,
    pub(crate) bus: EventBus,
    pub(crate) deltas: DeltaHub,
    pub(crate) harness: Arc<dyn Harness>,
    pub(crate) paths: Paths,
    pub(crate) quiet_after: Duration,
    pub(crate) tasks: TaskScope,
    pub(crate) repo_coord: RepoCoordinator,
    pub(crate) reserved: Mutex<Reserved>,
    pub(crate) limits: Option<LimitsMonitor>,
    pub(crate) programs: Option<ProgramService>,
    pub(crate) agent_env: Option<Arc<dyn AgentEnvSource>>,
    /// A message refused for its environment was logged at `warn`, and no
    /// environment has resolved since: the next refusal is a `debug` line.
    /// One for the service, not one for each agent.
    pub(crate) refusal_warned: AtomicBool,
    /// The same for a message refused for its program: its own flag, so
    /// neither refusal hides the other's first warning. Reset when a program
    /// was usable for a message.
    pub(crate) program_refusal_warned: AtomicBool,
    /// The programs whose refusal for a hold was logged at `warn`, and of
    /// which no message has been admitted since: the next refusal for one of
    /// them is a `debug` line. One program's warning never quiets another's.
    /// Never held across an `.await`.
    pub(crate) held_warned: std::sync::Mutex<HashSet<AgentProgram>>,
    /// The model warnings this service gave, so another daemon's in the same
    /// process never silences its own.
    pub(crate) model_notes: ModelNotes,
    /// One gate for each program's starts: an intent's start and a polish
    /// pass hold its shared side while they resolve and use the program's
    /// environment, and [`AgentService::quiet_program`] takes the exclusive
    /// side.
    pub(crate) start_gates: StartGates,
    /// The container agents being made: their id, name and colour, which the
    /// next choice counts as taken while the clone runs outside the creation
    /// lock. Never held across an `.await`.
    pub(crate) making: std::sync::Mutex<Vec<(AgentId, String, AgentColor)>>,
    /// How long a completed turn's process is given to exit by itself, in
    /// milliseconds: [`EXIT_GRACE`] unless a test shortened it.
    pub(crate) exit_grace_ms: AtomicU64,
    /// By agent, the key source its last Agent turn read, for the
    /// key-source notice ([`key_source`]). Never held across an `.await`.
    pub(crate) key_sources: Mutex<KeySources>,
    /// The watch every turn and close is told to.
    pub(crate) turn_watch: std::sync::Mutex<Option<Arc<dyn turn_watch::TurnWatch>>>,
    /// The skill packs a Claude Code turn is given ([`AgentService::set_skill_packs`]).
    pub(crate) skill_packs:
        std::sync::Mutex<Option<helmsmith_skill_packs_service::SkillPacksService>>,
    /// The stop of each running turn, by agent.
    pub(crate) turn_stops: std::sync::Mutex<HashMap<AgentId, turn_watch::TurnStop>>,
    /// How many step merges found their repository's git lock held.
    pub(crate) git_lock_waits: std::sync::atomic::AtomicUsize,
    /// By agent, the masker its file reads use ([`AgentService::masker_of`]).
    pub(crate) maskers: KeptMaskers,
    /// Each agent's row lock ([`AgentService::row_lock`]). An entry is never
    /// removed: an agent's id is never reused, and a removal would let two
    /// tasks hold two different locks for one agent. Never held across an
    /// `.await`.
    pub(crate) row_locks: std::sync::Mutex<HashMap<AgentId, Arc<tokio::sync::Mutex<()>>>>,
    /// The agents whose CLI's given-up warning is owed ([`cli_import`]).
    pub(crate) cli_owed: cli_import::OwedWarnings,
    /// What asks the sign-in service to check Claude Code's sign-in again
    /// ([`AgentService::set_sign_in_check`]).
    pub(crate) sign_in_check: std::sync::Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// By agent, the masker of its latest turn, or the one a file read resolved before any turn:
/// kept only while the agent is open. It holds the environment's values, so it has no
/// `Debug` and is never written anywhere; a daemon that stops drops them all.
#[derive(Default)]
pub(crate) struct KeptMaskers(std::sync::Mutex<HashMap<AgentId, Arc<Masker>>>);

impl KeptMaskers {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<AgentId, Arc<Masker>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn get(&self, agent: AgentId) -> Option<Arc<Masker>> {
        self.map().get(&agent).cloned()
    }

    /// Keeps `masker` as `agent`'s, in place of any other: a turn's start.
    pub(crate) fn keep(&self, agent: AgentId, masker: Arc<Masker>) {
        self.map().insert(agent, masker);
    }

    /// Keeps `masker` as `agent`'s unless it has one already, and answers the one kept: a
    /// turn that began meanwhile keeps its newer one.
    fn keep_unless_kept(&self, agent: AgentId, masker: Arc<Masker>) -> Arc<Masker> {
        Arc::clone(self.map().entry(agent).or_insert(masker))
    }

    pub(crate) fn forget(&self, agent: AgentId) {
        self.map().remove(&agent);
    }
}

/// The start gates, one for each program, made once with the service: no
/// lock guards them, and a program added to [`AgentProgram`] fails to
/// compile in [`StartGates::of`] until it has one.
#[derive(Default)]
pub(crate) struct StartGates {
    claude_code: Arc<tokio::sync::RwLock<()>>,
    agy: Arc<tokio::sync::RwLock<()>>,
    codex: Arc<tokio::sync::RwLock<()>>,
}

impl StartGates {
    pub(crate) fn of(&self, program: AgentProgram) -> Arc<tokio::sync::RwLock<()>> {
        let gate = match program {
            AgentProgram::ClaudeCode => &self.claude_code,
            AgentProgram::Agy => &self.agy,
            AgentProgram::Codex => &self.codex,
        };
        Arc::clone(gate)
    }
}

impl Inner {
    pub(crate) fn reserved(&self) -> MutexGuard<'_, Reserved> {
        // Map and set operations cannot leave it inconsistent, so a poisoned lock is still usable.
        self.reserved.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How long a completed turn's process is given to exit by itself.
    pub(crate) fn exit_grace(&self) -> Duration {
        Duration::from_millis(self.exit_grace_ms.load(Ordering::Relaxed))
    }

    /// The agents' kept key sources. A map's insert or removal cannot leave
    /// it inconsistent, so a poisoned lock is still usable.
    pub(crate) fn key_sources(&self) -> MutexGuard<'_, KeySources> {
        self.key_sources.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Configuration for [`AgentService::new`].
#[derive(Clone)]
pub struct AgentServiceConfig {
    pub store: Store,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub harness: Arc<dyn Harness>,
    pub paths: Paths,
    pub quiet_after: Duration,
    pub tasks: TaskScope,
    pub repo_coord: RepoCoordinator,
    pub limits: Option<LimitsMonitor>,
    pub programs: Option<ProgramService>,
    pub agent_env: Option<Arc<dyn AgentEnvSource>>,
}

/// What is claimed now: agents, and the plain folders their turns work in.
#[derive(Default)]
pub(crate) struct Reserved {
    /// What each agent is reserved for.
    pub(crate) agents: HashMap<AgentId, Slot>,
    /// The plain repositories with a turn of one of their in-place agents in
    /// flight: one agent works in a folder at a time.
    pub(crate) folders: HashSet<RepoId>,
    /// The name of each agent held for its CLI, for the sentence a refusal says.
    pub(crate) cli_names: HashMap<AgentId, String>,
    /// The agents an operation made, whose CLI waits until their first turn has ended.
    pub(crate) starting: HashSet<AgentId>,
}

impl Reserved {
    pub(crate) fn release(&mut self, id: AgentId, folder: Option<RepoId>) {
        // A turn's end, or a close, ends the wait of an operation's agent for its first turn.
        if matches!(self.agents.remove(&id), Some(Slot::Turn | Slot::Closing)) {
            self.starting.remove(&id);
        }
        self.cli_names.remove(&id);
        if let Some(repo) = folder {
            self.folders.remove(&repo);
        }
    }
}

/// A start's hold on its program's gate (the shared side), until it drops.
pub type StartGate = tokio::sync::OwnedRwLockReadGuard<()>;

/// A program's quiet window ([`AgentService::quiet_program`]): its start
/// gate closed and its open host agents reserved. Everything is given back
/// when it is dropped, whichever way the caller leaves, and the agents are
/// reserved before the gate is given back.
pub struct QuietProgram {
    agents: Vec<AgentId>,
    // Dropped in this order: the agents, then the gate.
    _reservations: Vec<Reservation>,
    _gate: tokio::sync::OwnedRwLockWriteGuard<()>,
}

impl QuietProgram {
    /// The agents the window reserved: the ones whose sessions a change of
    /// the program's sign-in folder forgets, in the store's one transaction
    /// with the record (`Store::set_setting_forgetting_sessions`).
    pub fn agents(&self) -> &[AgentId] {
        &self.agents
    }
}

/// How a turn ended.
pub(crate) enum TurnEnd {
    Done,
    Dead,
    /// Stopped through [`AgentService::stop_turn`]: the agent is `Done`.
    Stopped,
}

impl TurnEnd {
    /// The agent's state after a turn that ended so.
    pub(crate) fn state(&self) -> AgentState {
        match self {
            TurnEnd::Done | TurnEnd::Stopped => AgentState::Done,
            TurnEnd::Dead => AgentState::Dead,
        }
    }

    /// The frame that ends the turn `turn` on the hub: `completed`,
    /// `stopped`, or `failed` with its fixed code and sentence.
    pub(crate) fn frame(&self, turn: MessageId) -> ChatFrame {
        let (outcome, error) = match self {
            TurnEnd::Done => (TurnOutcome::Completed, None),
            TurnEnd::Stopped => (TurnOutcome::Stopped, None),
            TurnEnd::Dead => (TurnOutcome::Failed, Some(TurnError::turn_failed())),
        };
        ChatFrame::TurnEnded {
            turn,
            outcome,
            error,
        }
    }
}

/// Records what a turn reports for the limits through the monitor, when one
/// is connected: the run's usage, and every reading of the plan. A record
/// that cannot be saved is logged and the turn goes on.
pub(crate) struct TurnRecorder {
    pub(crate) monitor: Option<LimitsMonitor>,
    /// The program the agent runs, whose run it records.
    pub(crate) program: AgentProgram,
    pub(crate) agent_id: AgentId,
    /// The intent the agent was started for, read at the turn's start.
    pub(crate) intent_id: Option<IntentId>,
    /// The run reported its usage already: it is recorded once.
    pub(crate) usage_reported: bool,
}

impl TurnRecorder {
    pub(crate) async fn usage(&mut self, usage: &TurnUsage) {
        if std::mem::replace(&mut self.usage_reported, true) {
            tracing::debug!(agent_id = %self.agent_id, "a run's second usage report is not recorded");
            return;
        }
        let Some(monitor) = &self.monitor else {
            return;
        };
        if let Err(e) = monitor
            .record_turn(self.program, self.agent_id, self.intent_id, usage)
            .await
        {
            tracing::warn!(agent_id = %self.agent_id, "could not record the usage of a turn: {e}");
        }
    }

    pub(crate) async fn plan(&self, reading: &RateLimitReading) {
        let Some(monitor) = &self.monitor else {
            return;
        };
        if let Err(e) = monitor.record_plan(self.program, reading).await {
            tracing::warn!(agent_id = %self.agent_id, "could not record the plan's reading: {e}");
        }
    }
}

/// Assistant text of the running turn that is not saved yet.
///
/// Text is saved as its own message whenever a tool call follows it, so the
/// transcript keeps the order in which things happened. Separate text blocks
/// within one saved message are joined by a blank line.
///
/// The text has its row's id from the first text after the last take that
/// holds more than white space, so what streams of it and the row it is
/// saved as share one id.
#[derive(Default)]
pub(crate) struct Reply {
    pub(crate) pending: String,
    /// A text block started after the pending text.
    pub(crate) new_block: bool,
    /// Some assistant text of this turn has been taken for saving.
    pub(crate) taken_any: bool,
    /// The id of the pending text's row.
    id: Option<MessageId>,
    /// The bytes of the pending text [`Reply::push`] has given.
    given: usize,
}

/// A reply's text taken for saving, with the id of its row.
pub(crate) struct ReplyText {
    pub(crate) id: MessageId,
    pub(crate) text: String,
}

/// What [`Reply::push`] appended, with the id of the text it is part of.
pub(crate) struct Pushed {
    pub(crate) id: MessageId,
    pub(crate) text: String,
    /// The id is new: this is the text's first push.
    pub(crate) started: bool,
}

impl Reply {
    pub(crate) fn start_block(&mut self) {
        self.new_block = !self.pending.is_empty();
    }

    /// Appends `text`: the text's id and what of it was not given yet, the
    /// blank line before a new block included. `None` for an empty `text`,
    /// and while the pending text is white space alone, which [`Reply::take`]
    /// drops: it is given with the first text that holds more, so no id is
    /// given that no row will have.
    pub(crate) fn push(&mut self, text: &str) -> Option<Pushed> {
        if text.is_empty() {
            return None;
        }
        if std::mem::take(&mut self.new_block) {
            self.pending.push_str("\n\n");
        }
        self.pending.push_str(text);
        if self.pending.trim().is_empty() {
            return None;
        }
        let start = std::mem::replace(&mut self.given, self.pending.len());
        let started = self.id.is_none();
        Some(Pushed {
            id: *self.id.get_or_insert_with(MessageId::new),
            text: self.pending[start..].to_owned(),
            started,
        })
    }

    /// The pending text, if there is any worth saving, with its id; empties
    /// the buffer, and the next text has an id of its own.
    pub(crate) fn take(&mut self) -> Option<ReplyText> {
        self.new_block = false;
        self.given = 0;
        let text = std::mem::take(&mut self.pending);
        let id = self.id.take();
        if text.trim().is_empty() {
            return None;
        }
        self.taken_any = true;
        Some(ReplyText {
            id: id.unwrap_or_default(),
            text,
        })
    }
}

#[derive(Clone)]
pub struct AgentService {
    inner: Arc<Inner>,
}

/// How a row written under the row lock changed: published as
/// `MessageAppended` or `MessageUpdated`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowChange {
    Appended,
    Updated,
}

/// Proof that an agent's row lock is held ([`AgentService::row_lock`]).
pub(crate) struct RowGuard {
    agent: AgentId,
    _held: tokio::sync::OwnedMutexGuard<()>,
}

impl AgentService {
    /// Agent `agent`'s row lock: a row's write and its publish happen under
    /// it, so the rows of one agent reach the bus and the hub in the order
    /// they were written. The lock is cloned out of the map under the map's
    /// `std` lock, which is dropped before the agent's lock is awaited. Not
    /// reentrant: a task that holds a [`RowGuard`] never asks for another,
    /// so it never calls [`Self::store_row`] or anything that does.
    pub(crate) async fn row_lock(&self, agent: AgentId) -> RowGuard {
        let lock = Arc::clone(
            self.inner
                .row_locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(agent)
                .or_default(),
        );
        RowGuard {
            agent,
            _held: lock.lock_owned().await,
        }
    }

    /// Publishes `row` under the held lock: `MessageAppended` or
    /// `MessageUpdated` on the bus, then the row as a `part` frame on the
    /// hub under `turn`.
    pub(crate) fn publish_row(
        &self,
        guard: &RowGuard,
        turn: Option<MessageId>,
        change: RowChange,
        row: &ChatMessage,
    ) {
        let kind = match change {
            RowChange::Appended => EventKind::MessageAppended(row.clone()),
            RowChange::Updated => EventKind::MessageUpdated(row.clone()),
        };
        self.inner.bus.publish(kind);
        let frame = ChatFrame::Part {
            message: Box::new(row.clone()),
        };
        self.inner.deltas.publish(guard.agent, turn, frame);
    }

    /// Takes agent `agent`'s row lock, runs `write` (one store call that
    /// answers the row it wrote, or `None` when there was none), and
    /// publishes the row ([`Self::publish_row`]) before the lock is let go.
    ///
    /// # Errors
    /// The write's store error; nothing is published then.
    pub(crate) async fn store_row<F, Fut>(
        &self,
        agent: AgentId,
        turn: Option<MessageId>,
        change: RowChange,
        write: F,
    ) -> Result<Option<ChatMessage>, ServiceError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Option<ChatMessage>, StoreError>>,
    {
        let guard = self.row_lock(agent).await;
        let row = write().await?;
        if let Some(row) = &row {
            self.publish_row(&guard, turn, change, row);
        }
        Ok(row)
    }

    /// As [`Self::store_row`] for a write that always answers its row: an
    /// insert.
    ///
    /// # Errors
    /// The write's store error.
    pub(crate) async fn store_new_row<F, Fut>(
        &self,
        agent: AgentId,
        turn: Option<MessageId>,
        write: F,
    ) -> Result<ChatMessage, ServiceError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<ChatMessage, StoreError>>,
    {
        let stored = self
            .store_row(agent, turn, RowChange::Appended, || async {
                write().await.map(Some)
            })
            .await?;
        stored.ok_or_else(|| {
            ServiceError::Store(StoreError::Corrupt(
                "an inserted row was not given back".to_owned(),
            ))
        })
    }
}

impl AgentService {
    pub fn new(config: AgentServiceConfig) -> Self {
        AgentService {
            inner: Arc::new(Inner {
                store: config.store,
                bus: config.bus,
                deltas: config.deltas,
                harness: config.harness,
                paths: config.paths,
                quiet_after: config.quiet_after,
                tasks: config.tasks,
                repo_coord: config.repo_coord,
                reserved: Mutex::default(),
                limits: config.limits,
                programs: config.programs,
                agent_env: config.agent_env,
                refusal_warned: AtomicBool::new(false),
                program_refusal_warned: AtomicBool::new(false),
                held_warned: std::sync::Mutex::default(),
                model_notes: ModelNotes::default(),
                start_gates: StartGates::default(),
                making: std::sync::Mutex::default(),
                exit_grace_ms: AtomicU64::new(
                    u64::try_from(EXIT_GRACE.as_millis()).unwrap_or(u64::MAX),
                ),
                key_sources: Mutex::default(),
                turn_watch: std::sync::Mutex::default(),
                skill_packs: std::sync::Mutex::default(),
                turn_stops: std::sync::Mutex::default(),
                git_lock_waits: std::sync::atomic::AtomicUsize::new(0),
                maskers: KeptMaskers::default(),
                row_locks: std::sync::Mutex::default(),
                cli_owed: cli_import::OwedWarnings::default(),
                sign_in_check: std::sync::Mutex::default(),
            }),
        }
    }

    /// Gives a completed turn's process `grace` to exit by itself instead of
    /// [`EXIT_GRACE`], so a test whose program outlives its answer does not
    /// wait the full time. Whole milliseconds.
    #[cfg(feature = "test-util")]
    pub fn with_exit_grace(&self, grace: Duration) {
        let millis = u64::try_from(grace.as_millis()).unwrap_or(u64::MAX);
        self.inner.exit_grace_ms.store(millis, Ordering::Relaxed);
    }

    /// The limits monitor, if one was connected at startup.
    pub fn limits(&self) -> Option<LimitsMonitor> {
        self.inner.limits.clone()
    }

    /// The programs' status, if one was connected at startup.
    pub fn programs(&self) -> Option<ProgramService> {
        self.inner.programs.clone()
    }

    /// Tells the program status how agent `id`'s run of `program` ended, when
    /// one is connected. Never fails the turn: a failed write is logged by
    /// `record_run` itself.
    pub(crate) async fn record_run_end(&self, program: AgentProgram, end: RunEnd, id: AgentId) {
        if let Some(programs) = self.programs() {
            programs.record_run(program, end, Some(id)).await;
        }
    }

    /// Tells the agents' environment source how a turn or a polish pass of
    /// `program` went, when one is connected (a no-op without one). The
    /// source never fails it: [`AgentEnvSource::note_turn`] stores, sets
    /// holds and returns. A source that panics does not skip what ends the
    /// turn (its state, its release): the panic is caught here and said in a
    /// fixed sentence.
    pub async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) {
        let Some(source) = self.inner.agent_env.as_ref() else {
            return;
        };
        let told = AssertUnwindSafe(source.note_turn(program, signal))
            .catch_unwind()
            .await;
        if told.is_err() {
            tracing::warn!(
                program = program.name(),
                "the agents' source could not read a turn"
            );
        }
    }

    /// Per-agent turn delta hub.
    pub fn deltas(&self) -> &DeltaHub {
        &self.inner.deltas
    }

    /// Shared background task scope.
    pub fn tasks(&self) -> &TaskScope {
        &self.inner.tasks
    }

    /// Shared repository mutation coordinator.
    pub fn repo_coord(&self) -> &RepoCoordinator {
        &self.inner.repo_coord
    }

    /// Cancels tracked turns and waits up to `grace` for them to wind down.
    pub async fn shutdown(&self, grace: Duration) -> bool {
        self.inner.tasks.shutdown(grace).await
    }

    /// The agent environment now, `AgentEnvUnresolved` with its sentence, or
    /// `ProgramHeld` with the hold's when the source holds the program (a
    /// sign-in that is gone).
    ///
    /// The source is asked each time: nothing of an environment is kept from
    /// one call to the next. Without a source, no variables. [`Self::masker_of`]
    /// keeps a masker made from it while its agent is open.
    ///
    /// Resolved for `program`'s agents: a variable the sign-in rules give to
    /// ANOTHER program is not resolved at all (its command or reference
    /// never runs, and its failure refuses nothing here).
    ///
    /// # Errors
    ///
    /// `AgentEnvUnresolved` or `ProgramHeld`, as above.
    pub async fn agent_env(&self, program: AgentProgram) -> Result<AgentEnv, ServiceError> {
        let Some(source) = self.inner.agent_env.as_ref() else {
            return Ok(AgentEnv::default());
        };
        let rules = self.programs().map(|programs| programs.rules());
        let skip = move |name: &str| {
            rules
                .as_ref()
                .and_then(|rules| rules.program_of(name))
                .is_some_and(|owner| owner != program)
        };
        match source.agent_env_checked(program, &skip).await {
            Ok(env) => {
                self.inner.refusal_warned.store(false, Ordering::Relaxed);
                Ok(env)
            }
            Err(EnvRefusal::Unresolved(sentence)) => {
                Err(ServiceError::AgentEnvUnresolved(sentence))
            }
            // A hold, as any other: what asked waits (a message is refused
            // and not kept, an intent stays queued).
            Err(EnvRefusal::Held(sentence)) => Err(ServiceError::ProgramHeld(sentence)),
        }
    }

    /// [`Self::agent_env`] for a use of `program` that is no turn (a file read's masker, a
    /// sidekick), behind the gate a turn's start passes: a held program refuses it with
    /// `ProgramHeld` before anything resolves. A message's use: a probing program lets it
    /// through, and no claim is taken.
    ///
    /// # Errors
    ///
    /// `ProgramHeld`, then [`Self::agent_env`]'s.
    pub async fn admitted_env(&self, program: AgentProgram) -> Result<AgentEnv, ServiceError> {
        if let Some(programs) = self.programs() {
            if let Err(held) = programs.admit(program, Use::Message) {
                return Err(ServiceError::ProgramHeld(refusal_sentence(program, held)));
            }
        }
        self.agent_env(program).await
    }

    /// The masker `agent`'s file reads use: its latest turn's; with none, the environment
    /// resolved once, as a turn's start resolves it, and kept while the agent is open. A read
    /// that resolves while its agent closes keeps nothing.
    ///
    /// # Errors
    ///
    /// `ProgramHeld` or `AgentEnvUnresolved`, as a turn's start; the store's error when the
    /// agent's row cannot be read again.
    pub async fn masker_of(&self, agent: &Agent) -> Result<Arc<Masker>, ServiceError> {
        if let Some(kept) = self.inner.maskers.get(agent.id) {
            return Ok(kept);
        }
        let env = self.admitted_env(agent.program).await?;
        let kept = self
            .inner
            .maskers
            .keep_unless_kept(agent.id, Arc::new(Masker::new(&env)));
        let open = crate::rows::agents::AgentRows::get_agent(&self.inner.store, agent.id)
            .await?
            .is_some_and(|row| row.closed_at.is_none());
        if !open {
            self.inner.maskers.forget(agent.id);
        }
        Ok(kept)
    }

    /// How many agents have a kept masker.
    #[cfg(test)]
    pub(crate) fn kept_maskers(&self) -> usize {
        self.inner.maskers.map().len()
    }
}

pub mod agent_files;
mod agents;
mod box_sets;
mod cli;
mod cli_import;
mod closing;
mod containers;
pub mod copy_settings;
mod error;
#[cfg(any(test, feature = "test-util"))]
pub mod fixtures;
mod key_source;
mod merges;
pub mod parts;
mod references;
mod repos;
mod reservation;
mod sandbox_sets;
mod sandboxes;
mod set_brief;
mod sets;
mod sign_in_sessions;
mod turn;
mod turn_parts;
pub mod turn_watch;
/// The AI SDK stream's encoder, where the daemon has always found it.
pub use helmsmith_chat_adapters::ai_sdk as ui_stream;
pub mod working_copies;

/// The agents', the messages' and the working copies' rows in the daemon's
/// state database.
pub mod rows {
    pub mod agents;
    pub mod cli;
    pub mod messages;
    pub mod working_copies;
}

/// The agents' and an agent's folder's routes.
pub mod routes {
    pub mod agent_files;
    pub mod agents;
    pub mod terminals;
    #[cfg(test)]
    mod tests;
}

#[cfg(all(test, feature = "test-util"))]
mod tests;

pub use agents::default_place;
pub use containers::{
    clone_failed, delivery_failed, delivery_needs_token, env_collision, DELIVERY_HOST_NOT_PLAIN,
    FROM_BRANCH, NEEDS_CONTAINER, NEEDS_REMOTE, NOTHING_TO_DELIVER, NOT_IN_TIME, REMOTE_NOT_HTTPS,
    SIGN_IN_NEEDS_TOKEN, UNDELIVERED_WORK, WORK_MISSING,
};
pub use error::ServiceError;
pub use error::{refusal_sentence, PROGRAM_HELD_CLASS, PROGRAM_UNAVAILABLE_CLASS};
pub use helmsmith_isolation_service::sandbox::{SandboxCode, SandboxRefusal};
use repos::discard_unsaved;
// The tests' world (`fixtures::ServiceForTests`) hands a reservation out;
// nothing else outside this crate sees one.
pub use agent_files::CopiesChanged;
pub use closing::CloseAnswer;
pub use merges::MergeAnswer;
pub use references::{
    document_folders_of, DocumentFolders, ReferenceCopies, ReferenceCopy, ARTIFACTS_FOLDER,
    REFERENCES_FOLDER, REFERENCES_REMOVE_DEPTH,
};
#[cfg(not(any(test, feature = "test-util")))]
pub(crate) use reservation::{Reservation, Slot};
#[cfg(any(test, feature = "test-util"))]
pub use reservation::{Reservation, Slot};
pub use sandboxes::{sign_in_not_carried, NOT_FOR_CONTAINER, SIGN_IN_NEEDS_VARIABLE};
pub use set_brief::{
    box_session_append, sandbox_session_append, session_append, SetBrief, SANDBOX_REFUSALS,
    SANDBOX_SET_COMMIT,
};
pub use set_brief::{meta_sentence, sandbox_others, unshared_sentences};
pub use sets::{could_not_start, named_repo_of_start, read_named_repo, set_start_error};
pub use sets::{kept_sentence, CopyRemoval, SetPlan, NOT_CHECKED, NOT_CLEAN};
pub use sign_in_sessions::AgentServiceSessions;
pub use turn::Sent;
use turn_parts::TurnParts;
pub use turn_watch::{TurnOver, TurnWatch, STOPPED_BY_THE_FLOW};
