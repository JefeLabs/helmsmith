//! What a harness is given and gives back: the turn, the structured run,
//! where a turn runs, and the events and errors of a run; what a program's
//! run is given of it, and the model a run may be given.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use helmsmith_protocol::agent::{is_model_name, AgentProgram, Effort, TurnMode};
use helmsmith_protocol::limits::{RateLimitReading, TurnUsage};
use helmsmith_protocol::parts::{EntryStatus, PlanEntry, PlanPart, ResourceLink, ToolCall};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_protocol::secrets::SignInRules;

use crate::isolation::container::{InFlight, Labels, Limits};
use crate::isolation::guard::Remove;
use crate::isolation::SandboxRun;
use crate::secret::agent_env::AgentEnv;

/// Everything needed to run a single turn. Its `Debug` shows the names of
/// `env`, never a value.
#[derive(Debug, Clone)]
pub struct TurnRequest {
    /// The agent program that runs the turn.
    pub program: AgentProgram,
    pub prompt: String,
    pub cwd: PathBuf,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    /// The program's effort level; none leaves it at the program's own.
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    /// The variables the agent's process is given, over what it inherits
    /// from the daemon (`child_env::agent_process_env` says what that is).
    pub env: AgentEnv,
    /// Where the program runs.
    pub place: TurnPlace,
    /// What the turn may do: answer, write a plan, or work. Only a program
    /// with a line for the mode runs it; any other is refused before it
    /// starts.
    pub mode: TurnMode,
    /// The other folders and deny rules of an agent with a start copy; the default otherwise.
    pub copies: TurnCopies,
    /// The skill packs a Claude Code turn is pointed at; none for any other.
    pub packs: TurnPacks,
}

/// How far an import of a CLI's log has come: the session and the entry of the last entry
/// stored. `Debug` prints the first 8 characters of each.
#[derive(Clone, PartialEq, Eq)]
pub struct CliProgress {
    pub session: String,
    pub entry: String,
}

impl fmt::Debug for CliProgress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short = |text: &str| text.chars().take(8).collect::<String>();
        f.debug_struct("CliProgress")
            .field("session", &short(&self.session))
            .field("entry", &short(&self.entry))
            .finish()
    }
}

/// The skill packs of a turn: the folders the program is pointed at (one
/// `--plugin-dir` each, in order), each pack's name in the same order, and
/// for a container turn the host folders mounted read-only at those paths.
/// `Debug` prints counts only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TurnPacks {
    pub plugin_dirs: Vec<PathBuf>,
    pub names: Vec<String>,
    pub mounts: Vec<PackMount>,
}

impl fmt::Debug for TurnPacks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnPacks")
            .field("plugin_dirs", &self.plugin_dirs.len())
            .field("names", &self.names.len())
            .field("mounts", &self.mounts.len())
            .finish()
    }
}

/// A pack's folder on the host and where a container sees it. `Debug`
/// prints neither path.
#[derive(Clone, PartialEq, Eq)]
pub struct PackMount {
    pub host: PathBuf,
    pub inside: PathBuf,
}

impl fmt::Debug for PackMount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackMount").finish_non_exhaustive()
    }
}

/// What a turn is given beside its working folder. Empty for every agent with no start copy.
/// `Debug` prints counts and whether each is set, never a path or a rule.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TurnCopies {
    /// The other folders of its set, in the set's order (Claude Code's `--add-dir`).
    pub add_dirs: Vec<PathBuf>,
    /// The deny rules gathered from them, in order, as `settings_file` holds them.
    pub deny: Vec<String>,
    /// The private file holding `{"permissions":{"deny":deny}}` (Claude Code's `--settings`);
    /// `None` when `deny` is empty.
    pub settings_file: Option<PathBuf>,
    /// Whether the turn's chat links are made relative to the folder above the working
    /// folder (the set's `worktree/`), so a file in any copy gets its link.
    pub links_from_set: bool,
    /// The settings file itself, handed to the program's run so it is removed after the program.
    pub keep: Option<Arc<TurnSettingsFile>>,
}

impl fmt::Debug for TurnCopies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnCopies")
            .field("add_dirs", &self.add_dirs.len())
            .field("deny", &self.deny.len())
            .field("settings_file", &self.settings_file.is_some())
            .field("links_from_set", &self.links_from_set)
            .field("keep", &self.keep.is_some())
            .finish()
    }
}

