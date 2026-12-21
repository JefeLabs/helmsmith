//! An agent program's state, and the one function every run asks for its
//! file.
//!
//! A program's state is derived from its agent provider's plugin and the one
//! held answer of a check of that plugin's commands
//! ([`PluginManager::checked_commands`]); [`ProgramService::runnable`] gives
//! a run the file the check found, or the reason it does not run. The
//! sentences a person reads are written here, once.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_plugin_host::{CommandState, OverrideTo};
use helmsmith_plugin_protocol::{CommandDecl, PlanWindows};
use helmsmith_protocol::agent::{
    AgentProgram, ContainerCode, ContainerRefusal, Effort, TurnMode, BUILD_NEEDS_CONTAINERS,
    IMAGE_BUILDING, REFUSES_FOR, USABLE_FOR,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::limits::RateLimitReading;
use helmsmith_protocol::program::{
    GitState, GitStatus, HoldReason, ProgramHold, ProgramState, ProgramStatus, ProgramsStatus,
};
use helmsmith_protocol::secrets::SignInRules;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use helmsmith_agent_agy::agy::{credential_by_names, AgyCredential, AgyFolders};
use helmsmith_agent_agy::agy_usage::{run_plan, PLAN_RUN_TIMEOUT};
use helmsmith_contracts::agent::{AgyKeyUse, PlanRunAnswer, ProgramBinding, ProgramRun};
use helmsmith_isolation_service::engine::check::{BUILT_IMAGE, NOT_RUNNING};
use helmsmith_isolation_service::engine::ContainerEngine;
use helmsmith_isolation_service::routes::container_image::ImageBuild;
use helmsmith_isolation_service::sandbox::SandboxService;
use helmsmith_kernel::events::{EventBus, WeakEventBus};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
pub use helmsmith_limits_service::plan_unread;
use helmsmith_limits_service::program_hold::{
    hold_sentence, Change, HoldRecord, HoldState, RunEnd,
};
use helmsmith_limits_service::rows::program_holds::ProgramHoldRows;
use helmsmith_limits_service::{LimitsMonitor, SystemClock, WallClock};
use helmsmith_plugins_service::{AgentProvider, CommandsChecked, PluginManager, NO_PROGRAM_LOOKUP};
use helmsmith_secrets_service::SecretsService;

/// A plan run's answer is used, for the same file and version, while it is
/// younger than this by the service's clock: one exactly this old is not, and
/// the next plan run runs again.
pub const PLAN_RUN_EVERY: Duration = Duration::from_secs(60);

/// `--claude-bin`, `--agy-bin`, `--codex-bin`: the flag that gives
/// `program`'s file.
pub fn flag_of(program: AgentProgram) -> &'static str {
    match program {
        AgentProgram::ClaudeCode => "--claude-bin",
        AgentProgram::Agy => "--agy-bin",
        AgentProgram::Codex => "--codex-bin",
    }
}

/// Whether this build has an adapter that runs `program`: Claude Code and
/// agy. agy runs only in a service given its folders
/// ([`ProgramService::with_agy`]).
pub fn can_run(program: AgentProgram) -> bool {
    matches!(program, AgentProgram::ClaudeCode | AgentProgram::Agy)
}

/// Whether a polish pass may run under `program`: one shown to keep its reads
/// inside the repository's folder.
/// agy needs a second thing shown before it is turned on here: that it exits
/// after its result. Its structured run is read to its end, so an agy that
/// prints its answer and never exits loses it at the pass's 300 s limit.
/// Exhaustive: a new program is decided here.
pub fn polishes(program: AgentProgram) -> bool {
    match program {
        AgentProgram::ClaudeCode => true,
        AgentProgram::Agy | AgentProgram::Codex => false,
    }
}

/// `PROGRAM is not yet shown to keep its reads inside the repository's folder,
/// so polish passes do not run under it. They run under this runtime's default
/// program: choose Claude Code in Settings, Agent defaults, to polish.`
pub fn not_shown_to_polish(program: AgentProgram) -> String {
    format!(
        "{} is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. They run under this runtime's default program: choose Claude Code in Settings, Agent defaults, to polish.",
        program.name()
    )
}

/// `PROGRAM did not say its version; Helmsmith runs it anyway.`: the one
/// place the sentence is written. The warning logs it; a program's status
/// gives it as its `message`.
pub fn unknown_version_sentence(program: AgentProgram) -> String {
    format!(
        "{} did not say its version; Helmsmith runs it anyway.",
        program.name()
    )
}

/// Why a program does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    TurnedOff {
        program: AgentProgram,
        plugin_id: String,
    },
    Unsupported {
        program: AgentProgram,
    },
    Missing {
        program: AgentProgram,
        why: MissingWhy,
    },
    TooOld {
        program: AgentProgram,
        found: semver::Version,
        minimum: semver::Version,
    },
    /// agy's plan run showed it refusing `--gemini_dir` (state `unsupported`).
    RefusesOwnFolder {
        program: AgentProgram,
    },
}

/// How a program is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingWhy {
    /// Looked up by `command` and not found.
    NotFound {
        command: String,
        installable: bool,
        install_url: Option<String>,
    },
    /// A flag gave a file that does not run.
    FlagFile { flag: String, path: PathBuf },
    /// Never looked up: the program guard, and no flag.
    Guarded { flag: &'static str },
}

/// One plan run's answer and when it ended (the service's clock).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRun {
    pub answer: PlanRunAnswer,
    pub at: DateTime<Utc>,
}

impl Unusable {
    pub fn program(&self) -> AgentProgram {
        match self {
            Unusable::TurnedOff { program, .. }
            | Unusable::Unsupported { program }
            | Unusable::Missing { program, .. }
            | Unusable::TooOld { program, .. }
            | Unusable::RefusesOwnFolder { program } => *program,
        }
    }

    /// The sentence for a turn, a message.
    pub fn for_message(&self) -> String {
        let name = self.program().name();
        match self {
            Unusable::TurnedOff { plugin_id, .. } => format!(
                "{name} is turned off on this runtime (its plugin, {plugin_id}, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again."
            ),
            Unusable::Unsupported { .. } => format!("This daemon cannot run {name} yet."),
            Unusable::Missing { why, .. } => match why {
                MissingWhy::NotFound {
                    command,
                    installable: true,
                    ..
                } => format!(
                    "{name} is not installed on this runtime: no {command} where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there."
                ),
                MissingWhy::NotFound {
                    command,
                    install_url,
                    ..
                } => {
                    let by_hand = match install_url {
                        Some(url) => format!("Install it there by hand ({url})"),
                        None => "Install it there by hand".to_owned(),
                    };
                    format!(
                        "{name} is not installed on this runtime: no {command} where the daemon looks for it. {by_hand}, then Check again in Settings, Agent defaults."
                    )
                }
                MissingWhy::FlagFile { flag, path } => format!(
                    "{name} is not installed on this runtime: nothing can run at {}, which the daemon was given with {flag}. Install it there, then Check again in Settings, Agent defaults.",
                    path.display()
                ),
                MissingWhy::Guarded { flag } => format!(
                    "{name} does not run here: this daemon was started with {NO_PROGRAM_LOOKUP}=1 and no {flag} (the repository sets that variable for everything cargo runs). Start it with {NO_PROGRAM_LOOKUP}=0 to run {name}."
                ),
            },
            Unusable::TooOld { found, minimum, .. } => format!(
                "{name} {found} is older than {minimum}, the oldest version Helmsmith works with. Update it on this runtime, then Check again in Settings, Agent defaults."
            ),
            Unusable::RefusesOwnFolder { .. } => format!(
                "This {name} does not take --gemini_dir, which Helmsmith needs to run {name} in a folder of its own rather than in yours. Use a version of {name} that takes it on this runtime, then Check again in Settings, Agent defaults."
            ),
        }
    }

    /// The sentence after `could not start the agent: `.
    pub fn for_start(&self) -> String {
        match self {
            Unusable::TurnedOff { program, plugin_id } => format!(
                "{} is turned off on this runtime (its plugin, {plugin_id}, is disabled). The intent starts once the plugin is turned on.",
                program.name()
            ),
            _ => self.for_message(),
        }
    }

    /// The sentence after `polish pass N could not start: `.
    pub fn for_polish(&self) -> String {
        match self {
            Unusable::TurnedOff { program, plugin_id } => format!(
                "{} is turned off on this runtime (its plugin, {plugin_id}, is disabled).",
                program.name()
            ),
            _ => self.for_message(),
        }
    }

    /// [`Self::for_message`]'s sentence for every state but `TurnedOff`,
    /// which has its own.
    pub fn for_new_agent(&self) -> String {
        match self {
            Unusable::TurnedOff { program, .. } => format!(
                "{} is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.",
                program.name()
            ),
            _ => self.for_message(),
        }
    }
}

/// What a held answer says of a program.
enum Derived {
    /// It runs: [`ProgramRun::version`] is `None` for `unknown_version`.
    Run(ProgramRun),
    Refused(Unusable),
    /// It is looked up and may run, and the answer has nothing for its
    /// command: a check must say.
    Unchecked,
}

