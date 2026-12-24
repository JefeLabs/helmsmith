//! Agent, repository and chat domain types, plus naming helpers.

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::ids::{AgentId, IntentId, MessageId, RepoId, TerminalId, WorkSessionId};
pub use crate::palette::next_color;
use crate::palette::AgentColor;
use crate::parts::{Part, PartError, PartKind};
use crate::sandbox::{AgentSandbox, SandboxChoice, SandboxKind};

pub const PLANETS: [&str; 8] = [
    "Mercury", "Venus", "Earth", "Mars", "Jupiter", "Saturn", "Uranus", "Neptune",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Idle,
    Working,
    Quiet,
    Done,
    Blocked,
    Waiting,
    Stopped,
    Dead,
}

/// The source control a repository is under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SourceControl {
    Git { default_branch: String },
}

/// How `POST /v1/repos` adds a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AddSourceControl {
    /// The folder as it is, with no source control: no git runs for it.
    #[default]
    None,
    /// The existing git repository the folder is in, recorded at its root.
    Git,
    /// A new git repository, made in a folder that is missing or empty.
    NewGit,
    /// A clone of the repository at `clone_from`, made in a folder that is missing or
    /// empty and recorded as an existing git repository.
    Clone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Repo {
    pub id: RepoId,
    pub path: PathBuf,
    /// `None`: a plain folder.
    pub source_control: Option<SourceControl>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
}

impl Repo {
    /// The branch agents start from; `None` for a plain folder.
    pub fn default_branch(&self) -> Option<&str> {
        match &self.source_control {
            Some(SourceControl::Git { default_branch }) => Some(default_branch),
            None => None,
        }
    }

    /// Whether this repository is a plain folder, with no source control.
    pub fn is_plain(&self) -> bool {
        self.source_control.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    pub color: AgentColor,
    pub repo_id: RepoId,
    /// The folder the agent works in: its worktree, or for an agent on a
    /// plain repository the repository's own folder. For an agent in a
    /// container, `<home>/containers/<id>/`: an empty folder on this
    /// machine, with no worktree; its work is in the container's volume.
    pub worktree_path: PathBuf,
    /// `None`: the agent works in place, on a plain repository.
    pub branch: Option<String>,
    pub harness_session_id: Option<String>,
    pub state: AgentState,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub closed_at: Option<DateTime<Utc>>,
    /// The intent this agent was started for, if any.
    #[serde(default)]
    pub intent_id: Option<IntentId>,
    /// The agent program that runs this agent, for its whole life. A record
    /// without it (made before programs were data) is a Claude Code agent.
    #[serde(default)]
    pub program: AgentProgram,
    /// How the agent is kept apart, for its whole life; a record without it
    /// is a worktree agent's.
    #[serde(default)]
    pub isolation: Isolation,
    /// Its last delivery; `null` until it delivers, and for every agent that
    /// is not a container one.
    #[serde(default)]
    pub delivery: Option<Delivery>,
    /// The sandbox it runs in; `None`: none. Never changes.
    #[serde(default)]
    pub sandbox: Option<AgentSandbox>,
    /// The model its turns use, over the runtime's; `None`: the runtime's
    /// model for its program.
    #[serde(default)]
    pub model: Option<String>,
    /// The thinking level its turns use, over the runtime's; `None`: the
    /// runtime's for its program.
    #[serde(default)]
    pub effort: Option<Effort>,
    /// The session of an agent with no intent: its unit of work. `None` for
    /// an intent's agent and for an agent made before sessions were kept.
    #[serde(default)]
    pub work_session_id: Option<WorkSessionId>,
    /// Its working copies: for an agent with a set, the live copies of its
    /// unit in the set's order; for any other, one entry built from its row
    /// (none when its repository's row is missing or cannot be read).
    #[serde(default)]
    pub working_copies: Vec<AgentCopy>,
    /// Whether the agent works in its unit's working copies, in the folders
    /// of `worktree_path` named by `working_copies`.
    #[serde(default)]
    pub has_set: bool,
    /// The terminal its CLI runs in, from the open until what CLI did is in the chat; `None`
    /// while it is not in CLI mode.
    #[serde(default)]
    pub in_cli: Option<TerminalId>,
    /// The role the agent plays (its intent's), for its life; none: no role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<crate::skill_packs::RoleName>,
}

/// The most working copies in one set.
pub const MAX_SET_COPIES: usize = 32;

/// One working copy of an agent as the wire gives it: never its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentCopy {
    pub repo_id: RepoId,
    /// Its folder's name in the unit's `worktree/` folder; for an agent with
    /// no set, its repository folder's last name.
    pub name: String,
    /// The branch it works on; `None` for a folder agent.
    pub branch: Option<String>,
    /// The branch its changes are counted against; `None` for a folder
    /// agent.
    pub base: Option<String>,
}

/// The answer of an agent's last delivery (`POST /v1/agents/{id}/deliver`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Delivery {
    pub commit: String,
    pub branch: String,
    /// No user information.
    pub remote: String,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
}

/// The answer of `POST /v1/agents/{id}/deliver`: the agent with its delivery, and what a pull
/// request needs. `compare_url`: the compare page the plugin holding the remote's host
/// declares, filled in for this branch; `None` without one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // no Eq: `Agent` is PartialEq only
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeliverAnswer {
    pub agent: Agent,
    pub branch: String,
    pub base: String,
    pub commit: String,
    pub remote: String,
    #[serde(default)]
    pub compare_url: Option<String>,
    #[serde(default)]
    pub uncommitted: bool,
}

/// The time the daemon gives the clone of a container agent's repository. The app waits
/// a minute more for a create in a container.
pub const CONTAINER_CLONE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// An answer of a check is used for a program that is usable only while it is
/// younger than this: one exactly this old is not used, and the program is
/// checked again.
pub const USABLE_FOR: Duration = Duration::from_secs(60);

/// A program is refused only on an answer younger than this: one exactly this
/// old is not enough to refuse on, and the program is checked again first, so
/// a program installed by hand runs at the next message.
pub const REFUSES_FOR: Duration = Duration::from_secs(10);

/// How long a turn's after-steps may run once the daemon has begun to stop.
pub const AFTER_TURN_WHEN_STOPPING: Duration = Duration::from_secs(2);

/// The stable code of a container refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerCode {
    Unavailable,
    ImageMissing,
    FromBranch,
    ProgramUnsupported,
    SignInNeedsToken,
    EnvCollision,
    WorkMissing,
    CloneFailed,
    NeedsRemote,
    RemoteNotHttps,
    UndeliveredWork,
    NeedsContainer,
    NothingToDeliver,
    DeliveryCredentialMissing,
    DeliveryFailed,
    ImageBuilding,
}

