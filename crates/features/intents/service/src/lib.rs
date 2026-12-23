//! Intent service: create, read, edit, version listing and the polish
//! pipeline (pass 1, steering questions, pass 2, retry, restart recovery).
//!
//! Mutations of one intent are serialized through [`IntentService::reserve`].
//! The choice is a per-intent `tokio::sync::Mutex`: a second mutation waits
//! its turn instead of failing. `update` and `retry_polish` refuse an intent
//! whose stored phase is `Polishing` with [`IntentError::Polishing`]; `answer`
//! is valid only in the questions phase and refuses every other phase with
//! [`IntentError::InvalidState`], naming the phase. The polish job itself
//! holds the reservation only while it applies results, never across harness
//! calls. A review that confirms a dependency also takes a service-wide
//! dependency lock across its cycle check and save. Locks are always taken in
//! one order: the start lock, then a reservation, then the dependency lock.
//!
//! A polish pass runs as a background job whose claim on the intent is the
//! stored `Polishing{pass}` phase. The job always moves the intent on: to its
//! result, or to `Failed{pass, message}` on an error or a (caught) panic, with
//! a drop guard as the backstop when the job ends any other way. Jobs lost
//! with a daemon restart are failed by [`IntentService::recover`]. The calls
//! that write `Polishing{pass}` (`create`, `answer`, `retry_polish`) run on
//! their own task, so a caller that stops waiting cannot separate that write
//! from the start of the pass.
//!
//! Execution: [`IntentService::send`] accepts a `Complete` intent and either
//! starts its agent at once or leaves it `Queued` for the scheduler
//! ([`crate::queue`]), which calls [`IntentService::start`] when its
//! dependencies are `Resolved`, no limit holds it and a slot is free; both
//! decide through one helper, `IntentService::startable`. Deciding to start
//! and starting happen under one service-wide start lock (`send` and every
//! scheduler pass take it), so intent starts never overrun the queue limit
//! by a race (agents the user messages directly may; they never wait).
//! A start re-reads the intent under its reservation, does nothing to an
//! intent already `Sent`, and refuses (recording why in `last_start_error`)
//! while an open agent is attached to the intent, as a start interrupted
//! between creating the agent and saving `Sent` leaves it; so an intent never
//! gets a second agent. `send`, `start`, `resolve` and `set_agent_defaults`
//! run detached like `create`.
//!
//! A start and a polish pass each ask the agent service for the agent's
//! environment, again for each one (`AgentService::agent_env`): a start
//! first, before git runs or anything of it is made, and its agent's first
//! message is given what it resolved; a pass before it runs. While the
//! environment does not resolve a start fails as any other (its sentence in
//! `last_start_error`, Send answering 409 `agent_env_unresolved`) and a
//! pass fails with `polish pass N could not start: ` and the sentence; the
//! log gives only the failure's class, since the sentence names variables
//! of `secrets.toml`. What a pass's program answers is masked before
//! anything reads it, and what is logged of a pass is masked for the log.
//!
//! On a repository with no source control the agent works in the folder
//! itself, so its intents take turns: the queue starts none on a folder
//! that `IntentService::held_folders` names, and Send on such a folder
//! queues the intent.
//!
//! The limits ([`helmsmith_limits_service`]) are a second reason an intent waits: it
//! starts only when its accepted dependencies are resolved, its plain folder
//! is not held, no hold is on every intent, its repository's disk is not
//! under the floor, and a slot is free; an intent held by its folder or by
//! its repository's disk takes no slot. With every limit off a start asks
//! the limits nothing, so nothing there can fail or hold it; while starts
//! are spaced, the oldest ready intent is the one that may start. A chat
//! message, an agent the owner starts, a polish pass and a turn in flight
//! are never held.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use chrono::{DateTime, TimeDelta, Utc};
use futures::FutureExt;
use helmsmith_protocol::agent::{
    is_model_name, Agent, AgentProgram, AgentState, Effort, Isolation, Repo, Role,
    INVALID_ISOLATION, INVALID_MODEL,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::feedback::IdeaPackage;
use helmsmith_protocol::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use helmsmith_protocol::intent::IntentOrigin;
use helmsmith_protocol::intent::{
    slugify, AgentDefaults, Answer, AnswerInput, ContainerSettings, Content, CreateIntentRequest,
    Intent, IntentFilter, IntentKind, IntentState, IntentVersion, IsolationSettings, Item,
    ItemStatus, Patch, Phase, ProgramSettings, ReviewAction, Seed, SeedInput, SeedSource,
    VersionAuthor, INVALID_ISOLATION_SETTINGS,
};
use helmsmith_protocol::limits::{Limits, TurnUsage};
use helmsmith_protocol::sandbox::{SandboxKind, SandboxSettings, INVALID_SANDBOX_SETTINGS};
use helmsmith_protocol::secrets::{assigns_sign_in, CLAUDE_CODE_SIGN_IN};
use serde::{Deserialize, Deserializer};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

use crate::brief::{DepSummary, Place};
use crate::polish::{
    apply_pass1, apply_pass2, pass1_request, pass2_request, seed_from_transcript,
    would_create_cycle, Candidate, DepContext, PolishError, SeedError, MAX_SEED_BYTES,
};
use crate::queue::Kicker;
use helmsmith_agents_service::{
    refusal_sentence, AgentService, CreateAgentOptions, ServiceError, PROGRAM_HELD_CLASS,
    PROGRAM_UNAVAILABLE_CLASS,
};
use helmsmith_contracts::agent::{
    Harness, HarnessError, ModelNotes, StructuredResult, TurnEnded, TurnRefusal, TurnSignal,
};
use helmsmith_isolation_service::sandbox::settings::refusal;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::git::{self, GitError};
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::{Store, StoreError, AGENT_DEFAULTS_KEY};
use helmsmith_kernel::tasks::{DetachedError, TaskScope};
use helmsmith_limits_service::program_hold::RunEnd;
use helmsmith_programs_service::{Admit, NotAdmitted, ProbeClaim, Use};
use helmsmith_secrets_service::{AgentEnv, Masker, AGENT_ENV_CLASS};

/// Highest queue limit accepted (0 or none means no limit).
pub(crate) const QUEUE_LIMIT_MAX: u32 = 64;
/// Why a start fails when the stored base branch is not a usable branch name
/// (the name is not repeated).
pub(crate) const BASE_BRANCH_INVALID: &str = "the branch this intent starts from no longer exists";
/// How long to wait for a turn to end before trying again to close the agent
/// of a failed start (in case the end of the turn was never published).
pub(crate) const CLOSE_RETRY: Duration = Duration::from_secs(30);

pub(crate) const TITLE_MAX: usize = 120;
pub(crate) const ITEM_MAX: usize = 2000;
/// Characters allowed in a current behavior set through `update`: what
/// polish holds the model to as well.
pub(crate) const BEHAVIOR_MAX: usize = crate::polish::MAX_BEHAVIOR_CHARS;
pub(crate) const DEFAULT_TITLE: &str = "Untitled intent";
/// The length limit `slugify` applies; numbered slugs keep to it too.
pub(crate) use helmsmith_protocol::intent::SLUG_MAX;
/// Saves tried when concurrent writers keep taking the slug picked for a title.
pub(crate) const SLUG_SAVE_ATTEMPTS: usize = 8;
/// Attempts at recording a polish failure before leaving it to `recover`.
pub(crate) const FAIL_ATTEMPTS: u32 = 3;
pub(crate) const RESTART_MESSAGE: &str = "polish was interrupted by a daemon restart; retry";
/// Why a fixed item cannot be reviewed away.
pub(crate) const FIXED_ITEM: &str = "this item is fixed: it cannot be edited or dropped";

/// Starts a polish pass for an intent in the background. Without one set,
/// the service runs passes itself (see [`IntentService::set_polish_runner`]).
pub trait PolishRunner: Send + Sync {
    fn start(&self, id: IntentId, pass: u8);
}

/// What [`IntentService::create_with`] adds to a new intent beyond the
/// request.
///
/// The fixed items are accepted from the start and stay as they are: polish
/// pass 2 keeps them first ([`crate::polish::apply_pass2`]) and a review
/// cannot edit or drop them.
#[derive(Debug, Clone, Default)]
pub struct CreateExtras {
    /// The branch the intent's agent starts from.
    pub base_branch: Option<String>,
    /// Where the intent came from: where a Submit-made intent's files are,
    /// or the plugin's record it was made from.
    pub origin: Option<IntentOrigin>,
    /// Acceptance criteria, in order (an idea package's).
    pub fixed_criteria: Vec<String>,
    /// An intent of the same repository this one depends on (an
    /// implementation intent's idea intent); the item's text is its title.
    pub fixed_dependency: Option<IntentId>,
    /// The program its agent runs (a prompt-based operation's); none: the
    /// default program when its agent is made.
    pub program: Option<AgentProgram>,
    /// The group whose queue rules hold it.
    pub group_id: Option<helmsmith_protocol::ids::GroupId>,
    /// The role its agent plays; never the chief of staff's.
    pub role: Option<helmsmith_protocol::skill_packs::RoleName>,
    /// The skills its brief names (`<pack>:<skill>`); none: its role's.
    pub skills: Vec<String>,
}

/// A `Complete` intent made with no polish ([`IntentService::make_complete_intent`]):
/// everything its brief needs, given by the daemon's own caller.
#[derive(Debug, Clone)]
pub struct NewCompleteIntent {
    pub repo_id: RepoId,
    pub more_repo_ids: Vec<RepoId>,
    pub title: String,
    pub kind: IntentKind,
    pub behavior: String,
    /// Its acceptance criteria, accepted and fixed, in order.
    pub criteria: Vec<String>,
    pub references: Vec<helmsmith_protocol::references::Reference>,
    pub role: Option<helmsmith_protocol::skill_packs::RoleName>,
    pub skills: Vec<String>,
    pub group_id: Option<helmsmith_protocol::ids::GroupId>,
    pub base_branch: Option<String>,
    pub program: Option<AgentProgram>,
}

/// The agent defaults as a request gives them
/// ([`IntentService::put_agent_defaults`]): the record, with the program and
/// each program's model and effort optional. A body without one of them
/// keeps what is stored (an app from before the programs sends the queue
/// limit and the limits alone); a body with one replaces it whole. Neither
/// may be null.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct AgentDefaultsRequest {
    pub queue_limit: Option<u32>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default, deserialize_with = "present")]
    pub program: Option<AgentProgram>,
    #[serde(default, deserialize_with = "present")]
    pub programs: Option<ProgramSettings>,
    /// Optional as the program is: absent keeps what is stored, present
    /// replaces it whole, never null.
    #[serde(default, deserialize_with = "present")]
    pub isolation: Option<IsolationRequest>,
}