/// Each agent program's state and file, from the honoured agent providers.
#[derive(Clone)]
pub struct ProgramService {
    plugins: PluginManager,
    providers: Arc<Vec<(AgentProgram, AgentProvider)>>,
    rules: Arc<SignInRules>,
    /// The programs whose unknown-version warning was logged.
    warned: Arc<Mutex<HashSet<AgentProgram>>>,
    /// What the last check of git found: `unchecked` until one ends.
    git: Arc<Mutex<GitStatus>>,
    /// The bus (weak, to avoid an Arc/broadcast cycle) and the status last
    /// published, `checked_at` set aside; none before [`ProgramService::start`].
    published: Arc<Mutex<Option<(WeakEventBus, ProgramsStatus)>>>,
    /// Each program's hold and probe claim.
    holds: Arc<Holds>,
    /// Where holds are kept; none until [`ProgramService::with_holds`].
    store: Option<Store>,
    /// The time holds are read at.
    clock: Arc<dyn WallClock>,
    /// The container engine; none until [`ProgramService::with_engine`], and
    /// then the status shows `unknown`.
    engine: Option<ContainerEngine>,
    /// The sandbox tools; none until [`ProgramService::with_sandboxes`], and
    /// then the status lists none.
    sandboxes: Option<SandboxService>,
    /// Where every agy run of this service records whether it runs on a key.
    agy_key_use: AgyKeyUse,
    /// The names' answer the service last published from (true: on a key;
    /// false, as before any answer: the login), behind the lock that lets one
    /// [`ProgramService::record_key_by_names`] at a time read and write it.
    key_names: Arc<tokio::sync::Mutex<bool>>,
    /// agy's folders in the daemon's home; none until
    /// [`ProgramService::with_agy`], and without them agy is `unsupported`.
    /// Shared by every clone, so [`ProgramService::set_agy_folders`] changes
    /// them for the runs that follow.
    agy: Option<Arc<Mutex<AgyFolders>>>,
    /// The plan runs: one at a time, and each program's last answer.
    plans: Arc<PlanRuns>,
    /// Where a new plan run's readings are recorded; none until
    /// [`ProgramService::with_plan_readings`], and then none is.
    limits: Option<LimitsMonitor>,
    /// The scope of the plan run a turn's end starts; none until
    /// [`ProgramService::with_plan_readings`], and then a turn's end starts none.
    tasks: Option<TaskScope>,
    /// The plan run's limit.
    plan_run_timeout: Duration,
    /// Where agy's key use is read from without a run: the secrets service
    /// and the daemon's variables as it started. None until
    /// [`ProgramService::with_agent_env_names`]; without it only agy's runs
    /// write the key note.
    agent_env_names: Option<Arc<AgentEnvNames>>,
}

/// What [`ProgramService::with_agent_env_names`] gave.
struct AgentEnvNames {
    /// Whose `[agent_env]` names are read.
    secrets: SecretsService,
    /// The daemon's variables as it started.
    inherited: Vec<(OsString, OsString)>,
}

/// A program's last plan run, with the file and version it ran.
type LastPlanRun = (PathBuf, Option<semver::Version>, PlanRun);

/// The plan runs of a service: one at a time, and each program's last.
#[derive(Default)]
struct PlanRuns {
    run: tokio::sync::Mutex<()>,
    last: Mutex<HashMap<AgentProgram, LastPlanRun>>,
}

impl PlanRuns {
    fn last(&self) -> MutexGuard<'_, HashMap<AgentProgram, LastPlanRun>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Which kept answers a plan run takes instead of checking or running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// [`ProgramService::plan_run`]'s: a commands' answer younger than
    /// [`USABLE_FOR`]; a plan run younger than [`PLAN_RUN_EVERY`], or
    /// pinned.
    YoungOrPinned,
    /// [`ProgramService::plan_run_kept`]'s: both at any age.
    AnyAge,
    /// [`ProgramService::plan_run_now`]'s: a commands' answer as
    /// `YoungOrPinned` takes one; a pinned plan run only.
    Pinned,
}

/// A probe claim's place in the program's slot: its own number, the agent
/// its start made, and whether the start went through.
#[derive(Debug, Clone, Copy)]
struct ClaimSlot {
    number: u64,
    agent: Option<AgentId>,
    committed: bool,
}

/// Every program's hold and probe claim, under one lock.
#[derive(Default)]
struct HoldBook {
    states: HashMap<AgentProgram, HoldState>,
    claims: HashMap<AgentProgram, ClaimSlot>,
}

impl HoldBook {
    /// A hold set or lifted from outside drops a start still in flight, but
    /// never a committed claim: that belongs to the run that probes and ends
    /// only with it, so no second probe can start meanwhile.
    fn drop_uncommitted_claim(&mut self, program: AgentProgram) {
        if self
            .claims
            .get(&program)
            .is_some_and(|slot| !slot.committed)
        {
            self.claims.remove(&program);
        }
    }

    /// A run of `program` ended as `end`: any ending that counts decides
    /// the probe and frees its claim; one that counts nothing frees it only
    /// for the run the claim is bound to.
    fn release_claim(&mut self, program: AgentProgram, end: RunEnd, agent: Option<AgentId>) {
        let Some(slot) = self.claims.get(&program) else {
            return;
        };
        let own = agent.is_some() && slot.agent == agent;
        if end != RunEnd::NotCounted || own {
            self.claims.remove(&program);
        }
    }
}

/// The holds' state, shared by the service's clones.
#[derive(Default)]
struct Holds {
    /// Serves the reads (`admit`, the status): never held across an await.
    book: Mutex<HoldBook>,
    /// Taken before any change of a hold and held across its store write, so
    /// two changes of one program never write their rows out of order.
    write: tokio::sync::Mutex<()>,
    /// Wakes the timer when a hold changes.
    wake: Notify,
    claim_numbers: AtomicU64,
    waiting: AtomicUsize,
}

impl Holds {
    fn book(&self) -> MutexGuard<'_, HoldBook> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a use of a program asks of its hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// A person's message to an agent.
    Message,
    /// A polish pass.
    Polish,
    /// The queue starting an intent.
    Start,
}

/// A use the hold lets through.
#[derive(Debug)]
pub enum Admit {
    Free,
    /// The one start a probing program lets through.
    Probe(ProbeClaim),
}

/// A use the hold does not let through.
#[derive(Debug, PartialEq, Eq)]
pub enum NotAdmitted {
    /// Held (not probing): the hold's sentence.
    Held {
        reason: HoldReason,
        sentence: String,
    },
    /// Probing, and a probe's start is in flight already (`Use::Start` only).
    ProbeBusy,
}

/// What the queue may start now. `blocked`: held, or probing with a start
/// claimed; `probing`: probing with none claimed (one intent may start);
/// `timed`: those of `blocked` held until a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldPrograms {
    pub blocked: HashSet<AgentProgram>,
    pub probing: HashSet<AgentProgram>,
    pub timed: HashSet<AgentProgram>,
}

/// A probe's claim: dropped, it is released; [`Self::bind`] ties it to the
/// agent the start made; [`Self::commit`] keeps it until that agent's run
/// ends (or any run's counted ending decides the probe).
pub struct ProbeClaim {
    holds: Arc<Holds>,
    program: AgentProgram,
    number: u64,
    kept: bool,
}

impl std::fmt::Debug for ProbeClaim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeClaim")
            .field("program", &self.program.name())
            .field("kept", &self.kept)
            .finish()
    }
}

impl ProbeClaim {
    /// Acts on the program's slot only while it still holds this claim's
    /// number: a run that ended first has cleared it.
    fn with_slot(&self, act: impl FnOnce(&mut ClaimSlot)) {
        if let Some(slot) = self
            .holds
            .book()
            .claims
            .get_mut(&self.program)
            .filter(|slot| slot.number == self.number)
        {
            act(slot);
        }
    }

    /// The agent the start made.
    pub fn bind(&mut self, agent: AgentId) {
        self.with_slot(|slot| slot.agent = Some(agent));
    }

    /// The start went through: the claim stays until the agent's run ends.
    pub fn commit(mut self) {
        self.with_slot(|slot| slot.committed = true);
        self.kept = true;
    }
}

impl Drop for ProbeClaim {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        let mut book = self.holds.book();
        if book
            .claims
            .get(&self.program)
            .is_some_and(|slot| slot.number == self.number)
        {
            book.claims.remove(&self.program);
        }
    }
}

/// Owns the background tasks spawned by [`ProgramService::start`].
pub struct ProgramServiceHandle {
    cancel: CancellationToken,
    follower: Option<JoinHandle<()>>,
    startup_check: Option<JoinHandle<()>>,
    timer: Option<JoinHandle<()>>,
}

impl ProgramServiceHandle {
    /// Cancels the background tasks and waits for them to exit cleanly.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        for task in [
            self.follower.take(),
            self.startup_check.take(),
            self.timer.take(),
        ]
        .into_iter()
        .flatten()
        {
            if let Err(e) = task.await {
                if e.is_panic() {
                    tracing::error!("program service background task panicked");
                }
            }
        }
    }
}

impl Drop for ProgramServiceHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.follower.take() {
            task.abort();
        }
        if let Some(task) = self.startup_check.take() {
            task.abort();
        }
        if let Some(task) = self.timer.take() {
            task.abort();
        }
    }
}

/// `status` with every `checked_at` set aside: what a change is judged on.
fn without_times(mut status: ProgramsStatus) -> ProgramsStatus {
    for program in &mut status.programs {
        program.checked_at = None;
    }
    status.git.checked_at = None;
    status
}

/// git's status before any check.
fn git_unchecked() -> GitStatus {
    GitStatus {
        state: GitState::Unchecked,
        path: None,
        version: None,
        message: None,
        checked_at: None,
    }
}

/// The longest the hold timer sleeps before it looks at the calendar again.
const MAX_TIMER_SLEEP: Duration = Duration::from_secs(60);

/// `git is not installed on this runtime: ...`: git's missing sentence.
const GIT_MISSING: &str = "git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.";

impl ProgramService {
    /// Its providers and rules from `plugins.agent_providers()`, once.
    pub fn new(plugins: PluginManager) -> ProgramService {
        let providers: Vec<(AgentProgram, AgentProvider)> = plugins
            .agent_providers()
            .into_iter()
            .filter_map(|provider| Some((provider.program()?, provider)))
            .collect();
        let rules = SignInRules::new(
            providers
                .iter()
                .filter_map(|(_, provider)| provider.sign_in())
                .collect(),
        )
        .expect("the manager honours no adapter or sign-in variable twice (agents::honour)");
        ProgramService {
            plugins,
            providers: Arc::new(providers),
            rules: Arc::new(rules),
            warned: Arc::default(),
            git: Arc::new(Mutex::new(git_unchecked())),
            published: Arc::default(),
            holds: Arc::default(),
            store: None,
            clock: Arc::new(SystemClock),
            engine: None,
            sandboxes: None,
            agy_key_use: AgyKeyUse::default(),
            key_names: Arc::default(),
            agy: None,
            plans: Arc::default(),
            limits: None,
            tasks: None,
            plan_run_timeout: PLAN_RUN_TIMEOUT,
            agent_env_names: None,
        }
    }