/// Where a turn's program runs.
#[derive(Debug, Clone, Default)]
pub enum TurnPlace {
    /// On this computer, in `TurnRequest::cwd`.
    #[default]
    Host,
    /// In a container of the container engine.
    Container(ContainerRun),
    /// Around a sandbox tool's process, which its adapter builds. Never a
    /// container, and never the host's own process. The run's `env` and the
    /// adapter's spawn `cwd` are the only sources of the turn's environment
    /// and folder: the request's `env` and `cwd` are not read for it.
    Sandboxed(Arc<SandboxRun>),
}

impl TurnPlace {
    /// Whether the turn signs in with what a container or a sandbox carries,
    /// not as this computer's program does: its sign-in readings are
    /// another's, so they never hold this computer's program and never
    /// count for the key-source notice.
    #[must_use]
    pub fn signs_in_inside(&self) -> bool {
        matches!(self, TurnPlace::Container(_) | TurnPlace::Sandboxed(_))
    }
}

/// A turn in a container. `Debug` prints the agent and the limits only: no
/// path, no image.
#[derive(Clone)]
pub struct ContainerRun {
    /// The engine's file: the engine check's `ReadyEngine.file`.
    pub file: PathBuf,
    pub image: String,
    pub labels: Labels,
    pub limits: Limits,
    /// This daemon's containers in flight; the guard puts the turn's there.
    pub in_flight: InFlight,
    /// What removes the turn's container when its guard does.
    pub remove: Remove,
    /// The Claude Code the built image holds; `None` for an image of the
    /// person's own, whose program's version is not known.
    pub image_claude: Option<semver::Version>,
}

impl fmt::Debug for ContainerRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerRun")
            .field("agent", &self.labels.agent)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// Normalized event emitted while a turn runs.
#[derive(Debug, Clone, PartialEq)]
pub enum HarnessEvent {
    SessionStarted {
        session_id: String,
    },
    /// A new block of assistant text begins. Text of separate blocks belongs
    /// in separate paragraphs; the deltas themselves carry no separator.
    TextBlockStarted,
    AssistantText {
        text: String,
    },
    ToolUse {
        name: String,
        summary: String,
    },
    TurnCompleted {
        session_id: String,
        is_error: bool,
        result_text: Option<String>,
    },
    Failed {
        message: String,
    },
    /// The tokens and cost the run reported, from its `result` line; it
    /// comes just before that line's `TurnCompleted`, or alone when the line
    /// has no session id and so completes no turn.
    Usage(TurnUsage),
    /// What the CLI said about one of the plan's windows.
    RateLimit(RateLimitReading),
    /// The program refused the run's sign-in: the category only, never the
    /// program's own sentence, so the event has no text to log or mask.
    Refusal(Refusal),
    /// What the run's own lines say of the sign-in it ran under: no text,
    /// so nothing to log or mask.
    SignIn(SignInReading),
    /// The program said the run was stopped from outside (agy's
    /// `interrupted`): a stop, which the program hold does not count. Just
    /// before the run's `TurnCompleted`. Internal: it is never stored or
    /// published.
    Stopped,
    /// The program refused one of the turn's own options as unknown (one of
    /// Claude Code's flags, or a model agy does not know): the program hold
    /// does not count it, unless the run began before it (text or a tool use
    /// first), which then reads as any run's. Just before the run's `Failed`
    /// or, for agy, its error result, whose text is then the daemon's
    /// sentence. Internal: it is never stored or published.
    OptionRefused,
    /// The program called a tool whose input gives no part (a call that
    /// makes no card, such as a tool search or a Plan turn's call of its
    /// plans folder, or one kept for its result, such as a task's): the
    /// program at work, for the program hold, as a card is. It holds
    /// nothing. Internal: it is never stored or published.
    CallNotShown,
    /// A part of the reply beside its text: a thought, a tool call, the
    /// to-do list, a plan or an artifact. What the program wrote in it is
    /// masked on its way, as text is.
    Part(PartEvent),
}