/// The `isolation` of a `PUT` body: replaces the stored settings whole.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct IsolationRequest {
    #[serde(default)]
    pub default: Isolation,
    #[serde(default)]
    pub container: ContainerSettings,
    /// Absent keeps what is stored (the rule one level down); never null.
    #[serde(default, deserialize_with = "present")]
    pub sandbox: Option<SandboxSettings>,
}

impl IsolationRequest {
    /// The settings to store: the request's own, and `stored`'s sandbox when
    /// the request has none.
    pub fn into_settings(self, stored: &IsolationSettings) -> IsolationSettings {
        IsolationSettings {
            default: self.default,
            container: self.container,
            sandbox: self.sandbox.unwrap_or_else(|| stored.sandbox.clone()),
        }
    }
}

impl From<IsolationSettings> for IsolationRequest {
    fn from(settings: IsolationSettings) -> Self {
        IsolationRequest {
            default: settings.default,
            container: settings.container,
            sandbox: Some(settings.sandbox),
        }
    }
}

impl From<AgentDefaults> for AgentDefaultsRequest {
    /// The whole record: nothing stored is kept.
    fn from(defaults: AgentDefaults) -> Self {
        AgentDefaultsRequest {
            queue_limit: defaults.queue_limit,
            limits: defaults.limits,
            program: Some(defaults.program),
            programs: Some(defaults.programs),
            isolation: Some(defaults.isolation.into()),
        }
    }
}