impl ContainerCode {
    /// Every code, in the order the design lists them.
    pub const ALL: [ContainerCode; 16] = [
        ContainerCode::Unavailable,
        ContainerCode::ImageMissing,
        ContainerCode::FromBranch,
        ContainerCode::ProgramUnsupported,
        ContainerCode::SignInNeedsToken,
        ContainerCode::EnvCollision,
        ContainerCode::WorkMissing,
        ContainerCode::CloneFailed,
        ContainerCode::NeedsRemote,
        ContainerCode::RemoteNotHttps,
        ContainerCode::UndeliveredWork,
        ContainerCode::NeedsContainer,
        ContainerCode::NothingToDeliver,
        ContainerCode::DeliveryCredentialMissing,
        ContainerCode::DeliveryFailed,
        ContainerCode::ImageBuilding,
    ];

    /// The word the wire carries in an error body.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "container_unavailable",
            Self::ImageMissing => "container_image_missing",
            Self::FromBranch => "container_from_branch",
            Self::ProgramUnsupported => "container_program_unsupported",
            Self::SignInNeedsToken => "container_sign_in_needs_token",
            Self::EnvCollision => "container_env_collision",
            Self::WorkMissing => "container_work_missing",
            Self::CloneFailed => "container_clone_failed",
            Self::NeedsRemote => "needs_remote",
            Self::RemoteNotHttps => "remote_not_https",
            Self::UndeliveredWork => "undelivered_work",
            Self::NeedsContainer => "needs_container",
            Self::NothingToDeliver => "nothing_to_deliver",
            Self::DeliveryCredentialMissing => "delivery_credential_missing",
            Self::DeliveryFailed => "delivery_failed",
            Self::ImageBuilding => "image_building",
        }
    }

    /// The answer's HTTP status: 502 for a clone or a push that failed, else 409.
    pub fn status(self) -> u16 {
        match self {
            Self::CloneFailed | Self::DeliveryFailed => 502,
            Self::Unavailable
            | Self::ImageMissing
            | Self::FromBranch
            | Self::ProgramUnsupported
            | Self::SignInNeedsToken
            | Self::EnvCollision
            | Self::WorkMissing
            | Self::NeedsRemote
            | Self::RemoteNotHttps
            | Self::UndeliveredWork
            | Self::NeedsContainer
            | Self::NothingToDeliver
            | Self::DeliveryCredentialMissing
            | Self::ImageBuilding => 409,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only: a sentence may
/// name a variable, an image or a file.
#[derive(Clone, PartialEq, Eq)]
pub struct ContainerRefusal {
    pub code: ContainerCode,
    pub sentence: String,
}

impl ContainerRefusal {
    pub fn new(code: ContainerCode, sentence: impl Into<String>) -> ContainerRefusal {
        ContainerRefusal {
            code,
            sentence: sentence.into(),
        }
    }
}

impl fmt::Debug for ContainerRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ContainerRefusal")
            .field(&self.code.code())
            .finish()
    }
}

/// What the build of the agent image answers while another build runs.
pub const IMAGE_BUILDING: &str = "The agent image is being built already.";
/// What the build of the agent image answers while nothing wants the engine.
pub const BUILD_NEEDS_CONTAINERS: &str = "Containers are not in use on this runtime. Choose Container under Isolation in Settings, then build the image.";

impl Agent {
    /// Whether the agent works in its repository's own folder, on no branch.
    pub fn works_in_place(&self) -> bool {
        self.branch.is_none()
    }

    /// Whether its work is in a folder of this computer: false for a
    /// `container` agent and for a Docker Sandboxes `worktree` agent, true
    /// for every other, every folder agent included.
    pub fn works_on_host(&self) -> bool {
        match self.isolation {
            Isolation::Container => false,
            Isolation::Worktree => !self
                .sandbox
                .is_some_and(|sandbox| sandbox.provider == SandboxKind::DockerSandboxes),
            Isolation::Folder => true,
        }
    }

    /// Whether the daemon reads the agent's folder for its tools: true for an agent in no
    /// container and no sandbox, and for a Strands Box `worktree` agent with a set, whose
    /// copies are on this computer and recorded one by one, so the daemon's git reads them
    /// from its records and trusts nothing in them; false for every other, a `container`
    /// agent, any Docker Sandboxes one, and a Strands Box one with no set or in a folder.
    pub fn folder_is_readable(&self) -> bool {
        match (self.isolation, self.sandbox) {
            (Isolation::Container, _) => false,
            (_, None) => true,
            (Isolation::Worktree, Some(sandbox)) => {
                self.has_set && sandbox.provider == SandboxKind::StrandsBox
            }
            (Isolation::Folder, Some(_)) => false,
        }
    }

    /// Whether the agent's CLI waits for its first session: an intent's agent whose start has
    /// not started a session yet (the start sends its first message). An agent with no intent
    /// opens CLI on a new session instead.
    pub fn cli_waits_for_a_session(&self) -> bool {
        self.harness_session_id.is_none() && self.intent_id.is_some()
    }

    /// Whether the agent can have a terminal: in no container and no sandbox. A Strands Box
    /// agent whose folder is read ([`Self::folder_is_readable`]) has none all the same: a
    /// shell there would run what the sandboxed agent wrote.
    pub fn terminal_applies(&self) -> bool {
        self.isolation != Isolation::Container && self.sandbox.is_none()
    }

    /// The folders of its copies (`worktree_path` joined with each name) for
    /// an agent with a set; `[worktree_path]` otherwise.
    pub fn copy_folders(&self) -> Vec<PathBuf> {
        if !self.has_set {
            return vec![self.worktree_path.clone()];
        }
        self.working_copies
            .iter()
            .map(|copy| self.worktree_path.join(&copy.name))
            .collect()
    }

    /// The folder of the copy of the agent's own repository (`repo_id`),
    /// found by its repository and not by its place; `worktree_path` for an
    /// agent with no set, and for one with no live copy of its repository.
    pub fn primary_copy_folder(&self) -> PathBuf {
        if !self.has_set {
            return self.worktree_path.clone();
        }
        self.working_copies
            .iter()
            .find(|copy| copy.repo_id == self.repo_id)
            .map_or_else(
                || self.worktree_path.clone(),
                |copy| self.worktree_path.join(&copy.name),
            )
    }
}