/// A part of the reply as the run gives it. Its `Debug` names the variant,
/// ids, counts and lengths: never what the program wrote.
#[derive(Clone, PartialEq)]
pub enum PartEvent {
    /// A thought begins.
    ThoughtStarted,
    /// More of the running thought's text.
    ThoughtText { text: String },
    /// The program's estimate of the running thought's tokens so far.
    ThinkingTokens { estimated: u64 },
    /// The running thought ends; its length, when the program measures it.
    ThoughtEnded { duration_ms: Option<u64> },
    /// A tool call, whole, each time it changes.
    ToolCall(Box<ToolCall>),
    /// A change of the to-do list.
    Todo(TodoChange),
    /// A plan written in the turn, whole.
    Plan(Box<PlanPart>),
    /// An artifact the turn wrote, each time it writes it.
    Artifact(Box<ResourceLink>),
}

/// A change of the turn's to-do list. Its `Debug` names the variant, task
/// ids and counts: never an entry's words.
#[derive(Clone, PartialEq)]
pub enum TodoChange {
    /// An entry, `pending`, put in place of the one with its task id or
    /// after the others.
    Added {
        task_id: String,
        content: String,
        active_form: Option<String>,
    },
    /// The status of the entry with its task id.
    Status {
        task_id: String,
        status: EntryStatus,
    },
    /// The whole list, in place of the one kept.
    Replaced(Vec<PlanEntry>),
    /// The program's whole list, keyed by each entry's `_meta.taskId`.
    Resync(Vec<PlanEntry>),
}

impl fmt::Debug for PartEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PartEvent::ThoughtStarted => f.write_str("ThoughtStarted"),
            PartEvent::ThoughtText { text } => f
                .debug_struct("ThoughtText")
                .field("text", &text.len())
                .finish(),
            PartEvent::ThinkingTokens { estimated } => f
                .debug_struct("ThinkingTokens")
                .field("estimated", estimated)
                .finish(),
            PartEvent::ThoughtEnded { duration_ms } => f
                .debug_struct("ThoughtEnded")
                .field("duration_ms", duration_ms)
                .finish(),
            PartEvent::ToolCall(call) => f.debug_tuple("ToolCall").field(call).finish(),
            PartEvent::Todo(change) => f.debug_tuple("Todo").field(change).finish(),
            PartEvent::Plan(plan) => f.debug_tuple("Plan").field(plan).finish(),
            PartEvent::Artifact(link) => f.debug_tuple("Artifact").field(link).finish(),
        }
    }
}

impl fmt::Debug for TodoChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TodoChange::Added { task_id, .. } => f
                .debug_struct("Added")
                .field("task_id", task_id)
                .finish_non_exhaustive(),
            TodoChange::Status { task_id, status } => f
                .debug_struct("Status")
                .field("task_id", task_id)
                .field("status", status)
                .finish(),
            TodoChange::Replaced(entries) => f.debug_tuple("Replaced").field(entries).finish(),
            TodoChange::Resync(entries) => f.debug_tuple("Resync").field(entries).finish(),
        }
    }
}

/// One thing a run's lines say of the sign-in it ran under. Fixed words, a
/// presence and a time: never text the program wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInReading {
    /// Where the program says its key came from (the init line's
    /// `apiKeySource`).
    KeySource(KeySource),
    /// The run's `result` line has an `api_error_status` member, null or not.
    ResultCarriesStatus,
    /// When the program says its login ends (a `result` line's
    /// `credential_expires_at`).
    CredentialExpiresAt(chrono::DateTime<chrono::Utc>),
}

/// Where Claude Code says the key of a run came from: its four spellings of
/// `apiKeySource`; any other spelling is no reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    /// `ANTHROPIC_API_KEY`.
    AnthropicApiKey,
    /// `apiKeyHelper`.
    ApiKeyHelper,
    /// `/login managed key`.
    LoginManagedKey,
    /// `none`.
    None,
}

/// What kind of sign-in refusal a program's output showed. A run's output can
/// show one in two lines (the turn's message and its result); each reads as
/// the same category or as another, and a later reading tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The program's own `authentication_failed`: a key or token it refused.
    AuthenticationFailed,
    /// The account is on hold (`account_on_hold`).
    AccountOnHold,
    /// The account's organization does not allow it (`oauth_org_not_allowed`).
    OrganizationNotAllowed,
    /// A result with HTTP status 401 and no category of its own.
    Unauthorized,
    /// The program has no sign-in at all (`api_error` of `no_credential`).
    NotSignedIn,
}