/// A member that is in the body, read as its own type (so a null is refused
/// as it is where the member is not optional).
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Exclusive right to mutate one intent; released on drop.
pub struct Reservation {
    pub(crate) _guard: OwnedMutexGuard<()>,
}

pub(crate) struct Inner {
    pub(crate) store: Store,
    pub(crate) bus: EventBus,
    pub(crate) harness: Arc<dyn Harness>,
    pub(crate) agents: AgentService,
    pub(crate) paths: Paths,
    /// `None`: the service's own background runner.
    pub(crate) polish: Mutex<Option<Arc<dyn PolishRunner>>>,
    /// Model for polish runs; `None` leaves the CLI's default.
    pub(crate) polish_model: Mutex<Option<String>>,
    pub(crate) locks: Mutex<HashMap<IntentId, Arc<AsyncMutex<()>>>>,
    /// Wakes the queue scheduler, when connected.
    pub(crate) scheduler: Option<Kicker>,
    pub(crate) tasks: TaskScope,
    /// Held while deciding whether to start intents and starting them (by
    /// `send` and by each scheduler pass). Taken before any reservation.
    pub(crate) starts: AsyncMutex<()>,
    /// Held by a review that confirms a depends-on item, from its cycle
    /// check (which reads other intents' edges) through its save, so two
    /// confirmations cannot each pass the check and close a cycle together.
    /// Taken after the intent's reservation.
    pub(crate) dependencies: AsyncMutex<()>,
    /// Held by a save of the agent defaults from its read of what is stored
    /// through its write, so two saves at once never lose one's settings.
    /// Taken with no other lock held.
    pub(crate) agent_defaults: AsyncMutex<()>,
    /// The model warnings this service gave (its polish passes').
    pub(crate) model_notes: ModelNotes,
    /// What every resolve asks first (a flow run's guard).
    pub(crate) resolve_guard: Mutex<Option<Arc<dyn flow_start::ResolveGuard>>>,
    /// What a flow step's intent's start asks (the flows' seam).
    pub(crate) flow_steps: Mutex<Option<Arc<dyn flow_step::FlowSteps>>>,
    /// The home folder of the OS user the daemon runs as, canonical
    /// ([`IntentService::set_user_home`]); `None`: not known.
    pub(crate) user_home: Mutex<Option<PathBuf>>,
    /// The artifacts kept here ([`IntentService::set_artifacts`]).
    pub(crate) artifacts: Mutex<Option<helmsmith_artifacts_service::ArtifactsService>>,
    /// The bounds of one start's copies.
    pub(crate) reference_limits: Mutex<references::ReferenceLimits>,
    /// Runs at the beginning of every start (see [`IntentService::set_start_hook`]).
    #[cfg(feature = "test-util")]
    pub(crate) start_hook: Mutex<Option<StartHook>>,
    /// Awaited by every start once its environment is resolved (see
    /// [`IntentService::set_after_env_hook`]).
    #[cfg(feature = "test-util")]
    pub(crate) after_env_hook: Mutex<Option<AfterEnvHook>>,
    /// Awaited by every start once its agent is made, before `Sent` is
    /// saved (see [`IntentService::set_after_agent_hook`]).
    #[cfg(feature = "test-util")]
    pub(crate) after_agent_hook: Mutex<Option<AfterEnvHook>>,
}