/// An agent program: what an agent runs as.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AgentProgram {
    #[default]
    ClaudeCode,
    Agy,
    Codex,
}

impl AgentProgram {
    /// Every program, in the order they are listed.
    pub const ALL: [AgentProgram; 3] = [
        AgentProgram::ClaudeCode,
        AgentProgram::Agy,
        AgentProgram::Codex,
    ];

    /// "Claude Code", "agy", "Codex": every text a person reads; equal to its plugin's `name`.
    pub fn name(self) -> &'static str {
        match self {
            AgentProgram::ClaudeCode => "Claude Code",
            AgentProgram::Agy => "agy",
            AgentProgram::Codex => "Codex",
        }
    }

    /// "claude_code", "agy", "codex": the adapter a binding names, and the wire word.
    pub fn adapter(self) -> &'static str {
        match self {
            AgentProgram::ClaudeCode => "claude_code",
            AgentProgram::Agy => "agy",
            AgentProgram::Codex => "codex",
        }
    }

    /// The program whose adapter is `adapter`, matched exactly.
    pub fn from_adapter(adapter: &str) -> Option<AgentProgram> {
        Self::ALL.into_iter().find(|p| p.adapter() == adapter)
    }
}

/// How much effort a program is asked to spend on a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    /// Every effort, from least to most.
    pub const ALL: [Effort; 5] = [
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::Xhigh,
        Effort::Max,
    ];

    /// "low", "medium", "high", "xhigh", "max": what `--effort` is given.
    pub fn word(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// What a turn of the person's may do: answer, write a plan, or work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TurnMode {
    /// Answers without changing files.
    Ask,
    /// Writes a plan without changing files.
    Plan,
    /// Works in the agent's folder.
    #[default]
    Agent,
}

impl TurnMode {
    /// Every mode, in the order the composer lists them.
    pub const ALL: [TurnMode; 3] = [TurnMode::Ask, TurnMode::Plan, TurnMode::Agent];

    /// "ask", "plan", "agent": the word on the wire, and the one a log may hold.
    pub fn word(self) -> &'static str {
        match self {
            TurnMode::Ask => "ask",
            TurnMode::Plan => "plan",
            TurnMode::Agent => "agent",
        }
    }

    /// The mode whose word is `word`, matched exactly; `None` for a word this
    /// build does not know.
    pub fn from_word(word: &str) -> Option<TurnMode> {
        Self::ALL.into_iter().find(|m| m.word() == word)
    }
}

/// Where an agent's work is kept apart from the others' and from the
/// repository's own checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    /// The repository's own folder, for a repository without source control.
    Folder,
    /// A git worktree of the repository.
    #[default]
    Worktree,
    /// A clone of the repository in a volume of its own, worked on in a
    /// container.
    Container,
}

impl Isolation {
    /// Every isolation, in the order the daemon lists them.
    pub const ALL: [Isolation; 3] = [Isolation::Folder, Isolation::Worktree, Isolation::Container];

    /// "folder", "worktree", "container": the word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            Isolation::Folder => "folder",
            Isolation::Worktree => "worktree",
            Isolation::Container => "container",
        }
    }
}

/// What a default isolation of `folder` is refused with.
pub const INVALID_ISOLATION: &str = "A folder is for a repository without source control.";

/// `AgentRole::is_model_name`: 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-`.
pub fn is_model_name(text: &str) -> bool {
    helmsmith_plugin_protocol::AgentRole::is_model_name(text)
}

/// What a model that is not a model name ([`is_model_name`]) is refused with.
pub const INVALID_MODEL: &str =
    "A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.";

/// What a thinking level for an agent whose program lists none is refused
/// with (400 `effort_unsupported`).
pub const EFFORT_UNSUPPORTED: &str = "This agent's program has no thinking levels.";

/// What a mode the agent's program does not offer is refused with
/// (400 `mode_unsupported`).
pub const MODE_UNSUPPORTED: &str = "Claude Code is the only program with Ask and Plan.";

/// What Ask or Plan for an agent in a Strands Box is refused with
/// (409 `mode_unavailable`).
pub const MODE_UNAVAILABLE: &str =
    "Ask and Plan are not available for an agent in a Strands Box yet.";

/// The daemon's line in the chat after an Ask or Plan turn that signed in
/// another way than the agent's Agent turns: a `notice` part of the daemon's
/// own, never a reply.
pub const KEY_SOURCE_NOTICE: &str = "This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.";

/// The daemon's line in the chat after an Ask or Plan turn that found no
/// sign-in at all, whether or not the agent's Agent turns found one: the
/// reason alone, which is [`KEY_SOURCE_NOTICE`]'s second sentence. A
/// `notice` part of the daemon's own, never a reply.
pub const SETTINGS_KEY_NOTICE: &str = "Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.";

/// The most bytes of a `repository` (a record's identity of its repository)
/// the daemon's match route reads.
pub const MAX_REPOSITORY_BYTES: usize = 4096;
/// The most bytes of a branch name the daemon reads from a record: the match
/// route's `branch`, and the local branch an agent is started from.
pub const MAX_BRANCH_BYTES: usize = 1024;

/// Hex digits of the intent id appended to an intent branch name that is taken.
pub const BRANCH_SUFFIX_HEX: usize = 6;

/// The most bytes of `clone_from` the daemon reads.
pub const MAX_CLONE_SOURCE_BYTES: usize = 2048;

/// What `GET /v1/repos/match` answers: which source repository a record's
/// repository is, and whether it has the record's branch here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoMatch {
    /// The source repository whose `origin` names the identity (Decision 4).
    pub repo_id: Option<RepoId>,
    /// It has `refs/heads/<branch>`, a valid branch name.
    pub branch_exists: bool,
}

/// Body of `POST /v1/repos`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AddRepoRequest {
    pub path: PathBuf,
    /// Absent or `null`: `none`, a plain folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_control: Option<AddSourceControl>,
    /// The https address to clone from: required by `clone`, refused with any other choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_from: Option<String>,
}

/// What `PATCH /v1/repos/{id}` switches a repository to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SwitchSourceControl {
    None,
    Git,
}

/// Body of `PATCH /v1/repos/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetSourceControlRequest {
    pub source_control: SwitchSourceControl,
}