#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    /// The harness program could not be started, in a folder that is there:
    /// it is not installed, or cannot be run.
    #[error("failed to spawn harness process: {0}")]
    Spawn(#[source] std::io::Error),
    /// Nothing is at the path the run was to work in, or it is not a folder:
    /// a repository that was moved or deleted, a worktree that was removed.
    #[error("no working folder at {}", .0.display())]
    MissingCwd(PathBuf),
    #[error("harness run timed out")]
    Timeout,
    #[error("harness run failed: {0}")]
    Failed(String),
    /// The program refused its sign-in: a result that is an error with HTTP
    /// status 401, or with no sign-in at all. The text is the program's own,
    /// kept as [`HarnessError::Failed`] keeps it.
    #[error("harness run failed: {0}")]
    Refused(String),
    #[error("invalid harness output: {0}")]
    InvalidOutput(String),
    /// The program refused `option`, an option of its command line, as
    /// unknown, and its version is older than `needs`: it must be updated,
    /// and retrying cannot help. `option` is the daemon's own name for it;
    /// nothing the program printed is kept.
    #[error("{program} is older than this daemon needs ({needs} or later): it refused {option}")]
    ProgramTooOld {
        program: &'static str,
        needs: &'static str,
        option: &'static str,
    },
    /// The program refused `option` as unknown, and its version is not
    /// older than the daemon needs, or could not be read: this version of
    /// it lacks the option (a newer program can drop one), and retrying
    /// cannot help. As for [`HarnessError::ProgramTooOld`], `option` is the
    /// daemon's own name for it.
    #[error("this version of {program} lacks an option this daemon needs: {option}")]
    ProgramLacksOption {
        program: &'static str,
        option: &'static str,
    },
    /// The program cannot run here now: which one, and the sentence that says
    /// why (the server's `programs::Unusable`'s). Its `Display` is the sentence,
    /// for a turn's message and a pass's; a log takes the program's name and
    /// the class only, since the sentence of a flag's file that is gone names
    /// that file.
    #[error("{sentence}")]
    ProgramUnavailable {
        program: AgentProgram,
        sentence: String,
    },
    /// The program started no step within its limit (agy's first step); the run was stopped.
    #[error("the program started no step in time")]
    NoFirstStep,
    /// The turn's mode is not one its program can run here, so nothing was
    /// started: the sentence that says why (`MODE_UNSUPPORTED` or
    /// `MODE_UNAVAILABLE`), a fixed text.
    #[error("{sentence}")]
    ModeRefused { sentence: &'static str },
}

/// A single non-streaming run whose answer must match a JSON schema. Its
/// `Debug` shows the names of `env`, never a value.
///
/// A structured run reads only inside `cwd`: the program's tools refuse a
/// path outside that folder at once, without asking, whatever the prompt or
/// a file it read says; it has no tool but the adapter's read-only ones and
/// no folder but `cwd`. A harness that cannot be held to this, whatever its
/// program, is given no structured run by `Programs`.
///
/// What real runs showed, and what nobody has tried. Real runs of Claude
/// Code 2.1.332 under the server's `harness::claude`'s structured command line showed: a read
/// outside the working folder is refused at once (a file outside it, a
/// search of a folder outside it, and a plain file of the program's own
/// configuration folder); the run ends by itself with its structured
/// answer; the program's stored login works; and only the program's
/// built-in plugins, skills and agents load, and no MCP server. Not tried:
/// a symbolic link inside the working folder that points outside it; the
/// files the program's documentation lists as its own (its skills,
/// plugins, rules, agents and commands, and the configuration folder's
/// `CLAUDE.md`); and a sign-in the daemon assigns (`env` holding one).
#[derive(Debug, Clone)]
pub struct StructuredRequest {
    /// The agent program that runs it.
    pub program: AgentProgram,
    pub prompt: String,
    pub cwd: PathBuf,
    pub schema: serde_json::Value,
    pub model: Option<String>,
    /// As [`TurnRequest::effort`].
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    pub timeout: Duration,
    /// As [`TurnRequest::env`].
    pub env: AgentEnv,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructuredResult {
    pub value: serde_json::Value,
    /// The tokens and cost the run reported, when it reported any.
    pub usage: Option<TurnUsage>,
}

/// Which session a CLI opens: the agent's own, resumed, or a new one under the id the
/// daemon made for it. `Debug` prints an id's first 8 characters.
#[derive(Clone, PartialEq, Eq)]
pub enum CliSession {
    Resume(String),
    New(String),
}

impl CliSession {
    /// The session's id, resumed or new.
    pub fn id(&self) -> &str {
        match self {
            Self::Resume(id) | Self::New(id) => id,
        }
    }
}

impl fmt::Debug for CliSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short = |id: &str| id.chars().take(8).collect::<String>();
        match self {
            Self::Resume(id) => write!(f, "Resume({})", short(id)),
            Self::New(id) => write!(f, "New({})", short(id)),
        }
    }
}