/// Configuration for [`IntentService::new`].
pub struct IntentServiceConfig {
    pub store: Store,
    pub bus: EventBus,
    pub harness: Arc<dyn Harness>,
    pub agents: AgentService,
    pub paths: Paths,
    pub kicker: Option<Kicker>,
    pub tasks: TaskScope,
}

/// A test hook run with the intent's id at the beginning of every start.
#[cfg(feature = "test-util")]
pub type StartHook = Arc<dyn Fn(IntentId) + Send + Sync>;

/// A test hook awaited with the intent's id by every start, between its
/// environment and its agent's making. It returns a future, so a test holds
/// a start there without blocking a thread.
#[cfg(feature = "test-util")]
pub type AfterEnvHook =
    Arc<dyn Fn(IntentId) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

/// What the queue would do with an intent queued last now
/// ([`IntentService::would_start_now`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartCheck {
    /// It would start now.
    Now,
    /// It would wait. `folder`: only its plain folder is busy, so it holds
    /// no other intent; false when older queued intents or a hold come
    /// first, so every start waits alike.
    Waits { folder: bool },
}

/// What [`IntentService::startable`] decides.
#[derive(Debug)]
pub(crate) struct Startable {
    /// The queued intents that may start now, oldest first.
    pub now: Vec<IntentId>,
    /// Of the intents that would start now if no limit were set, how many
    /// may not.
    pub waiting: usize,
    /// How many queued intents a timed program hold keeps waiting (the
    /// daemon does not exit idle while any do).
    pub program_waiting: usize,
}