    /// This service, its status carrying `engine`'s and its check checking
    /// it. Called right after `new`, before `start` and before any clone.
    pub fn with_engine(mut self, engine: ContainerEngine) -> ProgramService {
        self.engine = Some(engine);
        self
    }

    /// This service, its status listing `sandboxes`' tools and its check
    /// checking the wanted ones. Called right after `new`, before `start` and
    /// before any clone.
    #[must_use]
    pub fn with_sandboxes(mut self, sandboxes: SandboxService) -> ProgramService {
        self.sandboxes = Some(sandboxes);
        self
    }

    /// The sandbox service [`ProgramService::with_sandboxes`] attached, if any.
    pub fn sandboxes(&self) -> Option<&SandboxService> {
        self.sandboxes.as_ref()
    }

    /// agy's folders: without them agy is `unsupported`. Called right after
    /// `new`, before `start` and before any clone.
    #[must_use]
    pub fn with_agy(mut self, folders: AgyFolders) -> ProgramService {
        self.agy = Some(Arc::new(Mutex::new(folders)));
        self
    }

    /// Gives agy `folders` from its next run on, for every clone of the
    /// service; nothing when it was given none ([`ProgramService::with_agy`]).
    /// A run under way keeps the folders it started with. agy's kept plan
    /// run is forgotten: it read the folders agy no longer runs in.
    pub fn set_agy_folders(&self, folders: AgyFolders) {
        if let Some(agy) = &self.agy {
            *agy.lock().unwrap_or_else(PoisonError::into_inner) = folders;
            self.plans.last().remove(&AgentProgram::Agy);
        }
    }

    /// Where agy's key use is read from without a run: the names of
    /// `[agent_env]` (through `secrets.overview()`) and `inherited`, the
    /// daemon's variables as it started, read once by the caller (each test
    /// gives a made-up list); the service never reads its own process's
    /// environment for it. Worked out at the start, at Check again and on
    /// `secrets_updated`. Called right after `new`, before `start` and before
    /// any clone.
    #[must_use]
    pub fn with_agent_env_names(
        mut self,
        secrets: SecretsService,
        inherited: Vec<(OsString, OsString)>,
    ) -> ProgramService {
        self.agent_env_names = Some(Arc::new(AgentEnvNames { secrets, inherited }));
        self
    }

    /// agy's key use from the names alone ([`Self::credential_by_names_now`],
    /// a key or not): the names of `[agent_env]` and the daemon's variables
    /// [`Self::with_agent_env_names`] gave, written to the service's key
    /// note. The answer publishes the limits and wakes the queue, as a hold
    /// may begin or end, when it differs from the names' answer last
    /// published (a turn's own write, which publishes nothing, cannot hide
    /// it) or from what the note held (a run wrote the other since); not
    /// known is the login, so the start's first answer on the login publishes
    /// nothing. One call at a time reads the names and writes the answer, so
    /// an answer read before a change never lands after the change's. Nothing
    /// without those names or agy's provider. Only the answer is logged,
    /// never a name or a value.
    async fn record_key_by_names(&self) {
        let mut published = self.key_names.lock().await;
        let Some(credential) = self.credential_by_names_now().await else {
            return;
        };
        let on = credential == AgyCredential::Key;
        tracing::debug!(on_key = on, "agy's key use read from its names");
        let note_moved = self.agy_key_use.record_for_holds(on);
        let names_moved = std::mem::replace(&mut *published, on) != on;
        if note_moved || names_moved {
            if let Some(limits) = &self.limits {
                limits.recheck_holds().await;
            }
        }
    }

    /// What agy's agents sign in with now, read from the names of
    /// `[agent_env]` and the daemon's own variables (`credential_by_names`):
    /// the reading the key note is written from, made afresh and written
    /// nowhere. `None` without those names (`with_agent_env_names`) or agy's
    /// provider.
    pub async fn agy_credential(&self) -> Option<AgyCredential> {
        self.credential_by_names_now().await
    }

    /// [`credential_by_names`] of the names of `[agent_env]` (through
    /// `secrets.overview()`), the daemon's variables
    /// [`Self::with_agent_env_names`] gave and agy's provider's fixed
    /// variables; none without those names or agy's provider. Nothing is
    /// resolved and nothing is written.
    async fn credential_by_names_now(&self) -> Option<AgyCredential> {
        let AgentEnvNames { secrets, inherited } = &**self.agent_env_names.as_ref()?;
        let provider = self.provider(AgentProgram::Agy)?;
        let named: Vec<String> = secrets
            .overview()
            .await
            .agent_env
            .into_iter()
            .map(|variable| variable.name)
            .collect();
        Some(credential_by_names(
            inherited,
            &named,
            &self.rules,
            &provider.fixed_env(),
        ))
    }

    /// agy's folders now ([`ProgramService::with_agy`],
    /// [`ProgramService::set_agy_folders`]), if any.
    pub fn agy_folders(&self) -> Option<AgyFolders> {
        self.agy
            .as_ref()
            .map(|agy| agy.lock().unwrap_or_else(PoisonError::into_inner).clone())
    }

    /// Where a new plan run's readings go, and the scope of the plan run a
    /// turn's end starts. Called right after `new`, before `start` and before
    /// any clone.
    #[must_use]
    pub fn with_plan_readings(mut self, limits: LimitsMonitor, tasks: TaskScope) -> ProgramService {
        self.limits = Some(limits);
        self.tasks = Some(tasks);
        self
    }

    /// The plan run's limit (`PLAN_RUN_TIMEOUT` unless set), for the tests.
    #[doc(hidden)]
    #[must_use]
    pub fn with_plan_run_timeout(mut self, limit: Duration) -> ProgramService {
        self.plan_run_timeout = limit;
        self
    }

    /// `program`'s plan run, made with the version check's environment (never
    /// an agent's: no Secrets, no key), so its answer is the stored login's:
    /// the last answer when younger than a minute and of the same file and
    /// version, or pinned (`Unknown { pinned: true }`) for that file and
    /// version; else a new run (one at a time). A pinned `Unknown` means
    /// "could not read", never "signed out". `None` when its provider has no
    /// plan run, when it does not derive `Run` (the own-folder refusal
    /// aside; a refusal its check finds is published), or without agy's
    /// folders. The run is agy's alone: its command line is agy's (its own
    /// folder and log), so another program's provider that declares a run of
    /// its own has none.
    pub async fn plan_run(&self, program: AgentProgram) -> Option<PlanRun> {
        self.plan_run_with(program, Kept::YoungOrPinned).await
    }

    /// A sign-in check nobody asked for: agy's file and version from the held
    /// answer of its commands' check, whatever its age (a check of them only
    /// when none is held), then the last plan run of that file and version,
    /// whatever its age, so the check adds no run of its own; with none kept
    /// (the daemon's start, or the first check after agy is found at another
    /// file or version, however it was found: an install through
    /// Helmsmith, or any other check of its commands, such as a message's,
    /// a new agy agent's, an intent's or an operation's start, or a read of
    /// the plugin list), a new run, as `plan_run` makes one. `None` as
    /// `plan_run`.
    pub async fn plan_run_kept(&self, program: AgentProgram) -> Option<PlanRun> {
        self.plan_run_with(program, Kept::AnyAge).await
    }

    /// A person's plan run of `program` (a person's check of its row in
    /// Sign-ins: Check now, Check all, the check after an assignment):
    /// as `plan_run`, but an answer kept because it is young is never used:
    /// it runs anew (one at a time: a run in progress ends first, and its
    /// answer is not used either). An answer kept because it may have cost a
    /// model turn (pinned) is taken, as every plan run takes it, until Check
    /// again, a new file or version, or a restart. Its answer is kept,
    /// recorded and noted as `plan_run`'s are. `None` as `plan_run`.
    pub async fn plan_run_now(&self, program: AgentProgram) -> Option<PlanRun> {
        self.plan_run_with(program, Kept::Pinned).await
    }

    /// [`Self::plan_run`]'s body, taking what `kept` says is kept: for
    /// `AnyAge`, the held answer of agy's commands whatever its age
    /// ([`Self::held_or_checked`]) and its last plan run of the same file
    /// and version whatever its age; for `Pinned`, a pinned plan run only
    /// (the commands' answer as for `YoungOrPinned`).
    async fn plan_run_with(&self, program: AgentProgram, kept: Kept) -> Option<PlanRun> {
        if program != AgentProgram::Agy {
            return None;
        }
        let provider = self.provider(program)?;
        if provider.plan_windows() != PlanWindows::OwnRun {
            return None;
        }
        let args = provider.plan_windows_args()?;
        let folders = self.agy_folders()?;
        // A program refused before any check never starts one.
        if let Derived::Refused(_) = self.derive_found(program, None) {
            return None;
        }
        let held = match kept {
            Kept::YoungOrPinned | Kept::Pinned => self
                .plugins
                .checked_commands(&provider.plugin_id, USABLE_FOR)
                .await
                .ok()?,
            Kept::AnyAge => self.held_or_checked(&provider.plugin_id).await?,
        };
        let Derived::Run(run) = self.derive_found(program, Some(&held)) else {
            // The check may have found a change (a program now missing or
            // too old) that every client is told of.
            self.publish_if_changed();
            return None;
        };
        let _one = self.plans.run.lock().await;
        if let Some(kept) = self.kept_plan_run(&run, kept) {
            return Some(kept);
        }
        let answer = run_plan(
            &run.file,
            args,
            &run.fixed_env,
            &folders,
            self.plan_run_timeout,
        )
        .await;
        let made = PlanRun {
            answer,
            at: self.clock.now(),
        };
        self.plans
            .last()
            .insert(program, (run.file, run.version, made.clone()));
        self.note_plan_run(program, &made.answer).await;
        if let PlanRunAnswer::Read(readings) = &made.answer {
            self.record_plan_readings(program, readings, made.at).await;
        }
        self.publish_if_changed();
        Some(made)
    }