/// What an agent's CLI is opened with: everything a turn's process is given, but no prompt
/// and no mode. `Debug` prints kinds and counts, never a path, a prompt or a value.
#[derive(Clone)]
pub struct CliRequest {
    pub program: AgentProgram,
    pub cwd: PathBuf,
    pub session: CliSession,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    /// As [`TurnRequest::env`].
    pub env: AgentEnv,
    /// The terminal's own environment, which the program's is made over.
    pub snapshot: Vec<(OsString, OsString)>,
    pub copies: TurnCopies,
    pub packs: TurnPacks,
}

impl fmt::Debug for CliRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliRequest")
            .field("program", &self.program)
            .field("session", &self.session)
            .field("model", &self.model.is_some())
            .field("effort", &self.effort)
            .field("system_prompt_append", &self.system_prompt_append.is_some())
            .field("env", &self.env)
            .field("snapshot", &self.snapshot.len())
            .field("copies", &self.copies)
            .field("packs", &self.packs)
            .finish_non_exhaustive()
    }
}

/// What a terminal runs for an agent's CLI. `Debug` prints counts only.
#[derive(Clone)]
pub struct CliLaunch {
    pub file: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    /// The program's configuration folder, where its sessions' logs are.
    pub config_dir: Option<PathBuf>,
    /// Held until the program has been reaped (the settings file its line names).
    pub keep: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

impl fmt::Debug for CliLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliLaunch")
            .field("arguments", &self.args.len())
            .field("variables", &self.env.len())
            .field("config_dir", &self.config_dir.is_some())
            .field("keep", &self.keep.is_some())
            .finish_non_exhaustive()
    }
}

/// What reading a CLI's log is given: the agent's own session, where its log is, and how far
/// an earlier import came. `Debug` prints no path.
#[derive(Clone)]
pub struct CliLogRequest {
    pub program: AgentProgram,
    pub config_dir: Option<PathBuf>,
    pub folder: PathBuf,
    pub session: String,
    /// The session's log was there before the open (a resumed session).
    pub existed: bool,
    pub opened_at: chrono::DateTime<chrono::Utc>,
    pub after: Option<CliProgress>,
}

impl fmt::Debug for CliLogRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliLogRequest")
            .field("program", &self.program)
            .field("session", &self.session.chars().take(8).collect::<String>())
            .field("existed", &self.existed)
            .field("after", &self.after)
            .finish_non_exhaustive()
    }
}

/// What a CLI's log holds since its open, as neutral entries; the session it ended on; and
/// the usage of every assistant message written since the open, each once.
#[derive(Clone, Default, PartialEq)]
pub struct CliLog {
    pub entries: Vec<CliEntry>,
    pub ended_on: String,
    pub usage: TurnUsage,
}

impl fmt::Debug for CliLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliLog")
            .field("entries", &self.entries.len())
            .field(
                "ended_on",
                &self.ended_on.chars().take(8).collect::<String>(),
            )
            .finish_non_exhaustive()
    }
}

/// One entry of a CLI's log. `Debug` prints its kind only.
#[derive(Clone, PartialEq)]
pub struct CliEntry {
    /// Its id in the log, unique within its session.
    pub id: String,
    pub session: String,
    pub at: chrono::DateTime<chrono::Utc>,
    pub kind: CliEntryKind,
}

impl fmt::Debug for CliEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliEntry")
            .field("kind", &self.kind.word())
            .finish_non_exhaustive()
    }
}

/// What one entry of a CLI's log is. `Debug` prints its kind and counts, never its text.
#[derive(Clone, PartialEq)]
pub enum CliEntryKind {
    /// What the person typed.
    Prompt { text: String },
    /// What the program did, as a turn's stream would say it.
    Events(Vec<HarnessEvent>),
    /// The session was rewound past what the chat holds.
    Rewound,
    /// The session's context was compacted.
    Compacted,
    /// The context was cleared, and CLI went on in a session that names this one.
    Cleared,
    /// CLI left the session for one no log names.
    Moved,
    /// CLI ended while the agent had not replied to the last prompt.
    Cut,
}