#[derive(Clone)]
pub struct IntentService {
    inner: Arc<Inner>,
}

impl IntentService {
    pub fn new(cfg: IntentServiceConfig) -> Self {
        IntentService {
            inner: Arc::new(Inner {
                store: cfg.store,
                bus: cfg.bus,
                harness: cfg.harness,
                agents: cfg.agents,
                paths: cfg.paths,
                polish: Mutex::new(None),
                polish_model: Mutex::new(None),
                locks: Mutex::new(HashMap::new()),
                scheduler: cfg.kicker,
                tasks: cfg.tasks,
                starts: AsyncMutex::new(()),
                dependencies: AsyncMutex::new(()),
                agent_defaults: AsyncMutex::new(()),
                model_notes: ModelNotes::default(),
                resolve_guard: Mutex::new(None),
                flow_steps: Mutex::new(None),
                user_home: Mutex::new(None),
                artifacts: Mutex::new(None),
                reference_limits: Mutex::new(references::ReferenceLimits::default()),
                #[cfg(feature = "test-util")]
                start_hook: Mutex::new(None),
                #[cfg(feature = "test-util")]
                after_env_hook: Mutex::new(None),
                #[cfg(feature = "test-util")]
                after_agent_hook: Mutex::new(None),
            }),
        }
    }

    pub(crate) async fn detached<T, F>(&self, op: F) -> Result<T, IntentError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, IntentError>> + Send + 'static,
    {
        self.inner
            .tasks
            .run_detached(op)
            .await
            .map_err(|e| match e {
                DetachedError::Service(e) => e,
                DetachedError::Panicked | DetachedError::Cancelled => IntentError::Panicked,
            })
    }