    /// Sets `program`'s plan note ([`plan_unread`]) after a new run pinned as
    /// unknown, and clears it after any other: a refusal of its own folder
    /// says its own sentence in the programs status.
    async fn note_plan_run(&self, program: AgentProgram, answer: &PlanRunAnswer) {
        let Some(limits) = &self.limits else {
            return;
        };
        let pinned = matches!(answer, PlanRunAnswer::Unknown { pinned: true });
        limits
            .set_plan_note(program, pinned.then(|| plan_unread(program)))
            .await;
    }

    /// The last plan run of `run`'s program when it ran `run`'s file and
    /// version and, as `rule` says, is pinned or younger than
    /// [`PLAN_RUN_EVERY`] by the service's clock (one from a later time than
    /// now is not), is of any age, or is pinned.
    fn kept_plan_run(&self, run: &ProgramRun, rule: Kept) -> Option<PlanRun> {
        let now = self.clock.now();
        let last = self.plans.last();
        let (file, version, kept) = last.get(&run.program)?;
        let young = (now - kept.at)
            .to_std()
            .is_ok_and(|age| age < PLAN_RUN_EVERY);
        let pinned = matches!(kept.answer, PlanRunAnswer::Unknown { pinned: true });
        let taken = match rule {
            Kept::YoungOrPinned => pinned || young,
            Kept::AnyAge => true,
            Kept::Pinned => pinned,
        };
        (*file == run.file && *version == run.version && taken).then(|| kept.clone())
    }

    /// The held answer of plugin `id`'s commands' check, whatever its age;
    /// a check of them (younger than [`USABLE_FOR`]) only when none is held.
    async fn held_or_checked(&self, id: &str) -> Option<CommandsChecked> {
        if let Ok(Some(held)) = self.plugins.held_commands(id) {
            return Some(held);
        }
        self.plugins.checked_commands(id, USABLE_FOR).await.ok()
    }

    /// Records a plan run's readings, seen at `at`, through the limits
    /// monitor when this service has one; an error is logged by its kind.
    async fn record_plan_readings(
        &self,
        program: AgentProgram,
        readings: &[RateLimitReading],
        at: DateTime<Utc>,
    ) {
        let Some(limits) = &self.limits else {
            return;
        };
        if let Err(e) = limits.record_plan_readings(program, readings, at).await {
            let kind = match e {
                StoreError::Sqlx(_) => "database",
                StoreError::Io(_) => "file",
                _ => "other",
            };
            tracing::warn!(
                program = program.name(),
                kind,
                "a plan run's readings could not be recorded"
            );
        }
    }

    /// Each program's plan run ([`Self::plan_run`]), one after another; with
    /// `again` (Check again), each pinned answer is forgotten first, under
    /// the plan run's lock: a run in progress (a turn's) ends first, so a pin
    /// it leaves is forgotten too. A program with no plan run (removed,
    /// turned off or no longer found) loses its plan note here, at the start
    /// and at Check again, its only callers: until one of them, or a new run
    /// that is not pinned, the note stays.
    async fn plan_runs(&self, again: bool) {
        if again {
            let _one = self.plans.run.lock().await;
            self.plans.last().retain(|_, (_, _, run)| {
                !matches!(run.answer, PlanRunAnswer::Unknown { pinned: true })
            });
        }
        for program in AgentProgram::ALL {
            if self.plan_run(program).await.is_none() {
                if let Some(limits) = &self.limits {
                    limits.set_plan_note(program, None).await;
                }
            }
        }
    }

    /// After a turn of `program` ends, its plan run in the scope
    /// [`Self::with_plan_readings`] gave, which ends it with the scope. Never
    /// waited for; none without that scope or a plan run of its provider.
    fn plan_run_after_turn(&self, program: AgentProgram) {
        let Some(tasks) = &self.tasks else {
            return;
        };
        if !self
            .provider(program)
            .is_some_and(|provider| provider.plan_windows() == PlanWindows::OwnRun)
        {
            return;
        }
        let (scope, service) = (tasks.clone(), self.clone());
        tasks.spawn(async move {
            tokio::select! {
                () = scope.cancelled() => {}
                _ = service.plan_run(program) => {}
            }
        });
    }

    /// Whether this service can run `program`: [`can_run`], and for agy its
    /// folders.
    fn adapter_ready(&self, program: AgentProgram) -> bool {
        can_run(program) && (program != AgentProgram::Agy || self.agy.is_some())
    }

    /// The daemon's start: from now on publishes `programs_updated` on `bus`
    /// when the status changes, follows its providers' `plugin_updated` and,
    /// for agy's key use, `secrets_updated`, and checks once, in the
    /// background, each program this service can run, then reads agy's key
    /// use from the names and runs the plan runs. git is not checked here.
    /// Never waits.
    pub fn start(&self, bus: EventBus, cancel: CancellationToken) -> ProgramServiceHandle {
        // The baseline is derived before any check begins, so a daemon that
        // checks nothing changes nothing and publishes nothing.
        let mut live = bus
            .subscribe(None)
            .ok()
            .map(|subscription| subscription.live);
        *self
            .published
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((bus.downgrade(), without_times(self.current_status())));
        let follower = self.clone();
        let follower_cancel = cancel.child_token();
        let follower_task = tokio::spawn(async move {
            let Some(live) = live.as_mut() else { return };
            loop {
                tokio::select! {
                    () = follower_cancel.cancelled() => return,
                    msg = live.recv() => match msg {
                        Ok(Event {
                            kind: EventKind::PluginUpdated(plugin),
                            ..
                        }) => {
                            if follower
                                .providers
                                .iter()
                                .any(|(_, provider)| provider.plugin_id == plugin.id)
                            {
                                follower.publish_if_changed();
                            }
                        }
                        // The names of `[agent_env]` may have changed. The
                        // overview this reads publishes only a change it
                        // finds, so it does not wake this again.
                        Ok(Event {
                            kind: EventKind::SecretsUpdated {},
                            ..
                        }) => follower.record_key_by_names().await,
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => {
                            // A lost event may have been either.
                            follower.publish_if_changed();
                            follower.record_key_by_names().await;
                        }
                        Err(RecvError::Closed) => return,
                    }
                }
            }
        });
        let checker = self.clone();
        let check_cancel = cancel.child_token();
        let startup_task = tokio::spawn(async move {
            tokio::select! {
                () = check_cancel.cancelled() => {}
                () = async {
                    checker.check_programs(true, false).await;
                    checker.publish_if_changed();
                    checker.record_key_by_names().await;
                    checker.plan_runs(false).await;
                } => {}
            }
        });
        let timer = self.clone();
        let timer_cancel = cancel.child_token();
        let timer_task = tokio::spawn(async move { timer.run_timer(timer_cancel).await });
        ProgramServiceHandle {
            cancel,
            follower: Some(follower_task),
            startup_check: Some(startup_task),
            timer: Some(timer_task),
        }
    }

    /// Derives the status from the held answers and publishes
    /// `programs_updated` when it differs from the one last published, every
    /// `checked_at` set aside; in the caller's task, before it returns.
    /// Nothing before [`Self::start`].
    fn publish_if_changed(&self) {
        let mut published = self
            .published
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some((weak_bus, last)) = published.as_mut() else {
            return;
        };
        let Some(bus) = weak_bus.upgrade() else {
            return;
        };
        let now = without_times(self.current_status());
        if now != *last {
            *last = now;
            bus.publish(EventKind::ProgramsUpdated {});
        }
    }

    /// A run found no file at `file`, which `program`'s answer named: when
    /// the held answer still names that file, it is forgotten; then its
    /// commands are checked again (a new check after the forget; one that
    /// runs is joined only when nothing was held), and a change is published.
    /// A held answer that is newer and names another file, or none, was made
    /// by a check since: nothing more is asked of it.
    pub async fn found_nothing(&self, program: AgentProgram, file: &Path) {
        let Some(provider) = self.provider(program) else {
            return;
        };
        let id = provider.plugin_id.as_str();
        let name = provider.command().name.clone();
        if let Ok(Some(held)) = self.plugins.held_commands(id) {
            let names_the_file = held.states.iter().any(|(n, state)| {
                *n == name
                    && matches!(
                        state,
                        CommandState::Ready { path, .. } | CommandState::UnknownVersion { path }
                            if path == file
                    )
            });
            if !names_the_file {
                self.publish_if_changed();
                return;
            }
            let _ = self.plugins.forget_commands(id);
        }
        let _ = self.plugins.checked_commands(id, Duration::ZERO).await;
        self.publish_if_changed();
    }

    /// The sign-in rules of the honoured agent providers.
    pub fn rules(&self) -> Arc<SignInRules> {
        self.rules.clone()
    }

    /// The modes `program`'s turns can run in, from its agent provider's
    /// manifest, whatever the program's state; Agent alone when no provider
    /// of it is loaded.
    pub fn modes_of(&self, program: AgentProgram) -> Vec<TurnMode> {
        self.provider(program)
            .map_or_else(|| vec![TurnMode::Agent], AgentProvider::modes)
    }

    /// The thinking levels `program` takes, from its agent provider's
    /// manifest, whatever the program's state; none when no provider of it is
    /// loaded or its manifest names none.
    pub fn efforts_of(&self, program: AgentProgram) -> Vec<Effort> {
        self.provider(program)
            .map(AgentProvider::efforts)
            .unwrap_or_default()
    }

    fn provider(&self, program: AgentProgram) -> Option<&AgentProvider> {
        self.providers
            .iter()
            .find(|(p, _)| *p == program)
            .map(|(_, provider)| provider)
    }

    /// The model its provider gives when the runtime names none.
    pub fn default_model(&self, program: AgentProgram) -> Option<String> {
        self.provider(program)
            .and_then(AgentProvider::default_model)
            .map(str::to_owned)
    }

    /// The note every agy run of this service records its key's use in (a clone).
    pub fn agy_key_use(&self) -> AgyKeyUse {
        self.agy_key_use.clone()
    }