/// Its kind and counts, never its text.
impl fmt::Debug for CliEntryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prompt { text } => f.debug_struct("Prompt").field("text", &text.len()).finish(),
            Self::Events(events) => f.debug_tuple("Events").field(&events.len()).finish(),
            other => f.write_str(other.word()),
        }
    }
}

impl CliEntryKind {
    /// Its kind, for a log.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Prompt { .. } => "prompt",
            Self::Events(_) => "events",
            Self::Rewound => "rewound",
            Self::Compacted => "compacted",
            Self::Cleared => "cleared",
            Self::Moved => "moved",
            Self::Cut => "cut",
        }
    }
}

/// The refusal of CLI by a harness whose program has none.
fn no_cli(program: AgentProgram) -> HarnessError {
    HarnessError::ProgramUnavailable {
        program,
        sentence: helmsmith_protocol::cli::NOT_CLAUDE_CODE.to_owned(),
    }
}

#[async_trait]
pub trait Harness: Send + Sync {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError>;

    /// One structured run, within [`StructuredRequest`]'s limit.
    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError>;

    /// What a terminal runs for an agent's CLI; refused by a program with none.
    async fn cli_launch(&self, req: CliRequest) -> Result<CliLaunch, HarnessError> {
        Err(no_cli(req.program))
    }

    /// What a CLI's log holds since its open; refused by a program with none.
    async fn cli_log(&self, req: CliLogRequest) -> Result<CliLog, HarnessError> {
        Err(no_cli(req.program))
    }
}

/// The names of fixed variables, for a `Debug` that never prints a value.
pub fn names_of(fixed: &[(String, String)]) -> Vec<&str> {
    fixed.iter().map(|(name, _)| name.as_str()).collect()
}

/// What a run of a program runs. `Debug` prints no path and no value.
#[derive(Clone)]
pub struct ProgramRun {
    pub program: AgentProgram,
    /// The file the check found: a flag's, or the lookup's.
    pub file: PathBuf,
    /// The version its check read; `None` for `unknown_version`.
    pub version: Option<semver::Version>,
    pub fixed_env: Vec<(String, String)>,
    pub default_model: Option<String>,
    pub rules: Arc<SignInRules>,
}

impl std::fmt::Debug for ProgramRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramRun")
            .field("program", &self.program)
            .field("version", &self.version)
            .field("fixed_env", &names_of(&self.fixed_env))
            .field("default_model", &self.default_model)
            .finish_non_exhaustive()
    }
}

/// What a container needs of a program: no file of this computer. `Debug`
/// prints the names of the fixed variables, never a value.
#[derive(Clone)]
pub struct ProgramBinding {
    pub program: AgentProgram,
    pub fixed_env: Vec<(String, String)>,
    pub default_model: Option<String>,
    pub rules: Arc<SignInRules>,
}

impl std::fmt::Debug for ProgramBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramBinding")
            .field("program", &self.program)
            .field("fixed_env", &names_of(&self.fixed_env))
            .field("default_model", &self.default_model)
            .finish_non_exhaustive()
    }
}

/// What one plan run of a program said: window names, shares and times, no
/// text of agy's.
#[derive(Debug, Clone, PartialEq)]
pub enum PlanRunAnswer {
    /// Exit 0 with at least one line of `/usage`'s shape (agy's
    /// `usage_lines`): the readings, in the order printed; empty when every
    /// such line gave none (`disabled`).
    Read(Vec<RateLimitReading>),
    /// A non-zero exit with `gemini_dir` in its standard error: agy refuses
    /// its own folder.
    RefusesOwnFolder,
    /// A non-zero exit whose standard error, else its output, holds agy's
    /// own refusal of its sign-in (`refusal_of`). Not pinned: a refusal is
    /// no model turn. Its text is never kept.
    Refused(Refusal),
    /// Anything else: nothing could be read. `pinned` when the run exited 0
    /// with output and no line of `/usage`'s shape, or was killed at its
    /// limit (either may have been a model turn): kept for that file and
    /// version until the version changes, Check again, or the daemon starts
    /// again. "Could not read", never "signed out".
    Unknown { pinned: bool },
}

/// Model warnings already given, as hashes of `(what, model)`: at most 64,
/// then emptied. One for each owner (a harness, an agent service, an intent
/// service), so one daemon's warning never silences another's in the same
/// process; an owner that is `Clone` holds it in an `Arc`.
#[derive(Debug, Default)]
pub struct ModelNotes {
    seen: Mutex<HashSet<u64>>,
}