/// Body of `POST /v1/agents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreateAgentRequest {
    pub repo_id: RepoId,
    /// The local branch the agent's new branch is cut from; absent or
    /// `null`: the repository's default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The agent program the agent runs as; absent or `null`: the runtime's
    /// default program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<AgentProgram>,
    /// `folder`, `worktree` or `container`; absent or `null`: a plain
    /// repository's agent works in its folder, one from a `base` in a
    /// worktree, any other the runtime's default isolation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<Isolation>,
    /// `strands_box`, `docker_sandboxes` or `none`; absent or `null`: the
    /// runtime's default sandbox, which a container agent does not take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<SandboxChoice>,
}

/// Body of `POST /v1/agents/{id}/messages` and `POST /v1/agents/{id}/chat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SendMessageRequest {
    pub text: String,
    /// The turn's mode; absent or `null`: `agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<TurnMode>,
}

/// Body of `PATCH /v1/agents/{id}`: the agent's own model and thinking
/// level, which its turns use over the runtime's. A member left out keeps
/// what is stored, `null` returns the agent to the runtime's, and a value
/// sets it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub effort: Option<Option<Effort>>,
}

/// `Some` of whatever the key holds, `null` included, so that a key that is
/// there reads apart from one left out (`default`).
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// Body of `POST /v1/agents/{id}/close`; an empty body is `{}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CloseAgentRequest {
    /// Close a container agent whose work was not delivered, removing that work.
    #[serde(default)]
    pub discard_undelivered: bool,
}

/// Query parameters for `GET /v1/repos/match`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoMatchQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// Query parameters for `GET /v1/agents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListAgentsQuery {
    #[serde(default)]
    pub include_closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Default limit for `GET /v1/agents/{id}/messages`.
pub const DEFAULT_MESSAGE_PAGE_LIMIT: u32 = 200;

fn default_message_page_limit() -> u32 {
    DEFAULT_MESSAGE_PAGE_LIMIT
}

/// Query parameters for `GET /v1/agents/{id}/messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListMessagesQuery {
    #[serde(default)]
    pub after: u64,
    #[serde(default = "default_message_page_limit")]
    pub limit: u32,
}

impl Default for ListMessagesQuery {
    fn default() -> Self {
        Self {
            after: 0,
            limit: DEFAULT_MESSAGE_PAGE_LIMIT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

/// One row of an agent's chat. Its schema is written by hand, so that it
/// ties each `kind` to its part's shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: MessageId,
    pub agent_id: AgentId,
    pub seq: u64,
    pub role: Role,
    pub text: String,
    pub created_at: DateTime<Utc>,
    /// The mode the person sent the message in; on the person's messages
    /// only. `None` on a message stored before modes, which ran as `agent`.
    #[serde(default)]
    pub mode: Option<TurnMode>,
    /// What the message is; `None` for a row stored before parts.
    #[serde(default)]
    pub kind: Option<PartKind>,
    /// Its part, for every kind but `text`: folded in lists and events,
    /// whole from the route of one message. Read it typed with
    /// [`ChatMessage::decoded_part`].
    #[serde(default)]
    pub part: Option<serde_json::Value>,
    /// The part may still change: a running tool call, or the to-do list or
    /// an artifact of a running turn.
    #[serde(default)]
    pub open: bool,
    /// The part's revision: 0 when it is stored, one more with each change.
    #[serde(default)]
    pub rev: u64,
    /// When the part last changed.
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
    /// Brought in from the agent's CLI.
    #[serde(default)]
    pub from_cli: bool,
}

/// `ChatMessage`'s schema: its fields as a derive would write them, and one
/// `if`/`then` per written kind that ties `part` to that kind's shape. A row
/// with no kind (stored before parts, or a bare tool line) matches no `if`,
/// so its `part` is free. A schemars transform could not do this: it gets
/// the finished schema and no generator to register the parts' shapes in.
#[cfg(feature = "schema")]
mod chat_message_schema {
    use std::borrow::Cow;

    use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
    use serde_json::{json, Map, Value};

    use super::{ChatMessage, Role, TurnMode};
    use crate::ids::{AgentId, MessageId};
    use crate::parts::{
        Approval, Ask, Notice, PartKind, PlanPart, ResourceLink, StepPart, TaskPart, Thought,
        TodoList, ToolCall,
    };

    /// The shape of the part a message of `kind` holds: JSON `null` for a
    /// text, which has none; `None` for `Unknown`, which is never written.
    fn part_schema(kind: PartKind, generator: &mut SchemaGenerator) -> Option<Schema> {
        Some(match kind {
            PartKind::Text => json_schema!({"type": "null"}),
            PartKind::Thought => generator.subschema_for::<Thought>(),
            PartKind::ToolCall => generator.subschema_for::<ToolCall>(),
            PartKind::Plan => generator.subschema_for::<PlanPart>(),
            PartKind::Todo => generator.subschema_for::<TodoList>(),
            PartKind::Artifact => generator.subschema_for::<ResourceLink>(),
            PartKind::Notice => generator.subschema_for::<Notice>(),
            PartKind::Approval => generator.subschema_for::<Approval>(),
            PartKind::Ask => generator.subschema_for::<Ask>(),
            PartKind::Step => generator.subschema_for::<StepPart>(),
            PartKind::Task => generator.subschema_for::<TaskPart>(),
            PartKind::Unknown => return None,
        })
    }

    /// An optional field's schema as a derive writes it: the type or null.
    fn nullable(schema: Schema) -> Value {
        json!({"anyOf": [schema, {"type": "null"}]})
    }

    /// `schema` with a default and a description.
    fn described(mut schema: Value, default: Value, description: &str) -> Value {
        if let Some(object) = schema.as_object_mut() {
            object.insert("default".to_owned(), default);
            object.insert("description".to_owned(), json!(description));
        }
        schema
    }

    impl JsonSchema for ChatMessage {
        fn schema_name() -> Cow<'static, str> {
            "ChatMessage".into()
        }

        fn schema_id() -> Cow<'static, str> {
            concat!(module_path!(), "::ChatMessage").into()
        }

        fn json_schema(generator: &mut SchemaGenerator) -> Schema {
            let mut properties = Map::new();
            properties.insert("id".into(), generator.subschema_for::<MessageId>().into());
            properties.insert(
                "agent_id".into(),
                generator.subschema_for::<AgentId>().into(),
            );
            properties.insert(
                "seq".into(),
                json!({"type": "integer", "format": "uint64", "minimum": 0}),
            );
            properties.insert("role".into(), generator.subschema_for::<Role>().into());
            properties.insert("text".into(), json!({"type": "string"}));
            properties.insert(
                "created_at".into(),
                json!({"type": "string", "format": "date-time"}),
            );
            properties.insert(
                "mode".into(),
                described(
                    nullable(generator.subschema_for::<TurnMode>()),
                    Value::Null,
                    "The mode the person sent the message in; on the person's messages\nonly. `None` on a message stored before modes, which ran as `agent`.",
                ),
            );
            properties.insert(
                "kind".into(),
                described(
                    nullable(generator.subschema_for::<PartKind>()),
                    Value::Null,
                    "What the message is; `None` for a row stored before parts.",
                ),
            );
            properties.insert(
                "part".into(),
                described(
                    json!({}),
                    Value::Null,
                    "Its part, for every kind but `text`: folded in lists and events,\nwhole from the route of one message. Read it typed with\n[`ChatMessage::decoded_part`].",
                ),
            );
            properties.insert(
                "open".into(),
                described(
                    json!({"type": "boolean"}),
                    json!(false),
                    "The part may still change: a running tool call, or the to-do list or\nan artifact of a running turn.",
                ),
            );
            properties.insert(
                "rev".into(),
                described(
                    json!({"type": "integer", "format": "uint64", "minimum": 0}),
                    json!(0),
                    "The part's revision: 0 when it is stored, one more with each change.",
                ),
            );
            properties.insert(
                "updated_at".into(),
                described(
                    json!({"type": ["string", "null"], "format": "date-time"}),
                    Value::Null,
                    "When the part last changed.",
                ),
            );
            properties.insert(
                "from_cli".into(),
                described(
                    json!({"type": "boolean"}),
                    json!(false),
                    "Brought in from the agent's CLI.",
                ),
            );
            let mut each_kind = Vec::new();
            for kind in PartKind::ALL {
                if let Some(part) = part_schema(kind, generator) {
                    each_kind.push(json!({
                        "if": {"properties": {"kind": {"const": kind.as_str()}}, "required": ["kind"]},
                        "then": {"properties": {"part": part}},
                    }));
                }
            }
            json_schema!({
                "type": "object",
                "description": "One row of an agent's chat. Its schema is written by hand, so that it\nties each `kind` to its part's shape.",
                "properties": properties,
                "required": ["id", "agent_id", "seq", "role", "text", "created_at"],
                "allOf": each_kind,
            })
        }
    }
}