    /// The provider of `program` when its plugin's commands may be used: the
    /// first refusals of `derive` and of `binding`, in one place.
    fn usable_provider(&self, program: AgentProgram) -> Result<&AgentProvider, Unusable> {
        let Some(provider) = self.provider(program) else {
            return Err(Unusable::Unsupported { program });
        };
        let plugin_id = provider.plugin_id.as_str();
        let view = self.plugins.view();
        if !view.commands_usable(plugin_id) {
            return Err(if view.disabled(plugin_id) {
                Unusable::TurnedOff {
                    program,
                    plugin_id: plugin_id.to_owned(),
                }
            } else {
                Unusable::Unsupported { program }
            });
        }
        Ok(provider)
    }

    /// The state of `program` from `held`, the answer of a check of its
    /// plugin's commands (`None`: no check has ended): [`Self::derive_found`],
    /// and a `Run` of the file and version whose last plan run showed it
    /// refusing its own folder is refused for that. Runs nothing, checks
    /// nothing, logs nothing: the one place a held answer becomes a state.
    fn derive(&self, program: AgentProgram, held: Option<&CommandsChecked>) -> Derived {
        match self.derive_found(program, held) {
            Derived::Run(run) if self.refuses_own_folder(&run) => {
                Derived::Refused(Unusable::RefusesOwnFolder { program })
            }
            derived => derived,
        }
    }

    /// Whether the last plan run of `run`'s program ran `run`'s file and
    /// version and showed it refusing its own folder.
    fn refuses_own_folder(&self, run: &ProgramRun) -> bool {
        self.plans
            .last()
            .get(&run.program)
            .is_some_and(|(file, version, last)| {
                *file == run.file
                    && *version == run.version
                    && last.answer == PlanRunAnswer::RefusesOwnFolder
            })
    }

    /// The state of `program` from `held` as its check found it, whatever a
    /// plan run showed.
    fn derive_found(&self, program: AgentProgram, held: Option<&CommandsChecked>) -> Derived {
        let provider = match self.usable_provider(program) {
            Ok(provider) => provider,
            Err(unusable) => return Derived::Refused(unusable),
        };
        if !self.adapter_ready(program) {
            return Derived::Refused(Unusable::Unsupported { program });
        }
        let decl = provider.command();
        let finder = self.plugins.finder();
        let over = finder.overridden(&decl.name);
        if over.is_none() && !finder.looks_up(&decl.name) {
            return Derived::Refused(Unusable::Missing {
                program,
                why: MissingWhy::Guarded {
                    flag: flag_of(program),
                },
            });
        }
        let Some(state) = held.and_then(|held| {
            held.states
                .iter()
                .find(|(name, _)| *name == decl.name)
                .map(|(_, state)| state)
        }) else {
            return Derived::Unchecked;
        };
        let run = |file: &PathBuf, version| ProgramRun {
            program,
            file: file.clone(),
            version,
            fixed_env: provider.fixed_env(),
            default_model: provider.default_model().map(str::to_owned),
            rules: self.rules.clone(),
        };
        match state {
            CommandState::Ready { path, version } => Derived::Run(run(path, version.clone())),
            CommandState::UnknownVersion { path } => Derived::Run(run(path, None)),
            CommandState::TooOld { found } => match &decl.min_version {
                Some(minimum) => Derived::Refused(Unusable::TooOld {
                    program,
                    found: found.clone(),
                    minimum: minimum.clone(),
                }),
                // A too-old answer holds only when a minimum is set; with
                // none, nothing is known: a check must say.
                None => Derived::Unchecked,
            },
            CommandState::Missing { .. } => Derived::Refused(Unusable::Missing {
                program,
                why: match over.map(|o| (&o.flag, &o.to)) {
                    Some((flag, OverrideTo::Path(path))) => MissingWhy::FlagFile {
                        flag: flag.clone(),
                        path: path.clone(),
                    },
                    Some((_, OverrideTo::Name(name))) => MissingWhy::NotFound {
                        command: name.clone(),
                        installable: false,
                        install_url: decl.install_url.clone(),
                    },
                    None => MissingWhy::NotFound {
                        command: decl.name.clone(),
                        installable: decl
                            .install
                            .get("mise")
                            .is_some_and(|spec| CommandDecl::is_valid_spec(spec)),
                        install_url: decl.install_url.clone(),
                    },
                },
            }),
        }
    }

    /// What a container needs of `program`. Runs and checks nothing.
    ///
    /// # Errors
    /// `Unsupported` when no provider of `program` is loaded; `TurnedOff`
    /// when its plugin is disabled, else `Unsupported` when its commands may
    /// not be used (as `runnable` refuses). Never `Missing` or `TooOld`, and
    /// it does not ask whether an adapter exists: the container check does.
    pub fn binding(&self, program: AgentProgram) -> Result<ProgramBinding, Unusable> {
        let provider = self.usable_provider(program)?;
        Ok(ProgramBinding {
            program,
            fixed_env: provider.fixed_env(),
            default_model: provider.default_model().map(str::to_owned),
            rules: self.rules.clone(),
        })
    }

    /// The container engine [`ProgramService::with_engine`] attached, if any.
    pub fn engine(&self) -> Option<&ContainerEngine> {
        self.engine.as_ref()
    }

    /// The one function: what a run of `program` runs, or why it does not
    /// run.
    pub async fn runnable(&self, program: AgentProgram) -> Result<ProgramRun, Unusable> {
        // A program refused before any check never starts one.
        let derived = match self.derive(program, None) {
            Derived::Unchecked => {
                let derived = self.derive_checked(program).await;
                // A program installed by hand and found here is a change
                // every client is told of.
                self.publish_if_changed();
                derived
            }
            other => other,
        };
        match derived {
            Derived::Run(run) => {
                if run.version.is_none() {
                    self.warn_unknown_version(program);
                }
                Ok(run)
            }
            Derived::Refused(unusable) => Err(unusable),
            // Nothing is known of its command: this daemon cannot run it.
            Derived::Unchecked => Err(Unusable::Unsupported { program }),
        }
    }

    /// `runnable` for a sign-in check nobody asked for: from the held answer
    /// of `program`'s commands' check, whatever its age, so it runs no
    /// version check of its own; `runnable` itself only when none is held
    /// (the daemon's start, or after the program's plugin is installed,
    /// turned on or given settings) or the held answer does not name the
    /// program's command.
    ///
    /// # Errors
    /// What `runnable` refuses: under the guard, turned off or not ready
    /// before any answer is read; then what the held answer says.
    pub async fn runnable_held(&self, program: AgentProgram) -> Result<ProgramRun, Unusable> {
        let held = self.provider(program).and_then(|provider| {
            self.plugins
                .held_commands(&provider.plugin_id)
                .ok()
                .flatten()
        });
        let Some(held) = held else {
            return self.runnable(program).await;
        };
        match self.derive(program, Some(&held)) {
            Derived::Run(run) => Ok(run),
            Derived::Refused(unusable) => Err(unusable),
            Derived::Unchecked => self.runnable(program).await,
        }
    }

    /// [`Self::derive`] of the answer of a check; of what a refusal rests on,
    /// only an answer younger than [`REFUSES_FOR`]. The second read's `Err`
    /// is untested: it is reachable only in a synchronous gap between two
    /// reads.
    async fn derive_checked(&self, program: AgentProgram) -> Derived {
        let Some(provider) = self.provider(program) else {
            return self.derive(program, None);
        };
        let id = provider.plugin_id.as_str();
        let derived = match self.plugins.checked_commands(id, USABLE_FOR).await {
            Ok(held) => self.derive(program, Some(&held)),
            Err(_) => return self.derive(program, None),
        };
        if !matches!(
            derived,
            Derived::Refused(Unusable::TooOld { .. } | Unusable::Missing { .. })
        ) {
            return derived;
        }
        // A refusal is kept only on a fresh answer, so a program installed
        // by hand runs at the next message.
        match self.plugins.checked_commands(id, REFUSES_FOR).await {
            Ok(held) => self.derive(program, Some(&held)),
            Err(_) => self.derive(program, None),
        }
    }

    /// Every program, in [`AgentProgram::ALL`]'s order, and git, from the
    /// held answers: runs nothing; reads from the store whether the container
    /// engine is wanted.
    pub async fn status(&self) -> ProgramsStatus {
        if let Some(engine) = &self.engine {
            // Reads the store for whether the engine is wanted; runs nothing.
            engine.settle().await;
        }
        let status = self.current_status();
        self.publish_if_changed();
        status
    }

    /// Starts the build of Helmsmith's agent image as a task of `tasks` and
    /// answers at once with the status, the image `building`; the build's
    /// end is published as any change of the status is. `cwd` is the folder
    /// the engine runs in. The image built is always [`BUILT_IMAGE`], whatever
    /// image the isolation record names.
    ///
    /// # Errors
    ///
    /// `container_unavailable` when nothing wants the engine (it is run
    /// nowhere) or when it is not ready (with that state's sentence), and
    /// `image_building` while a build runs.
    pub async fn build_image(
        &self,
        tasks: &TaskScope,
        cwd: PathBuf,
    ) -> Result<ProgramsStatus, ContainerRefusal> {
        let Some(engine) = self.engine.clone() else {
            return Err(self.build_refused());
        };
        if !engine.settle().await {
            return Err(self.build_refused());
        }
        let Some(ticket) = engine.try_begin_build() else {
            return Err(ContainerRefusal::new(
                ContainerCode::ImageBuilding,
                IMAGE_BUILDING,
            ));
        };
        let ready = match engine
            .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
            .await
        {
            Ok(ready) => ready,
            Err(refused) => {
                drop(ticket);
                // The fresh check may have changed what is published.
                self.status().await;
                return Err(ContainerRefusal::new(
                    ContainerCode::Unavailable,
                    refused.sentence.unwrap_or_else(|| NOT_RUNNING.to_owned()),
                ));
            }
        };
        // The ticket is held: the status says `building`, and it is published
        // before the build runs.
        let answer = self.status().await;
        let (this, token) = (self.clone(), tasks.child_token());
        tasks.spawn(async move {
            engine.build_image(ticket, &ready, &cwd, token).await;
            this.status().await;
        });
        Ok(answer)
    }