impl ModelNotes {
    /// Whether this is the first reading of `model` for `what` since the
    /// table was last emptied; it is noted. The lock is never held across an
    /// await.
    fn first(&self, what: &str, model: &str) -> bool {
        let mut hasher = DefaultHasher::new();
        (what, model).hash(&mut hasher);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.len() >= 64 {
            seen.clear();
        }
        seen.insert(hasher.finish())
    }
}

/// `model` as a run may be given it: only a model name ([`is_model_name`]).
/// A stored model can be any text, so one that is not is no model at all, and
/// is logged by its kind alone, never its value. `what` says whose request.
///
/// The line is a `warn` the first time this text is seen for `what`, and a
/// `debug` after, so a stored value that stays does not warn at every turn;
/// a different one warns again. Only a hash of the text is kept, never the
/// text, and the table is emptied when it holds 64.
pub fn read_model(model: Option<String>, what: &str, notes: &ModelNotes) -> Option<String> {
    let model = model?;
    if is_model_name(&model) {
        return Some(model);
    }
    if notes.first(what, &model) {
        tracing::warn!("a model that is not a model name was left out of {what}'s request");
    } else {
        tracing::debug!("a model that is not a model name was left out of {what}'s request");
    }
    None
}

/// What a failure's message puts before the tail of the program's stderr;
/// the masker looks for it with the mark of a cut after it (the runner's
/// `tail_of`). A harness that puts a cut tail in a failure of its own uses
/// these words and the mark too, or its cut is not known to the masker.
pub const STDERR_TAIL: &str = "; stderr: ";

/// The sentence for a program that does not run in a container.
pub fn program_unsupported(program: AgentProgram) -> String {
    format!(
        "{} does not run in a container yet. Choose Claude Code, or a worktree.",
        program.name()
    )
}

/// `PROVIDER does not run PROGRAM here yet. Choose Claude Code, or no
/// sandbox.`
pub fn sandbox_program_unsupported(kind: SandboxKind, program: AgentProgram) -> String {
    format!(
        "{} does not run {} here yet. Choose Claude Code, or no sandbox.",
        kind.label(),
        program.name()
    )
}

/// A turn's settings file: the deny rules gathered for one turn, in a private
/// file Claude Code is given with `--settings`. Removed when dropped; a
/// removal that fails is logged by its kind only. `paths::write_turn_settings`
/// writes one.
pub struct TurnSettingsFile {
    path: PathBuf,
}

impl TurnSettingsFile {
    /// Takes the file at `path` as a turn's settings file: it is removed when
    /// this is dropped.
    #[must_use]
    pub fn adopt(path: PathBuf) -> TurnSettingsFile {
        TurnSettingsFile { path }
    }

    /// Where the file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Two are the same file when their paths are.
impl PartialEq for TurnSettingsFile {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for TurnSettingsFile {}

/// Its type's name only: never its path.
impl std::fmt::Debug for TurnSettingsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TurnSettingsFile")
    }
}

impl Drop for TurnSettingsFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            tracing::debug!("a turn's settings file was not removed: {:?}", e.kind());
        }
    }
}

/// The cell's value before anything was written.
const KEY_NOT_KNOWN: u8 = 0;
/// agy runs on the user's login.
const KEY_LOGIN: u8 = 1;
/// agy runs on a Gemini API key.
const KEY_KEY: u8 = 2;

/// Whether agy runs on a Gemini API key: the latest of the names' answer
/// (agy's `credential_by_names` is its `AgyCredential::Key`, at the daemon's
/// start, at Check again and when the secrets change) and an agy run's
/// (agy's `runs_on_key`, written when the run builds its environment, never
/// at its end). One cell, the latest writer wins; shared by the program
/// service, each `AgyHarness` it makes and the limits monitor (a clone is
/// the same cell). Not known until one of them wrote it.
#[derive(Clone, Default, Debug)]
pub struct AgyKeyUse {
    cell: Arc<AtomicU8>,
}

impl AgyKeyUse {
    /// Writes `on_key`; answers whether the cell held another value (or none).
    pub fn record(&self, on_key: bool) -> bool {
        let value = if on_key { KEY_KEY } else { KEY_LOGIN };
        self.cell.swap(value, Ordering::SeqCst) != value
    }