impl ChatMessage {
    /// The part, typed by the message's kind; `None` when the message has no
    /// kind or no part.
    pub fn decoded_part(&self) -> Option<Result<Part, PartError>> {
        let kind = self.kind?;
        let part = self.part.clone()?;
        Some(Part::from_value(kind, part))
    }
}

/// First name in `pool` not in `open`. When all are taken, appends ` 2`,
/// ` 3`, ... at the first suffix level that has a free name.
pub fn next_agent_name(pool: &[&str], open: &HashSet<String>) -> String {
    for level in 1u32.. {
        for base in pool {
            let name = if level == 1 {
                (*base).to_string()
            } else {
                format!("{base} {level}")
            };
            if !open.contains(&name) {
                return name;
            }
        }
    }
    unreachable!("an empty pool is a caller bug")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::palette;
    use crate::sandbox::BoxPolicy;
    use serde_json::{json, Value};
    use std::collections::HashSet;

    fn open(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn isolation_has_three_words_and_worktree_is_the_default() {
        assert_eq!(Isolation::default(), Isolation::Worktree);
        assert_eq!(
            Isolation::ALL.map(Isolation::word),
            ["folder", "worktree", "container"]
        );
        for isolation in Isolation::ALL {
            assert_eq!(serde_json::to_value(isolation).unwrap(), isolation.word());
            assert_eq!(
                serde_json::from_value::<Isolation>(isolation.word().into()).unwrap(),
                isolation
            );
        }
        assert!(serde_json::from_value::<Isolation>("sandbox".into()).is_err());
        assert_eq!(
            INVALID_ISOLATION,
            "A folder is for a repository without source control."
        );
    }

    #[test]
    fn next_agent_name_takes_first_unused() {
        assert_eq!(
            next_agent_name(&PLANETS, &open(&["Mercury", "Venus"])),
            "Earth"
        );
    }

    #[test]
    fn next_agent_name_fills_gaps() {
        assert_eq!(next_agent_name(&PLANETS, &open(&["Venus"])), "Mercury");
    }

    #[test]
    fn next_agent_name_exhausted_appends_suffix() {
        assert_eq!(next_agent_name(&PLANETS, &open(&PLANETS)), "Mercury 2");
        let mut names = open(&PLANETS);
        names.insert("Mercury 2".into());
        assert_eq!(next_agent_name(&PLANETS, &names), "Venus 2");
    }

    #[test]
    fn agent_serde_round_trip() {
        let agent = Agent {
            id: AgentId::new(),
            name: "Earth".into(),
            color: palette()[0],
            repo_id: RepoId::new(),
            worktree_path: "/tmp/wt".into(),
            branch: Some("agent/earth".into()),
            harness_session_id: Some("s1".into()),
            state: AgentState::Working,
            created_at: chrono::Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: Isolation::Worktree,
            delivery: None,
            sandbox: None,
            model: None,
            effort: None,
            work_session_id: None,
            working_copies: Vec::new(),
            has_set: false,
            in_cli: None,
            role: None,
        };
        let json = serde_json::to_string(&agent).unwrap();
        assert!(json.contains("\"working\""));
        let back: Agent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, agent);
    }

    fn repo(source_control: Option<SourceControl>) -> Repo {
        Repo {
            id: RepoId::new(),
            path: "/r".into(),
            source_control,
            created_at: chrono::Utc::now(),
        }
    }

    fn agent(branch: Option<&str>) -> Agent {
        Agent {
            id: AgentId::new(),
            name: "Earth".into(),
            color: palette()[0],
            repo_id: RepoId::new(),
            worktree_path: "/r".into(),
            branch: branch.map(Into::into),
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: chrono::Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: if branch.is_some() {
                Isolation::Worktree
            } else {
                Isolation::Folder
            },
            delivery: None,
            sandbox: None,
            model: None,
            effort: None,
            work_session_id: None,
            working_copies: Vec::new(),
            has_set: false,
            in_cli: None,
            role: None,
        }
    }

    #[test]
    fn works_on_host_for_every_isolation_and_sandbox() {
        let ds = Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        });
        let sb = Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        });
        for (isolation, sandbox, on_host) in [
            (Isolation::Folder, None, true),
            (Isolation::Worktree, None, true),
            (Isolation::Container, None, false),
            (Isolation::Folder, sb, true),
            (Isolation::Worktree, sb, true),
            (Isolation::Folder, ds, true),
            (Isolation::Worktree, ds, false),
        ] {
            let agent = Agent {
                isolation,
                sandbox,
                ..agent(Some("agent/earth"))
            };
            assert_eq!(agent.works_on_host(), on_host, "{isolation:?} {sandbox:?}");
        }
    }

    #[test]
    fn folder_is_readable_is_false_in_a_container_and_in_a_sandbox_but_a_strands_box_set() {
        let ds = Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        });
        let sb = Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        });
        for (isolation, sandbox, has_set, readable) in [
            (Isolation::Folder, None, false, true),
            (Isolation::Worktree, None, false, true),
            (Isolation::Worktree, None, true, true),
            (Isolation::Container, None, false, false),
            (Isolation::Container, None, true, false),
            (Isolation::Worktree, ds, false, false),
            (Isolation::Worktree, ds, true, false),
            (Isolation::Folder, ds, false, false),
            (Isolation::Worktree, sb, false, false),
            (Isolation::Folder, sb, false, false),
            (Isolation::Folder, sb, true, false),
            // A Strands Box worktree agent with a set: its copies are on this computer, and
            // the daemon reads them guarded.
            (Isolation::Worktree, sb, true, true),
        ] {
            let agent = Agent {
                isolation,
                sandbox,
                has_set,
                ..agent(Some("agent/earth"))
            };
            assert_eq!(
                agent.folder_is_readable(),
                readable,
                "{isolation:?} {sandbox:?} {has_set}"
            );
        }
    }

    #[test]
    fn a_terminal_applies_only_with_no_container_and_no_sandbox() {
        let ds = Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        });
        let sb = Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        });
        for (isolation, sandbox, has_set, applies) in [
            (Isolation::Worktree, None, false, true),
            (Isolation::Worktree, None, true, true),
            (Isolation::Folder, None, false, true),
            (Isolation::Container, None, false, false),
            (Isolation::Worktree, ds, false, false),
            (Isolation::Folder, sb, false, false),
            (Isolation::Worktree, sb, false, false),
            // Its folder is read, but a shell in it would run what the
            // sandboxed agent wrote.
            (Isolation::Worktree, sb, true, false),
        ] {
            let agent = Agent {
                isolation,
                sandbox,
                has_set,
                ..agent(Some("agent/earth"))
            };
            assert_eq!(
                agent.terminal_applies(),
                applies,
                "{isolation:?} {sandbox:?} {has_set}"
            );
        }
    }

    #[test]
    fn an_agent_s_sandbox_is_the_designs_json_and_null_by_default() {
        let agent = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            }),
            ..agent(Some("agent/earth"))
        };
        assert_eq!(
            serde_json::to_value(&agent).unwrap()["sandbox"],
            json!({"provider": "strands_box", "policy": "scoped"})
        );
        let ds = AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        };
        assert_eq!(
            serde_json::to_value(ds).unwrap(),
            json!({"provider": "docker_sandboxes", "policy": null})
        );
        let mut older = serde_json::to_value(agent.clone()).unwrap();
        older.as_object_mut().unwrap().remove("sandbox");
        assert_eq!(
            serde_json::from_value::<Agent>(older).unwrap().sandbox,
            None
        );
        // A member a later build adds is read past, and a policy may be left out.
        let later: AgentSandbox =
            serde_json::from_value(json!({"provider": "docker_sandboxes", "x": 1})).unwrap();
        assert_eq!(later, ds);
    }

    #[test]
    fn an_agent_from_before_isolation_reads_worktree_and_no_delivery() {
        let sent = serde_json::to_value(agent(Some("agent/earth"))).unwrap();
        assert_eq!(
            (sent["isolation"].clone(), sent["delivery"].clone()),
            (json!("worktree"), json!(null))
        );
        let mut old = sent.clone();
        let members = old.as_object_mut().unwrap();
        members.remove("isolation");
        members.remove("delivery");
        let back: Agent = serde_json::from_value(old).unwrap();
        assert_eq!((back.isolation, back.delivery), (Isolation::Worktree, None));
    }

    #[test]
    fn a_new_agent_request_without_an_isolation_reads_none_and_writes_none() {
        let repo_id = RepoId::new();
        let sent = json!({"repo_id": repo_id});
        let request: CreateAgentRequest = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(request.isolation, None);
        assert_eq!(serde_json::to_value(&request).unwrap(), sent);
        let asked: CreateAgentRequest =
            serde_json::from_value(json!({"repo_id": repo_id, "isolation": "container"})).unwrap();
        assert_eq!(asked.isolation, Some(Isolation::Container));
        assert_eq!(
            serde_json::to_value(&asked).unwrap()["isolation"],
            json!("container")
        );
        let null: CreateAgentRequest =
            serde_json::from_value(json!({"repo_id": repo_id, "isolation": null})).unwrap();
        assert_eq!(null.isolation, None);
        assert!(serde_json::from_value::<CreateAgentRequest>(
            json!({"repo_id": repo_id, "isolation": "sideways"})
        )
        .is_err());
    }

    #[test]
    fn a_delivery_is_the_designs_json() {
        let delivery = Delivery {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            branch: "agent/mercury-1a2b3c4d".into(),
            remote: "https://github.com/octo/alpha".into(),
            at: "2026-12-03T10:00:00Z".parse().unwrap(),
        };
        let wire = json!({"commit": "0123456789abcdef0123456789abcdef01234567", "branch": "agent/mercury-1a2b3c4d",
                          "remote": "https://github.com/octo/alpha", "at": "2026-12-03T10:00:00Z"});
        assert_eq!(serde_json::to_value(&delivery).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Delivery>(wire).unwrap(), delivery);
    }

    #[test]
    fn a_deliver_answer_reads_without_its_optional_members() {
        let answer = DeliverAnswer {
            agent: agent(Some("agent/earth")),
            branch: "agent/earth".into(),
            base: "main".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            remote: "https://github.com/octo/alpha".into(),
            compare_url: Some(
                "https://github.com/octo/alpha/compare/main...agent/earth?expand=1".into(),
            ),
            uncommitted: true,
        };
        let wire = serde_json::to_value(&answer).unwrap();
        assert_eq!(wire["compare_url"], json!(answer.compare_url));
        assert_eq!(wire["uncommitted"], json!(true));
        assert_eq!(
            serde_json::from_value::<DeliverAnswer>(wire.clone()).unwrap(),
            answer
        );
        let mut bare = wire;
        let members = bare.as_object_mut().unwrap();
        members.remove("compare_url");
        members.remove("uncommitted");
        let back: DeliverAnswer = serde_json::from_value(bare).unwrap();
        assert_eq!((back.compare_url, back.uncommitted), (None, false));
    }

    #[test]
    fn a_repository_says_its_source_control_on_the_wire() {
        let plain = repo(None);
        let git = repo(Some(SourceControl::Git {
            default_branch: "main".into(),
        }));
        assert_eq!(
            serde_json::to_value(&plain).unwrap()["source_control"],
            Value::Null
        );
        assert_eq!(
            serde_json::to_value(&git).unwrap()["source_control"],
            json!({"git": {"default_branch": "main"}})
        );
        assert_eq!((plain.default_branch(), plain.is_plain()), (None, true));
        assert_eq!(
            (git.default_branch(), git.is_plain()),
            (Some("main"), false)
        );
        for r in [plain, git] {
            let back: Repo = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
            assert_eq!(back, r);
        }
    }

    #[test]
    fn the_add_choices_are_spelled_on_the_wire() {
        let spelled: Vec<Value> = [
            AddSourceControl::None,
            AddSourceControl::Git,
            AddSourceControl::NewGit,
            AddSourceControl::Clone,
        ]
        .iter()
        .map(|c| serde_json::to_value(c).unwrap())
        .collect();
        assert_eq!(
            spelled,
            [
                json!("none"),
                json!("git"),
                json!("new_git"),
                json!("clone")
            ]
        );
        assert_eq!(AddSourceControl::default(), AddSourceControl::None);
    }

    #[test]
    fn a_clone_request_carries_its_address_and_others_leave_it_out() {
        let clone: AddRepoRequest = serde_json::from_value(json!({
            "path": "/path/to/alpha", "source_control": "clone",
            "clone_from": "https://git.example.com/octo/alpha.git" }))
        .unwrap();
        assert_eq!(
            clone.clone_from.as_deref(),
            Some("https://git.example.com/octo/alpha.git")
        );
        let plain = AddRepoRequest {
            path: "/path/to/alpha".into(),
            source_control: Some(AddSourceControl::Git),
            clone_from: None,
        };
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({ "path": "/path/to/alpha", "source_control": "git" })
        );
    }

    #[test]
    fn an_agent_that_works_in_place_has_no_branch() {
        let json = serde_json::to_value(agent(None)).unwrap();
        assert_eq!(json["branch"], Value::Null);
        assert_eq!(serde_json::from_value::<Agent>(json).unwrap().branch, None);
        assert!(agent(None).works_in_place() && !agent(Some("agent/x")).works_in_place());
    }

    #[test]
    fn a_match_names_its_repository_and_says_whether_the_branch_is_there() {
        let id = RepoId::new();
        let found = RepoMatch {
            repo_id: Some(id),
            branch_exists: true,
        };
        let none = RepoMatch {
            repo_id: None,
            branch_exists: false,
        };
        assert_eq!(
            serde_json::to_value(&found).unwrap(),
            json!({"repo_id": id, "branch_exists": true})
        );
        assert_eq!(
            serde_json::to_value(&none).unwrap(),
            json!({"repo_id": null, "branch_exists": false})
        );
        for m in [found, none] {
            let back: RepoMatch =
                serde_json::from_value(serde_json::to_value(&m).unwrap()).unwrap();
            assert_eq!(back, m);
        }
    }

    #[test]
    fn a_program_has_one_name_one_adapter_and_one_wire_word() {
        let rows = [
            (AgentProgram::ClaudeCode, "Claude Code", "claude_code"),
            (AgentProgram::Agy, "agy", "agy"),
            (AgentProgram::Codex, "Codex", "codex"),
        ];
        assert_eq!(AgentProgram::ALL, rows.map(|r| r.0));
        for (program, name, word) in rows {
            assert_eq!((program.name(), program.adapter()), (name, word));
            assert_eq!(serde_json::to_value(program).unwrap(), json!(word));
            assert_eq!(AgentProgram::from_adapter(word), Some(program));
        }
        for unknown in ["", "Claude_code", "claude-code", "copilot"] {
            assert_eq!(AgentProgram::from_adapter(unknown), None, "{unknown}");
        }
        assert_eq!(AgentProgram::default(), AgentProgram::ClaudeCode);
        let words: Vec<&str> = [
            Effort::Low,
            Effort::Medium,
            Effort::High,
            Effort::Xhigh,
            Effort::Max,
        ]
        .map(Effort::word)
        .to_vec();
        assert_eq!(words, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(serde_json::to_value(Effort::Xhigh).unwrap(), json!("xhigh"));
    }

    #[test]
    fn a_model_is_the_agent_role_s_model_name() {
        for ok in [
            "opus",
            "gemini-4-carbon-low",
            "claude-sonnet-5-5[1m]",
            "a/b:c@d.e_f",
        ] {
            assert!(is_model_name(ok), "{ok}");
        }
        for bad in ["", "-x", "with space", "modèle", &"m".repeat(101)] {
            assert!(!is_model_name(bad), "{bad}");
        }
    }

    #[test]
    fn an_agent_stored_without_a_program_is_a_claude_code_agent() {
        let mut json = serde_json::to_value(agent(Some("feature"))).unwrap();
        assert_eq!(json["program"], "claude_code");
        json.as_object_mut().unwrap().remove("program");
        let read: Agent = serde_json::from_value(json).unwrap();
        assert_eq!(read.program, AgentProgram::ClaudeCode);
    }

    #[test]
    fn agent_without_intent_id_still_deserializes() {
        let json = r#"{"id":"6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10","name":"Mercury","color":{"l":0.5,"c":0.25,"h":180.0},"repo_id":"2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35","worktree_path":"/tmp/wt","branch":"b","harness_session_id":null,"state":"idle","created_at":"2026-11-24T09:00:00Z","closed_at":null}"#;
        let agent: Agent = serde_json::from_str(json).unwrap();
        assert_eq!(agent.intent_id, None);
        assert_eq!(agent.model, None, "an absent model is the runtime's");
        assert_eq!(agent.effort, None, "an absent effort is the runtime's");
    }

    #[test]
    fn an_agent_patch_keeps_absent_and_null_apart_both_ways() {
        let cases = [
            (AgentPatch::default(), json!({})),
            (
                AgentPatch {
                    model: Some(None),
                    effort: None,
                },
                json!({ "model": null }),
            ),
            (
                AgentPatch {
                    model: None,
                    effort: Some(None),
                },
                json!({ "effort": null }),
            ),
            (
                AgentPatch {
                    model: Some(Some("sonnet".into())),
                    effort: Some(Some(Effort::High)),
                },
                json!({ "model": "sonnet", "effort": "high" }),
            ),
        ];
        for (patch, wire) in cases {
            assert_eq!(serde_json::to_value(&patch).unwrap(), wire, "written");
            assert_eq!(
                serde_json::from_value::<AgentPatch>(wire.clone()).unwrap(),
                patch,
                "read: {wire}"
            );
        }
    }

    #[test]
    fn an_empty_close_body_is_the_default_and_a_discard_is_read() {
        let empty: CloseAgentRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, CloseAgentRequest::default());
        assert!(!empty.discard_undelivered);
        let told: CloseAgentRequest =
            serde_json::from_str(r#"{"discard_undelivered":true}"#).unwrap();
        assert!(told.discard_undelivered);
        assert!(
            serde_json::from_str::<CloseAgentRequest>(r#"{"discard_undelivered":"yes"}"#).is_err()
        );
    }

    #[test]
    fn a_message_from_an_older_daemon_reads_as_a_row_with_no_part() {
        let json = format!(
            r#"{{"id":"{}","agent_id":"{}","seq":3,"role":"tool","text":"Bash: ls","created_at":"2026-12-10T10:00:00Z"}}"#,
            MessageId::new(),
            AgentId::new()
        );
        let m: ChatMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(
            (m.kind, m.part, m.open, m.rev, m.updated_at),
            (None, None, false, 0, None)
        );
    }

    #[test]
    fn a_turn_mode_is_its_word_on_the_wire() {
        assert_eq!(
            TurnMode::ALL,
            [TurnMode::Ask, TurnMode::Plan, TurnMode::Agent]
        );
        for (mode, word) in TurnMode::ALL.into_iter().zip(["ask", "plan", "agent"]) {
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(word));
            assert_eq!(
                serde_json::from_value::<TurnMode>(json!(word)).unwrap(),
                mode
            );
            assert_eq!(mode.word(), word);
            assert_eq!(TurnMode::from_word(word), Some(mode));
        }
        assert_eq!(TurnMode::default(), TurnMode::Agent);
        for unknown in ["review", "", "Ask", "agent "] {
            assert_eq!(TurnMode::from_word(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn the_settings_key_line_is_the_key_source_notice_s_reason() {
        assert_eq!(
            KEY_SOURCE_NOTICE,
            format!(
                "This turn signed in another way than this agent's Agent turns. {SETTINGS_KEY_NOTICE}"
            )
        );
    }

    #[test]
    fn a_message_body_without_a_mode_is_agent_s() {
        let plain: SendMessageRequest = serde_json::from_str(r#"{"text":"hi"}"#).unwrap();
        assert_eq!(plain.mode, None);
        let none = SendMessageRequest {
            text: "hi".into(),
            mode: None,
        };
        assert_eq!(serde_json::to_string(&none).unwrap(), r#"{"text":"hi"}"#);
        let ask = SendMessageRequest {
            text: "hi".into(),
            mode: Some(TurnMode::Ask),
        };
        assert_eq!(
            serde_json::to_string(&ask).unwrap(),
            r#"{"text":"hi","mode":"ask"}"#
        );
        let plan: SendMessageRequest =
            serde_json::from_str(r#"{"text":"hi","mode":"plan"}"#).unwrap();
        assert_eq!(plan.mode, Some(TurnMode::Plan));
        assert!(
            serde_json::from_str::<SendMessageRequest>(r#"{"text":"hi","mode":"review"}"#).is_err()
        );
    }

    #[test]
    fn a_message_s_part_is_decoded_by_its_kind() {
        // A tool row with the JSON of a tool call.
        let message = ChatMessage {
            id: MessageId::new(),
            agent_id: AgentId::new(),
            seq: 4,
            role: Role::Tool,
            text: "Bash: cargo test".into(),
            created_at: Utc::now(),
            mode: None,
            kind: Some(PartKind::ToolCall),
            part: Some(json!({
                "toolCallId": "toolu_01", "title": "cargo test", "kind": "execute",
                "status": "in_progress", "content": [], "locations": [],
                "_meta": {"tool": "Bash", "more": false}
            })),
            open: true,
            rev: 1,
            updated_at: Some(Utc::now()),
            from_cli: false,
        };
        assert!(matches!(
            message.decoded_part(),
            Some(Ok(Part::ToolCall(_)))
        ));
        // A row stored before parts has no kind: whatever it holds, no part
        // is read from it.
        let no_kind = ChatMessage {
            kind: None,
            ..message.clone()
        };
        assert_eq!(no_kind.decoded_part(), None);
        // A text row has no part.
        let text_row = ChatMessage {
            role: Role::Assistant,
            text: "Done.".into(),
            kind: Some(PartKind::Text),
            part: None,
            open: false,
            rev: 0,
            updated_at: None,
            ..message
        };
        assert_eq!(text_row.decoded_part(), None);
        // A text row that holds a part anyway reads as an error, never as a
        // part.
        let text_with_part = ChatMessage {
            part: Some(json!({"title": "cargo test"})),
            ..text_row
        };
        assert_eq!(
            text_with_part.decoded_part(),
            Some(Err(PartError::TextHasNoPart))
        );
    }

    #[test]
    fn a_message_and_a_program_status_read_without_the_new_fields() {
        let message: ChatMessage = serde_json::from_str(
            r#"{"id":"0b4f6c2e-7a19-4d83-9e5a-1c6d8f2b3a47","agent_id":"5e2a9d71-3c48-4f06-8b1e-9a7c4d2f6e15","seq":3,"role":"user","text":"hi","created_at":"2026-11-24T09:30:00Z"}"#,
        )
        .unwrap();
        assert_eq!(
            (message.seq, message.role, message.mode),
            (3, Role::User, None)
        );
        assert_eq!(message.text, "hi");

        let status = serde_json::from_str::<crate::program::ProgramStatus>(
            r#"{"program":"agy","plugin_id":"agy","name":"agy","command":"agy","state":"ok",
                "path":"/path/to/agy","version":"1.5.18","minimum":"1.5.18","installable":true,
                "install_url":null,"message":null,"checked_at":null,"hold":null}"#,
        );
        assert_eq!(
            status
                .map(|s| (s.program, s.modes))
                .map_err(|e| e.to_string()),
            Ok((AgentProgram::Agy, Vec::new()))
        );
    }
}