    /// Test hook: `hook` runs at the beginning of every start, before the
    /// agent is made (tests use it to make a start panic). `None` removes it.
    #[cfg(feature = "test-util")]
    pub fn set_start_hook(&self, hook: Option<StartHook>) {
        *self
            .inner
            .start_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    #[cfg(feature = "test-util")]
    pub(crate) fn run_start_hook(&self, id: IntentId) {
        let hook = self
            .inner
            .start_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(hook) = hook {
            hook(id);
        }
    }

    /// Test hook: `hook` is awaited by every start between its agent's
    /// environment and its agent's making, holding the start there (with
    /// its program's start gate) until the future it returns ends. `None`
    /// removes it. Not [`Self::set_start_hook`], which runs before the
    /// start does anything and cannot wait.
    #[cfg(feature = "test-util")]
    pub fn set_after_env_hook(&self, hook: Option<AfterEnvHook>) {
        *self
            .inner
            .after_env_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    #[cfg(feature = "test-util")]
    pub(crate) async fn run_after_env_hook(&self, id: IntentId) {
        let hook = self
            .inner
            .after_env_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(hook) = hook {
            hook(id).await;
        }
    }

    /// Test hook: `hook` is awaited by every start after its agent is made
    /// and its first message sent, and before the intent is saved `Sent`, as
    /// [`Self::set_after_env_hook`]'s hook is awaited after the environment.
    /// `None` removes it.
    #[cfg(feature = "test-util")]
    pub fn set_after_agent_hook(&self, hook: Option<AfterEnvHook>) {
        *self
            .inner
            .after_agent_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    #[cfg(feature = "test-util")]
    pub(crate) async fn run_after_agent_hook(&self, id: IntentId) {
        let hook = self
            .inner
            .after_agent_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(hook) = hook {
            hook(id).await;
        }
    }

    pub(crate) fn kick_scheduler(&self) {
        if let Some(kicker) = self.inner.scheduler.as_ref() {
            kicker.kick();
        }
    }

    /// The start lock (see the module docs).
    pub(crate) async fn lock_starts(&self) -> AsyncMutexGuard<'_, ()> {
        self.inner.starts.lock().await
    }

    /// The start lock, held by a test as a slow Send holds it.
    #[cfg(feature = "test-util")]
    pub async fn hold_starts_for_test(&self) -> AsyncMutexGuard<'_, ()> {
        self.lock_starts().await
    }

    /// Sets the model polish passes ask the harness for (shared by all
    /// clones of this service).
    pub fn with_polish_model(self, model: Option<String>) -> Self {
        *self
            .inner
            .polish_model
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = model;
        self
    }

    pub(crate) fn polish_model(&self) -> Option<String> {
        self.inner
            .polish_model
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replaces the polish runner (builder form of [`Self::set_polish_runner`]).
    pub fn with_polish_runner(self, runner: Arc<dyn PolishRunner>) -> Self {
        self.set_polish_runner(runner);
        self
    }

    /// Hands polish starts to `runner` instead of the service's own
    /// background runner (tests use this to observe or suppress passes).
    pub fn set_polish_runner(&self, runner: Arc<dyn PolishRunner>) {
        *self.inner.polish.lock().unwrap_or_else(|e| e.into_inner()) = Some(runner);
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn bus(&self) -> &EventBus {
        &self.inner.bus
    }

    pub fn harness(&self) -> &Arc<dyn Harness> {
        &self.inner.harness
    }

    pub fn agents(&self) -> &AgentService {
        &self.inner.agents
    }

    pub fn paths(&self) -> &Paths {
        &self.inner.paths
    }

    /// Waits for and takes the per-intent mutation lock.
    pub async fn reserve(&self, id: IntentId) -> Reservation {
        let lock = {
            let mut locks = self.inner.locks.lock().unwrap_or_else(|e| e.into_inner());
            // Drop entries nobody holds or waits on, so the map stays small.
            locks.retain(|k, l| *k == id || Arc::strong_count(l) > 1);
            locks.entry(id).or_default().clone()
        };
        Reservation {
            _guard: lock.lock_owned().await,
        }
    }

    /// Starts `pass` for an intent whose stored phase is `Polishing{pass}`.
    pub(crate) fn start_polish(&self, id: IntentId, pass: u8) {
        let runner = self
            .inner
            .polish
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match runner {
            Some(runner) => runner.start(id, pass),
            None => {
                self.inner.tasks.spawn(self.clone().polish_job(id, pass));
            }
        }
    }
}

pub mod brief;
mod error;
mod execution;
mod flow_start;
mod flow_step;
mod groups;
mod intent_polish;
mod lifecycle;
pub mod polish;
pub mod queue;
pub mod record_intent;
mod references;
mod routine_intent;

/// The intents' rows in the daemon's state database.
pub mod rows {
    pub mod intents;
    pub mod queue_groups;
}

/// The intents' routes.
pub mod routes {
    pub mod intents;
}

#[cfg(test)]
mod tests;

pub use error::IntentError;
#[cfg(any(test, feature = "test-util"))]
pub use execution::close_after_turn;
#[allow(unused_imports)]
pub(crate) use execution::StartFailure;
#[allow(unused_imports)]
use execution::{state_text, wrong_state_or_phase};
pub use flow_start::{FlowStart, GuardRefusal, ResolveGuard, UnitCopy, UnitMade};
pub use flow_step::{FlowSteps, NewStepIntent, StepBrief, StepRefusal};
#[allow(unused_imports)]
pub use lifecycle::*;
pub use references::{Resolved, REFERENCES_READ_TIME, REFERENCES_TOTAL_MAX, REFERENCE_FILE_MAX};
pub use routine_intent::{NewRoutineIntent, Withdrawn};
