//! The agents pane's rows and New agent's choices: an agent's state as a
//! kind, a label and a dot, its marks, and what New agent offers.

use helmsmith_protocol::agent::{AgentProgram, AgentState, Isolation};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::SandboxChoice;

use crate::desktop_model::banners::{DotFill, DotStyle, StateKind};
use crate::desktop_model::words::{NEED_REPO_TEXT, NOT_CONNECTED_TEXT};
use crate::view_models::{ProgramWarning, RowProgramVm};
use crate::workspaces::RuntimeShape;

/// The pane's kind for a daemon state. The chat-only daemon never sets
/// `Blocked`, `Waiting` or `Stopped` (they arrive with Plan 2's queue); until
/// they get kinds of their own they read as idle.
pub fn state_kind(state: AgentState) -> StateKind {
    match state {
        AgentState::Idle | AgentState::Blocked | AgentState::Waiting | AgentState::Stopped => {
            StateKind::Idle
        }
        AgentState::Working => StateKind::Working,
        AgentState::Quiet => StateKind::Quiet,
        AgentState::Done => StateKind::Done,
        AgentState::Dead => StateKind::Dead,
    }
}

/// The words a state shows as.
pub fn state_label(kind: StateKind) -> &'static str {
    match kind {
        StateKind::Idle => "idle",
        StateKind::Working => "working",
        StateKind::Quiet => "quiet",
        StateKind::Done => "done",
        StateKind::Dead => "stopped unexpectedly",
    }
}

/// The status dot of a state, its color in four: green while the agent
/// works, yellow while it waits for the person's next message, red when it
/// stopped unexpectedly, clear while idle. Each state has a fill of its own:
/// - idle: a `muted-foreground` ring;
/// - working: a solid `status-ok` dot;
/// - quiet (a turn is running but silent): the working dot, dimmed;
/// - done (it waits for the person's input): a `status-warn` dot, solid
///   below its centre and a ring above it;
/// - dead (stopped unexpectedly): a solid `status-error` dot cut across by
///   an unpainted band.
///
/// Done stays yellow until the next message starts a turn, when the daemon
/// makes the agent working. Only the red, yellow and green hues are reserved
/// for status (agent colors avoid them). An agent's own dot is
/// [`agent_dot`]: a blocked agent, idle or done while its program is held or
/// cannot run, takes the stopped one's red.
pub fn state_dot(kind: StateKind) -> DotStyle {
    let (token, fill, dimmed) = match kind {
        StateKind::Idle => ("muted-foreground", DotFill::Ring, false),
        StateKind::Working => ("status-ok", DotFill::Solid, false),
        StateKind::Quiet => ("status-ok", DotFill::Solid, true),
        StateKind::Done => ("status-warn", DotFill::Half, false),
        StateKind::Dead => ("status-error", DotFill::Split, false),
    };
    DotStyle {
        token,
        fill,
        dimmed,
    }
}

/// An agent's status dot: while `kind` is idle or done and `warning` says its
/// program is held or cannot run, the agent is blocked and its dot is the
/// stopped one's; else [`state_dot`]`(kind)`.
pub fn agent_dot(kind: StateKind, warning: Option<ProgramWarning>) -> DotStyle {
    match (kind, warning) {
        (StateKind::Idle | StateKind::Done, Some(_)) => state_dot(StateKind::Dead),
        _ => state_dot(kind),
    }
}

/// One agent as the pane shows it, in either mode.
#[derive(Clone, PartialEq)]
pub struct AgentRowVm {
    pub id: AgentId,
    pub name: String,
    /// What a compact marker shows:
    /// [`agent_initial`](crate::view_models::agent_initial) of the name.
    pub initial: String,
    pub state_label: &'static str,
    pub state_kind: StateKind,
    /// Its status dot ([`agent_dot`]): its state's, but blocked's (the
    /// stopped agent's) while it is idle or done and its program is held or
    /// cannot run.
    pub dot: DotStyle,
    /// The shape its dot is drawn in: its runtime's, while its Workspace has
    /// two or more usable runtimes; else the circle.
    pub shape: RuntimeShape,
    /// The agent color's hue in degrees, unchanged; the theme supplies the
    /// lightness and chroma.
    pub accent_hue: f32,
    pub selected: bool,
    pub has_open_tab: bool,
    /// "<name>, <program>, <state label>", then ", on <runtime>" while its
    /// Workspace has two or more usable runtimes, then ", <mark>" for each
    /// mark and ", <intent title>" when there is one: the accessibility label
    /// of the row and of the compact marker, so colliding initials are told
    /// apart.
    /// It names the program whether or not line 1 draws it, as "<program> is
    /// held" or "<program> cannot run" while it is warned of.
    pub a11y_label: String,
    /// The marks the row draws after the name
    /// ([`agent_marks`](crate::view_models::agent_marks)).
    pub marks: Vec<AgentMark>,
    /// The agent's intent's title as one clean line; `None` when the agent
    /// has no intent, the app does not have it, or its title is blank once
    /// cleaned. Line 2 shows it, else `state_label`.
    pub intent_title: Option<String>,
    /// The program's name on line 1; `None`: not drawn.
    pub program: Option<RowProgramVm>,
}