    /// The refusal of a build nothing wants the engine for.
    fn build_refused(&self) -> ContainerRefusal {
        ContainerRefusal::new(ContainerCode::Unavailable, BUILD_NEEDS_CONTAINERS)
    }

    /// The status from the held answers: what [`Self::status`] and
    /// [`Self::publish_if_changed`] both derive.
    fn current_status(&self) -> ProgramsStatus {
        ProgramsStatus {
            programs: AgentProgram::ALL
                .into_iter()
                .map(|program| self.program_status(program))
                .collect(),
            git: self.git_status(),
            container_engine: self
                .engine
                .as_ref()
                .map(ContainerEngine::status)
                .unwrap_or_default(),
            sandboxes: self
                .sandboxes
                .as_ref()
                .map(SandboxService::status)
                .unwrap_or_default(),
        }
    }

    /// Checks every program whose plugin may run and that is looked up (each
    /// joining a check of its plugin that runs), and git, at once; then reads
    /// agy's key use from the names, runs the plan runs, and answers
    /// [`Self::status`].
    pub async fn check(&self) -> ProgramsStatus {
        let engine = async {
            if let Some(engine) = &self.engine {
                engine.check().await;
            }
        };
        let sandboxes = async {
            if let Some(sandboxes) = &self.sandboxes {
                sandboxes.check().await;
            }
        };
        futures::future::join3(self.check_programs(false, true), engine, sandboxes).await;
        self.record_key_by_names().await;
        self.plan_runs(true).await;
        let status = self.current_status();
        self.publish_if_changed();
        status
    }

    /// The one check behind [`Self::check`]: each program whose plugin may
    /// run and that is looked up, only those this service can run
    /// (`adapter_ready`) when `only_runnable`; git too when `with_git`. All
    /// at once, in the caller's task (never spawned), so a caller's
    /// task-local git, the tests' hook, reaches git's check.
    async fn check_programs(&self, only_runnable: bool, with_git: bool) {
        let view = self.plugins.view();
        let finder = self.plugins.finder();
        let checks = self
            .providers
            .iter()
            .filter(|(program, provider)| {
                (!only_runnable || self.adapter_ready(*program))
                    && view.commands_usable(&provider.plugin_id)
                    && {
                        let name = &provider.command().name;
                        finder.overridden(name).is_some() || finder.looks_up(name)
                    }
            })
            .map(|(_, provider)| async move {
                // A plugin turned off since the filter ends in an error: it
                // has nothing to check.
                let _ = self
                    .plugins
                    .checked_commands(&provider.plugin_id, Duration::ZERO)
                    .await;
            });
        let git = async {
            if with_git {
                self.check_git().await;
            }
        };
        futures::future::join(futures::future::join_all(checks), git).await;
    }

    /// Runs git as the daemon runs it, through the plugin host's check, and
    /// keeps what it found.
    async fn check_git(&self) {
        let found = match helmsmith_kernel::git::program_file() {
            None => None,
            Some(file) => helmsmith_plugin_host::version_of_file(&file)
                .await
                .map(|version| (file, version)),
        };
        let status = match found {
            None => GitStatus {
                state: GitState::Missing,
                path: None,
                version: None,
                message: Some(GIT_MISSING.to_owned()),
                checked_at: Some(Utc::now()),
            },
            Some((file, version)) => GitStatus {
                state: GitState::Ok,
                path: Some(file.display().to_string()),
                version: version.map(|v| v.to_string()),
                message: None,
                checked_at: Some(Utc::now()),
            },
        };
        *self
            .git
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = status;
    }

    fn git_status(&self) -> GitStatus {
        self.git
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// One program's status from its held answer, through [`Self::derive`]:
    /// the one derivation a run asks too.
    fn program_status(&self, program: AgentProgram) -> ProgramStatus {
        let provider = self.provider(program);
        let held = provider.and_then(|p| self.plugins.held_commands(&p.plugin_id).ok().flatten());
        let decl = provider.map(AgentProvider::command);
        let state_of_command = |held: &CommandsChecked| {
            let name = decl.as_ref().map(|d| d.name.as_str())?;
            held.states
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, state)| state.clone())
        };
        // The rule its provider declares, as `Self::new` builds the rules from.
        let sign_in = provider.and_then(AgentProvider::sign_in);
        let mut status = ProgramStatus {
            program,
            plugin_id: provider.map(|p| p.plugin_id.clone()),
            name: program.name().to_owned(),
            command: decl.as_ref().map(|d| d.name.clone()),
            state: ProgramState::Unchecked,
            path: None,
            version: None,
            minimum: decl
                .as_ref()
                .and_then(|d| d.min_version.as_ref())
                .map(|v| v.to_string()),
            installable: false,
            install_url: decl.as_ref().and_then(|d| d.install_url.clone()),
            message: None,
            checked_at: held.as_ref().map(|h| h.checked_at),
            hold: None,
            modes: self.modes_of(program),
            models: provider.map(AgentProvider::models).unwrap_or_default(),
            efforts: self.efforts_of(program),
            sign_in_variables: sign_in
                .as_ref()
                .map(|rule| rule.variables.clone())
                .unwrap_or_default(),
            sign_in_folder: sign_in.and_then(|rule| rule.folder),
        };
        if let Some(decl) = &decl {
            let finder = self.plugins.finder();
            status.installable = decl
                .install
                .get("mise")
                .is_some_and(|spec| CommandDecl::is_valid_spec(spec))
                && finder.overridden(&decl.name).is_none()
                && finder.looks_up(&decl.name);
        }
        match self.derive(program, held.as_ref()) {
            Derived::Run(run) => {
                status.path = Some(run.file.display().to_string());
                status.state = match run.version {
                    Some(version) => {
                        status.version = Some(version.to_string());
                        ProgramState::Ok
                    }
                    None => {
                        status.message = Some(unknown_version_sentence(program));
                        ProgramState::UnknownVersion
                    }
                };
            }
            Derived::Unchecked => {}
            Derived::Refused(unusable) => {
                status.message = Some(unusable.for_message());
                match &unusable {
                    Unusable::TurnedOff { .. } => status.state = ProgramState::TurnedOff,
                    Unusable::Unsupported { .. } => {
                        status.state = ProgramState::Unsupported;
                        // Under the guard nothing of it was looked up: no
                        // check time, as for a program that is guarded.
                        if let Some(decl) = &decl {
                            let finder = self.plugins.finder();
                            if finder.overridden(&decl.name).is_none()
                                && !finder.looks_up(&decl.name)
                            {
                                status.checked_at = None;
                            }
                        }
                        // Not run by this build, still shown as found.
                        show_found(&mut status, held.as_ref().and_then(state_of_command));
                    }
                    Unusable::RefusesOwnFolder { .. } => {
                        status.state = ProgramState::Unsupported;
                        show_found(&mut status, held.as_ref().and_then(state_of_command));
                    }
                    Unusable::Missing { why, .. } => {
                        status.state = ProgramState::Missing;
                        if matches!(why, MissingWhy::Guarded { .. }) {
                            status.checked_at = None;
                        }
                    }
                    Unusable::TooOld { found, .. } => {
                        status.state = ProgramState::TooOld;
                        status.version = Some(found.to_string());
                    }
                }
            }
        }
        with_hold(&mut status, self.state_of(program).as_ref());
        status
    }

    /// Logs the unknown-version sentence at `warn` the first time in this
    /// daemon's run for `program`: its name and its plugin, no path.
    fn warn_unknown_version(&self, program: AgentProgram) {
        let first = self
            .warned
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(program);
        if first {
            let plugin = self
                .provider(program)
                .map(|provider| provider.plugin_id.as_str())
                .unwrap_or_default();
            tracing::warn!(program = program.name(), plugin = %plugin, "{}", unknown_version_sentence(program));
        }
    }
}

/// Puts in `status` the file and version a check found (`found`, the held
/// state of its command): a program that does not run is still shown as found.
fn show_found(status: &mut ProgramStatus, found: Option<CommandState>) {
    match found {
        Some(CommandState::Ready { path, version }) => {
            status.path = Some(path.display().to_string());
            status.version = version.map(|v| v.to_string());
        }
        Some(CommandState::UnknownVersion { path }) => {
            status.path = Some(path.display().to_string());
        }
        _ => {}
    }
}

/// Fills `status.hold` from `hold` and, while the hold stands on a sign-in's
/// reason and nothing worse is wrong with the program, reads it `signed_out`
/// with the hold's sentence as its message.
fn with_hold(status: &mut ProgramStatus, hold: Option<&HoldState>) {
    let Some(record) = hold.and_then(HoldState::hold) else {
        return;
    };
    status.hold = Some(ProgramHold {
        reason: record.reason,
        since: record.since,
        until: record.until,
        probing: record.probing,
    });
    let runs = matches!(
        status.state,
        ProgramState::Ok | ProgramState::UnknownVersion
    );
    if !record.probing && record.reason.is_sign_in() && runs {
        status.state = ProgramState::SignedOut;
        status.message = Some(hold_sentence(status.program, record.reason, record.owned()));
    }
}

/// A program's hold: set by a run's end, kept in the store, asked about by
/// whatever starts a run.
impl ProgramService {
    /// Keeps holds in `store` and reads time from `clock`; loads the stored
    /// rows (a timed hold whose end has passed loads probing). Without it
    /// holds live in memory only. Called right after `new`, before `start`
    /// and before any clone.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the stored holds cannot be read.
    pub async fn with_holds(
        mut self,
        store: Store,
        clock: Arc<dyn WallClock>,
    ) -> Result<ProgramService, StoreError> {
        let now = clock.now();
        let states = store
            .program_holds()
            .await?
            .into_iter()
            .map(|(program, record)| (program, HoldState::load(Some(record), now)))
            .collect();
        *self.holds.book() = HoldBook {
            states,
            claims: HashMap::new(),
        };
        self.store = Some(store);
        self.clock = clock;
        Ok(self)
    }

    /// `program`'s hold and its count, as they are now.
    fn state_of(&self, program: AgentProgram) -> Option<HoldState> {
        self.holds.book().states.get(&program).cloned()
    }