    /// Writes `on_key`; answers whether what a hold reads changed: whether
    /// agy ran on a key before (not known counts as its login, as for a hold)
    /// differs from `on_key`.
    pub fn record_for_holds(&self, on_key: bool) -> bool {
        let value = if on_key { KEY_KEY } else { KEY_LOGIN };
        (self.cell.swap(value, Ordering::SeqCst) == KEY_KEY) != on_key
    }

    /// `None` until one was recorded.
    pub fn on_key(&self) -> Option<bool> {
        match self.cell.load(Ordering::SeqCst) {
            KEY_NOT_KNOWN => None,
            value => Some(value == KEY_KEY),
        }
    }
}

/// The strongest category of sign-in refusal a turn showed. A turn's refusal
/// shows in two lines (the message's and the result's): the more specific
/// category wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRefusal {
    /// The program refused the sign-in: a key or token it refused, a 401, or
    /// no sign-in at all.
    Refused,
    /// The account is on hold.
    AccountOnHold,
    /// The account's organization does not allow the sign-in.
    Organization,
}

impl TurnRefusal {
    /// Whether this category says more than `other`: an account on hold and
    /// an organization that does not allow it beat the plain refusal.
    pub fn beats(self, other: TurnRefusal) -> bool {
        self.rank() > other.rank()
    }

    fn rank(self) -> u8 {
        match self {
            TurnRefusal::Refused => 0,
            TurnRefusal::AccountOnHold | TurnRefusal::Organization => 1,
        }
    }
}

impl From<Refusal> for TurnRefusal {
    fn from(refusal: Refusal) -> TurnRefusal {
        match refusal {
            Refusal::AuthenticationFailed | Refusal::Unauthorized | Refusal::NotSignedIn => {
                TurnRefusal::Refused
            }
            Refusal::AccountOnHold => TurnRefusal::AccountOnHold,
            Refusal::OrganizationNotAllowed => TurnRefusal::Organization,
        }
    }
}

/// How a turn ended, as far as its sign-in is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnded {
    /// The program answered (a result that is no error was seen).
    Completed,
    /// It did not. `status_key` is whether its error result carried an
    /// `api_error_status` member: Claude Code's own failure, as opposed to
    /// one that never reached its API.
    Failed { status_key: bool },
}

/// What one turn (or one polish pass) of an agent's program read of its
/// sign-in, as a signal handed to the sign-in service at the turn's end.
/// Text-free: nothing here is a program's own words, and nothing here holds
/// anything: a signal only says what was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnSignal {
    /// Where the program said its key came from.
    pub key_source: Option<KeySource>,
    /// The strongest refusal the turn showed, if any.
    pub refusal: Option<TurnRefusal>,
    pub ended: TurnEnded,
    /// When the program said the login it ran under ends.
    pub credential_expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_categories_of_refusal_map_as_the_design_says() {
        for refusal in [
            Refusal::AuthenticationFailed,
            Refusal::Unauthorized,
            Refusal::NotSignedIn,
        ] {
            assert_eq!(TurnRefusal::from(refusal), TurnRefusal::Refused);
        }
        assert_eq!(
            TurnRefusal::from(Refusal::AccountOnHold),
            TurnRefusal::AccountOnHold
        );
        assert_eq!(
            TurnRefusal::from(Refusal::OrganizationNotAllowed),
            TurnRefusal::Organization
        );
    }

    #[test]
    fn the_specific_categories_beat_the_plain_refusal_and_not_each_other() {
        use TurnRefusal::*;
        assert!(AccountOnHold.beats(Refused));
        assert!(Organization.beats(Refused));
        assert!(!Refused.beats(AccountOnHold));
        assert!(!Refused.beats(Refused));
        assert!(!AccountOnHold.beats(Organization));
        assert!(!Organization.beats(AccountOnHold));
    }

    #[test]
    fn a_signal_prints_no_text() {
        let signal = TurnSignal {
            key_source: Some(KeySource::ApiKeyHelper),
            refusal: Some(TurnRefusal::Organization),
            ended: TurnEnded::Failed { status_key: true },
            credential_expires_at: None,
        };
        assert_eq!(
            format!("{signal:?}"),
            "TurnSignal { key_source: Some(ApiKeyHelper), refusal: Some(Organization), \
             ended: Failed { status_key: true }, credential_expires_at: None }"
        );
    }
}