/// A program's name as an agent's row (line 1) and its chat's header draw
/// it: `"<name> (held)"` or `"<name> (cannot run)"` while `warning` says why
/// it is warned of, else the name alone.
pub fn program_text(name: &str, warning: Option<ProgramWarning>) -> String {
    match warning {
        Some(warning) => format!("{name} ({})", warning.word()),
        None => name.to_owned(),
    }
}

/// Why `program` is in `warnings` (each program held or not usable, as
/// [`RowPrograms::warnings`](crate::view_models::RowPrograms::warnings)
/// holds them), if it is: what makes an agent's or an intent's dot blocked,
/// and what a queued intent's waiting sentence says of its program, so the
/// two never disagree.
pub fn warning_kind_in(
    warnings: &[(AgentProgram, ProgramWarning, String)],
    program: AgentProgram,
) -> Option<ProgramWarning> {
    warnings
        .iter()
        .find(|(listed, _, _)| *listed == program)
        .map(|(_, kind, _)| *kind)
}

/// The intent's title is the person's own text, and the label ends with it:
/// both are shown as their length, never their words.
impl std::fmt::Debug for AgentRowVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentRowVm")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("initial", &self.initial)
            .field("state_label", &self.state_label)
            .field("state_kind", &self.state_kind)
            .field("dot", &self.dot)
            .field("shape", &self.shape)
            .field("accent_hue", &self.accent_hue)
            .field("selected", &self.selected)
            .field("has_open_tab", &self.has_open_tab)
            .field("a11y_label_len", &self.a11y_label.len())
            .field("marks", &self.marks)
            .field(
                "intent_title_len",
                &self.intent_title.as_ref().map(String::len),
            )
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

/// A mark an agent carries, drawn on its row and in the bar above its chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMark {
    /// The agent works in a container.
    Container,
    /// The agent works in Strands Box.
    StrandsBox,
    /// The agent works in Docker Sandboxes.
    DockerSandboxes,
}

impl AgentMark {
    /// The words the mark shows as.
    pub fn label(self) -> &'static str {
        match self {
            Self::Container => "Container",
            Self::StrandsBox => "Strands Box",
            Self::DockerSandboxes => "Docker Sandboxes",
        }
    }

    /// The word an element id of the mark holds.
    pub fn word(self) -> &'static str {
        match self {
            Self::Container => "container",
            Self::StrandsBox => "strands-box",
            Self::DockerSandboxes => "docker-sandboxes",
        }
    }
}

/// Whether New agent's chooser (the menu beside it) lists repository entries
/// under each program, and in what order. New agent's own click makes its
/// agent at once in [`new_agent_repo`](crate::view_models::new_agent_repo)
/// ([`new_agent_click`](crate::view_models::new_agent_click)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewAgentPlan {
    /// No repository yet: the chooser lists programs alone.
    NeedRepo,
    /// One repository and nothing else to choose: the chooser lists programs
    /// alone, each making its agent in it.
    Create(RepoId),
    /// A choice of repository, isolation or sandbox: the chooser lists the
    /// entries under each program. `repos` is the order to list them in:
    /// New agent's repository first, then the rest newest first.
    Pick { repos: Vec<RepoId> },
}

/// What a click on New agent's label does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewAgentClick {
    /// Makes an agent at once in this repository; the runtime's defaults do the rest.
    Create(RepoId),
    /// The runtime's daemon is not connected.
    NotConnected,
    /// The runtime has no repository.
    NeedRepo,
}

impl NewAgentClick {
    /// Why one click cannot make an agent: [`NOT_CONNECTED_TEXT`] or [`NEED_REPO_TEXT`]; `None` when it can.
    pub fn why_not(self) -> Option<&'static str> {
        match self {
            Self::Create(_) => None,
            Self::NotConnected => Some(NOT_CONNECTED_TEXT),
            Self::NeedRepo => Some(NEED_REPO_TEXT),
        }
    }

    /// Whether the button is drawn disabled: in the expanded pane when one click cannot make an
    /// agent; never in the compact strip, where its click says why.
    pub fn button_disabled(self, compact: bool) -> bool {
        !compact && self.why_not().is_some()
    }
}

/// One repository of a menu that chooses one: the New intent screen's, or feedback's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChoiceVm {
    pub id: RepoId,
    /// The folder's name
    /// ([`repo_title`](crate::desktop_model::words::repo_title)).
    pub title: String,
    /// The full path, shown as secondary text.
    pub path: String,
    pub preselected: bool,
}

/// One repository entry of New agent's chooser: a repository, with the isolation and the
/// sandbox the entry sends (`None`: the runtime's default).
#[derive(Clone, PartialEq, Eq)]
pub struct NewAgentEntryVm {
    pub repo: RepoId,
    pub title: String,
    pub path: String,
    pub isolation: Option<Isolation>,
    pub sandbox: Option<SandboxChoice>,
}

/// Prints everything but the repository's folder.
impl std::fmt::Debug for NewAgentEntryVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewAgentEntryVm")
            .field("repo", &self.repo)
            .field("title", &self.title)
            .field("isolation", &self.isolation)
            .field("sandbox", &self.sandbox)
            .finish_non_exhaustive()
    }
}