    /// Puts `state` in place and wakes the timer.
    fn put(&self, program: AgentProgram, state: HoldState) {
        self.holds.book().states.insert(program, state);
        self.holds.wake.notify_one();
    }

    /// Keeps `state`'s hold as `program`'s row; no hold removes the row. A
    /// hold whose reason this build does not know is never written: the row
    /// keeps the newer daemon's word and times (a lift still removes it, and
    /// a known reason replaces it).
    async fn save(&self, program: AgentProgram, state: &HoldState) -> Result<(), StoreError> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        match state.hold() {
            Some(record) if record.reason == HoldReason::Unrecognised => Ok(()),
            Some(record) => store.save_program_hold(program, record).await,
            None => store.delete_program_hold(program).await,
        }
    }

    /// [`Self::save`] for a change already in place: a failed write is
    /// logged and the hold stands in memory.
    async fn save_or_warn(&self, program: AgentProgram, state: &HoldState) {
        if let Err(e) = self.save(program, state).await {
            tracing::warn!(program = program.name(), error = %e, "a program's hold could not be kept");
        }
    }

    /// From outside (the sign-in service): replaces any hold of `program`
    /// with this one, at the first back-off and not probing. `under` is kept
    /// with the row and never put on the wire. Nothing changes, and nothing
    /// is published, when the program already has exactly this hold.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written; the hold is
    /// not changed then.
    pub async fn set_hold(
        &self,
        program: AgentProgram,
        reason: HoldReason,
        until: Option<chrono::DateTime<Utc>>,
        under: Option<String>,
    ) -> Result<(), StoreError> {
        let _write = self.holds.write.lock().await;
        self.set_locked(program, reason, until, under).await?;
        Ok(())
    }

    /// `program`'s hold as the store keeps it, `under` included.
    pub fn hold_record(&self, program: AgentProgram) -> Option<HoldRecord> {
        self.state_of(program)?.hold().cloned()
    }

    /// [`Self::set_hold`] only when `matches` says yes to the record in
    /// place (`None` when there is no hold), decided under the same write
    /// lock, so a hold another setter put in between is never replaced from
    /// a stale read. False when it does not match or nothing changed.
    /// `matches` runs under `holds.write`, which is not re-entrant: it must
    /// not call the `ProgramService`.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written; nothing is
    /// set then.
    pub async fn set_hold_if(
        &self,
        program: AgentProgram,
        matches: impl FnOnce(Option<&HoldRecord>) -> bool,
        reason: HoldReason,
        until: Option<chrono::DateTime<Utc>>,
        under: Option<String>,
    ) -> Result<bool, StoreError> {
        let _write = self.holds.write.lock().await;
        let state = self.state_of(program);
        if !matches(state.as_ref().and_then(HoldState::hold)) {
            return Ok(false);
        }
        self.set_locked(program, reason, until, under).await
    }

    /// Sets the hold with the write lock taken; whether it changed.
    async fn set_locked(
        &self,
        program: AgentProgram,
        reason: HoldReason,
        until: Option<chrono::DateTime<Utc>>,
        under: Option<String>,
    ) -> Result<bool, StoreError> {
        let mut state = self.state_of(program).unwrap_or_default();
        if !state.set(reason, until, under, self.clock.now()) {
            return Ok(false);
        }
        self.save(program, &state).await?;
        self.put(program, state);
        self.holds.book().drop_uncommitted_claim(program);
        tracing::warn!(
            program = program.name(),
            reason = reason.word(),
            "a program is held"
        );
        self.publish_if_changed();
        Ok(true)
    }

    /// Ends `program`'s hold; nothing is published when there is none.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be removed; the hold
    /// stands then.
    pub async fn lift_hold(&self, program: AgentProgram) -> Result<(), StoreError> {
        let _write = self.holds.write.lock().await;
        self.lift_locked(program).await?;
        Ok(())
    }

    /// Ends `program`'s hold only when `matches` says yes to the record in
    /// place, decided under the write lock. False when there is no hold or it
    /// does not match. Publishes `programs_updated` once when it lifts; a
    /// committed probe claim stays (decision 144). `matches` runs under
    /// `holds.write`, which is not re-entrant: it must not call the
    /// `ProgramService`.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be removed; the hold
    /// stands then.
    pub async fn lift_hold_if(
        &self,
        program: AgentProgram,
        matches: impl FnOnce(&HoldRecord) -> bool,
    ) -> Result<bool, StoreError> {
        let _write = self.holds.write.lock().await;
        let held = self.state_of(program);
        if !held.as_ref().and_then(HoldState::hold).is_some_and(matches) {
            return Ok(false);
        }
        self.lift_locked(program).await
    }

    /// Lifts the hold with the write lock taken; whether there was one.
    async fn lift_locked(&self, program: AgentProgram) -> Result<bool, StoreError> {
        let Some(mut state) = self.state_of(program) else {
            return Ok(false);
        };
        if !state.lift() {
            return Ok(false);
        }
        self.save(program, &state).await?;
        self.put(program, state);
        self.holds.book().drop_uncommitted_claim(program);
        tracing::info!(program = program.name(), "a program is no longer held");
        self.publish_if_changed();
        Ok(true)
    }

    /// The status after ending `program`'s hold and starting its probe; the
    /// same status when it is not held or its reason is not lifted by Try
    /// again.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the probing row cannot be written; the
    /// hold stands then.
    pub async fn try_again(&self, program: AgentProgram) -> Result<ProgramsStatus, StoreError> {
        let _write = self.holds.write.lock().await;
        if let Some(mut state) = self.state_of(program) {
            if state.try_again(self.clock.now()) {
                self.save(program, &state).await?;
                self.put(program, state);
            }
        }
        Ok(self.status().await)
    }

    /// How a run of `program` ended; `end` is read by `HoldState::run_ended`
    /// at the clock's now. `agent` is the run's agent (`None` for a polish
    /// pass): a `NotCounted` ending releases a committed probe claim only
    /// when the claim is bound to that agent. Never fails a run.
    pub async fn record_run(&self, program: AgentProgram, end: RunEnd, agent: Option<AgentId>) {
        // Before the hold's work, whose end most runs never reach.
        self.plan_run_after_turn(program);
        let _write = self.holds.write.lock().await;
        let now = self.clock.now();
        let (change, state) = {
            let mut book = self.holds.book();
            let state = book.states.entry(program).or_default();
            let change = state.run_ended(end, now);
            let state = state.clone();
            book.release_claim(program, end, agent);
            (change, state)
        };
        match (change, state.hold()) {
            (Change::Held, Some(hold)) => tracing::warn!(
                program = program.name(),
                reason = hold.reason.word(),
                "a program is held"
            ),
            (Change::Lifted, _) => {
                tracing::info!(program = program.name(), "a program is no longer held");
            }
            _ => return,
        }
        self.save_or_warn(program, &state).await;
        self.holds.wake.notify_one();
        self.publish_if_changed();
    }

    /// The programs the queue may not start an intent of, and the one it may
    /// start one of.
    pub fn held_programs(&self) -> HeldPrograms {
        let book = self.holds.book();
        let mut held = HeldPrograms::default();
        for (program, state) in &book.states {
            let Some(hold) = state.hold() else { continue };
            if hold.probing && !book.claims.contains_key(program) {
                held.probing.insert(*program);
                continue;
            }
            held.blocked.insert(*program);
            if !hold.probing && hold.until.is_some() {
                held.timed.insert(*program);
            }
        }
        held
    }

    /// Whether `program` may be used as `use_` now. Held (not probing): no,
    /// with the hold's sentence. Probing: a message and a polish pass pass
    /// (each is a probe too); a start passes once, claiming the probe.
    ///
    /// # Errors
    ///
    /// Returns [`NotAdmitted`] while the program is held, or while its probe's
    /// start is in flight.
    pub fn admit(&self, program: AgentProgram, use_: Use) -> Result<Admit, NotAdmitted> {
        let mut book = self.holds.book();
        let Some(hold) = book.states.get(&program).and_then(HoldState::hold) else {
            return Ok(Admit::Free);
        };
        if !hold.probing {
            return Err(NotAdmitted::Held {
                reason: hold.reason,
                sentence: hold_sentence(program, hold.reason, hold.owned()),
            });
        }
        if use_ != Use::Start {
            return Ok(Admit::Free);
        }
        if book.claims.contains_key(&program) {
            return Err(NotAdmitted::ProbeBusy);
        }
        let number = self.holds.claim_numbers.fetch_add(1, Ordering::Relaxed);
        book.claims.insert(
            program,
            ClaimSlot {
                number,
                agent: None,
                committed: false,
            },
        );
        Ok(Admit::Probe(ProbeClaim {
            holds: self.holds.clone(),
            program,
            number,
            kept: false,
        }))
    }

    /// Turns every hold whose end has passed into a probing one (the timer
    /// calls it).
    pub async fn expire_due(&self) {
        let _write = self.holds.write.lock().await;
        let now = self.clock.now();
        let due: Vec<(AgentProgram, HoldState)> = self
            .holds
            .book()
            .states
            .iter_mut()
            .filter_map(|(program, state)| state.expire(now).then(|| (*program, state.clone())))
            .collect();
        if due.is_empty() {
            return;
        }
        for (program, state) in &due {
            self.save_or_warn(*program, state).await;
        }
        self.holds.wake.notify_one();
        self.publish_if_changed();
    }

    /// Queued intents a timed hold keeps waiting, as the scheduler last
    /// reported.
    pub fn waiting(&self) -> usize {
        self.holds.waiting.load(Ordering::Acquire)
    }

    /// The scheduler's report of the queued intents a timed hold keeps
    /// waiting.
    pub fn set_waiting(&self, intents: usize) {
        self.holds.waiting.store(intents, Ordering::Release);
    }

    /// The earliest end of a hold that is not probing.
    fn next_wake(&self) -> Option<chrono::DateTime<Utc>> {
        self.holds
            .book()
            .states
            .values()
            .filter_map(HoldState::next_wake)
            .min()
    }

    /// The timer: sleeps toward the earliest end of a hold, then calls
    /// [`Self::expire_due`]; a change of a hold wakes it to look again. It
    /// never sleeps more than [`MAX_TIMER_SLEEP`] at a time: the sleep runs on
    /// a monotonic clock that stops while the computer sleeps, so a longer
    /// one would keep a hold past its time. Ends with `cancel`.
    async fn run_timer(self, cancel: CancellationToken) {
        loop {
            let changed = self.holds.wake.notified();
            match self.next_wake() {
                None => tokio::select! {
                    () = cancel.cancelled() => return,
                    () = changed => {}
                },
                Some(at) => {
                    let wait = (at - self.clock.now()).to_std().unwrap_or(Duration::ZERO);
                    let wait = wait.min(MAX_TIMER_SLEEP);
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = changed => {}
                        () = tokio::time::sleep(wait) => self.expire_due().await,
                    }
                }
            }
        }
    }
}

/// The isolation's build route builds the agent image through this
/// service's own [`ProgramService::build_image`].
#[async_trait::async_trait]
impl ImageBuild for ProgramService {
    async fn build_image(
        &self,
        tasks: &TaskScope,
        cwd: PathBuf,
    ) -> Result<ProgramsStatus, ContainerRefusal> {
        ProgramService::build_image(self, tasks, cwd).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_kernel::events::EventBus;
    use helmsmith_kernel::store::Store;
    use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
    use helmsmith_plugins_service::{embedded_plugins, ManagerConfig};
    use helmsmith_protocol::secrets::ProgramSignIn;

    /// The isolation's build route reaches this service as an
    /// `ImageBuild`: a build that nothing wants the engine for is refused
    /// with the service's own refusal.
    #[tokio::test]
    async fn the_image_build_the_isolation_reaches_is_the_service_s() {
        let bin = tempfile::TempDir::new().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
        let manager = PluginManager::start(
            Store::open_in_memory()
                .await
                .unwrap_or_else(|e| panic!("the store opens: {e}")),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the manager starts: {e}"));
        let programs = ProgramService::new(manager);
        let tasks = TaskScope::new();
        let home = PathBuf::from("/path/to/home");
        let build: Arc<dyn ImageBuild> = Arc::new(programs.clone());
        let Err(through) = build.build_image(&tasks, home.clone()).await else {
            panic!("a build with no engine was not refused");
        };
        let Err(own) = programs.build_image(&tasks, home).await else {
            panic!("a build with no engine was not refused");
        };
        assert_eq!(through, own);
        assert_eq!(through.code, ContainerCode::Unavailable);
    }

    /// A new folder for agy forgets the plan run read in the one before,
    /// and nothing of another program's.
    #[tokio::test]
    async fn new_folders_for_agy_forget_its_kept_plan_run() {
        let bin = tempfile::TempDir::new().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
        let manager = PluginManager::start(
            Store::open_in_memory()
                .await
                .unwrap_or_else(|e| panic!("the store opens: {e}")),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the manager starts: {e}"));
        let paths = |home: &str| helmsmith_kernel::paths::Paths {
            home: PathBuf::from(home),
        };
        let programs = ProgramService::new(manager).with_agy(AgyFolders::of(&paths("/path/old")));
        let kept = PlanRun {
            answer: PlanRunAnswer::Read(vec![]),
            at: Utc::now(),
        };
        for program in [AgentProgram::Agy, AgentProgram::ClaudeCode] {
            programs
                .plans
                .last()
                .insert(program, (PathBuf::from("/path/agy"), None, kept.clone()));
        }
        programs.set_agy_folders(AgyFolders::of(&paths("/path/new")));
        assert!(!programs.plans.last().contains_key(&AgentProgram::Agy));
        assert!(programs
            .plans
            .last()
            .contains_key(&AgentProgram::ClaudeCode));
        let now = programs
            .agy_folders()
            .unwrap_or_else(|| panic!("agy has no folders"));
        assert!(now.home == paths("/path/new").agy_home() && !now.kept);
    }

    #[test]
    fn only_claude_code_polishes() {
        assert!(polishes(AgentProgram::ClaudeCode));
        assert!(!polishes(AgentProgram::Agy));
        assert!(!polishes(AgentProgram::Codex));
    }

    #[test]
    fn the_sentence_for_a_program_that_does_not_polish_names_the_repositorys_folder() {
        assert_eq!(
            not_shown_to_polish(AgentProgram::Agy),
            "agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. They run under this runtime's default program: choose Claude Code in Settings, Agent defaults, to polish."
        );
        assert!(not_shown_to_polish(AgentProgram::Codex).starts_with("Codex is not yet shown"));
    }

    /// A plugin turned off between the check's two reads ends the first read
    /// in an error: `derive_checked` reads it as no answer at all, which a
    /// turned-off plugin is refused on. (The second read's own `Err` is
    /// reached only when the plugin is turned off in the synchronous gap
    /// between the two calls, which nothing can time from outside.)
    #[tokio::test]
    async fn a_plugin_turned_off_before_the_first_read_gives_its_refusal() {
        let bin = tempfile::TempDir::new().unwrap();
        let manager = PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let programs = ProgramService::new(manager.clone());
        let id = programs
            .provider(AgentProgram::ClaudeCode)
            .unwrap()
            .plugin_id
            .clone();
        manager.set_enabled(&id, false).await.unwrap();
        assert!(manager.checked_commands(&id, USABLE_FOR).await.is_err());
        assert!(matches!(
            programs.derive_checked(AgentProgram::ClaudeCode).await,
            Derived::Refused(Unusable::TurnedOff { .. })
        ));
    }

    /// The rules a client builds from the published status are the daemon's
    /// own: for every variable and folder a loaded agent provider declares,
    /// and for a name none declares, both give the same program. The finder
    /// looks only in an empty folder, and the status runs nothing.
    #[tokio::test]
    async fn the_rules_built_from_the_published_status_are_the_daemon_s() {
        let bin = tempfile::TempDir::new().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("the store opens: {e}"));
        let manager = PluginManager::start(
            store,
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the manager starts: {e}"));
        let programs = ProgramService::new(manager.clone());
        let wire = serde_json::to_string(&programs.status().await)
            .unwrap_or_else(|e| panic!("the status writes: {e}"));
        let published: ProgramsStatus =
            serde_json::from_str(&wire).unwrap_or_else(|e| panic!("the status reads: {e}"));
        let built = SignInRules::from_programs(&published.programs)
            .unwrap_or_else(|e| panic!("no name is in two rows: {e}"));

        let declared: Vec<ProgramSignIn> = manager
            .agent_providers()
            .iter()
            .filter_map(AgentProvider::sign_in)
            .collect();
        assert!(declared.len() >= 2, "more than one program declares a rule");
        assert!(
            declared.iter().any(|rule| rule.folder.is_some()),
            "a provider declares a folder"
        );
        let names: Vec<&str> = declared
            .iter()
            .flat_map(|rule| rule.variables.iter().chain(&rule.folder))
            .map(String::as_str)
            .collect();
        let none_owns = "SA_NO_PROGRAM_S_NAME";
        assert!(!names.contains(&none_owns));
        for name in names.iter().copied().chain([none_owns]) {
            assert_eq!(
                built.program_of(name),
                programs.rules.program_of(name),
                "{name}"
            );
        }
        assert_eq!(built.program_of(none_owns), None);
        for program in AgentProgram::ALL {
            assert_eq!(
                built.rule(program),
                programs.rules.rule(program),
                "{program:?}"
            );
        }
    }

    #[tokio::test]
    async fn program_service_shutdown_stops_tasks_and_drops_event_bus() {
        let bin = tempfile::TempDir::new().unwrap();
        let bus = EventBus::new(16);
        let manager = PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let programs = ProgramService::new(manager);
        let cancel = CancellationToken::new();
        let handle = programs.start(bus.clone(), cancel);

        handle.shutdown().await;
        assert!(
            bus.subscribe(None).unwrap().live.try_recv().is_err(),
            "bus stays healthy after program service handle shutdown"
        );
    }

    #[tokio::test]
    async fn agys_default_model_is_its_manifests_and_its_key_note_is_one_cell() {
        let bin = tempfile::TempDir::new().unwrap();
        let manager = PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let programs = ProgramService::new(manager);
        // The embedded manifest's own, read from it rather than written here,
        // so a new default in the manifest needs no change of this test.
        let manifests = embedded_plugins();
        let agy = manifests
            .iter()
            .find(|plugin| {
                plugin.manifest.id().as_ref() == helmsmith_plugins_service::AGY_PLUGIN_ID
            })
            .and_then(|plugin| plugin.manifest.provides().agent.as_ref())
            .unwrap();
        assert!(agy.default_model.is_some());
        assert_eq!(programs.default_model(AgentProgram::Agy), agy.default_model);
        assert_eq!(programs.default_model(AgentProgram::ClaudeCode), None);
        // Each call hands out the same cell: a run's note is the monitor's.
        let (run, monitor) = (programs.agy_key_use(), programs.agy_key_use());
        assert_eq!(monitor.on_key(), None);
        run.record(true);
        assert_eq!(monitor.on_key(), Some(true));
    }

    #[test]
    fn a_program_s_debug_prints_the_names_of_its_variables_and_never_a_value() {
        let fixed = vec![("SA_FIXED_NAME".to_owned(), "fixed-value-7c1e".to_owned())];
        let binding = ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: fixed.clone(),
            default_model: Some("a-model".to_owned()),
            rules: Arc::new(SignInRules::default()),
        };
        let run = ProgramRun {
            program: AgentProgram::ClaudeCode,
            file: PathBuf::from("/path/to/claude"),
            version: None,
            fixed_env: fixed,
            default_model: Some("a-model".to_owned()),
            rules: Arc::new(SignInRules::default()),
        };
        for text in [format!("{binding:?}"), format!("{run:?}")] {
            assert!(
                text.contains("SA_FIXED_NAME") && text.contains("a-model"),
                "{text}"
            );
            assert!(!text.contains("fixed-value-7c1e"), "{text}");
        }
        assert!(!format!("{run:?}").contains("/path/to/claude"));
    }
}
