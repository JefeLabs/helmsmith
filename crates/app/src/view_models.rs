//! Pure view models for the shell: what the views show, computed without
//! GPUI so it can be unit-tested.

use std::path::{Path, PathBuf};
use std::time::Duration;

use helmsmith_center_host::PixelRect;
use helmsmith_client::{ClientError, LONG_OP_TOTAL_TIMEOUT};
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, CONTAINER_CLONE_TIMEOUT,
    MAX_SET_COPIES,
};
use helmsmith_protocol::feedback::{effective_meta_repo, FeedbackSettings};
use helmsmith_protocol::hosts::RepoHost;
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::program::{ContainerEngineStatus, EngineState};
use helmsmith_protocol::sandbox::{SandboxChoice, SandboxKind, SandboxState, SandboxStatus};
use helmsmith_theme::regions::RegionColors;
use helmsmith_theme::state::{SidePaneText, ThemeChoice};
use helmsmith_theme::tokens::{Appearance, SystemPair, TextScale, ThemeSet};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::hosts_vm::repo_host_line;
use crate::link::{LinkError, LinkErrorKind, LinkFailure};
use crate::model::{Connection, ShellModel};
use crate::tabs::TabError;
use crate::update::UpdateState;
use crate::working_copies_vm::gets_a_set;
use crate::workspaces::RuntimeShape;

/// How the connection banner is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerSeverity {
    /// Connecting or reconnecting: the link keeps trying by itself.
    Warning,
    /// Something the user must act on (another daemon version runs).
    Error,
}

/// The connection banner above the center.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerVm {
    /// The headline, then any detail lines.
    pub text: String,
    pub severity: BannerSeverity,
    /// Under the text, until the next plan's buttons (W4): where the way
    /// out is.
    pub hint: Option<&'static str>,
}

/// The banner's hint when the link stopped because no daemon is installed
/// on the other machine, or the one there cannot be used (W4).
pub const NOT_INSTALLED_HINT: &str =
    "Upgrade… on this runtime's row, on the Workspaces page, puts \
                                      this app's daemon there, after asking.";
/// The banner's hint when the link stopped because the daemon on the other
/// machine is older than this app's (W4).
pub const OLDER_HINT: &str =
    "Upgrade… on this runtime's row, on the Workspaces page, replaces it, after asking.";

/// What the banner and the status bar say when a daemon of another version
/// runs: the link keeps retrying, but only quitting that daemon helps.
pub fn version_mismatch_text(running: &str, expected: &str) -> String {
    format!(
        "A different SmithAgents daemon version is running ({running}; this app needs \
         {expected}). Quit it to continue."
    )
}

/// The connection banner of the link to the runtime named `runtime` (its
/// name in a sentence at the link's start), or `None` when connected.
///
/// A version mismatch reads as its own error sentence
/// ([`version_mismatch_text`]), not as a reconnect, and a failure the link
/// does not retry ([`LinkFailure::Stopped`]) as its own sentence, an error
/// whose first line is the headline. Otherwise the first line
/// says what the link is doing, naming the daemon on the runtime; a
/// non-blank failure (the link's last connect error) follows, trimmed, on a
/// second line, as a warning.
///
/// A link stopped because the daemon on the other machine is not installed
/// or cannot be used ([`LinkErrorKind::NotInstalled`]), or is older
/// ([`LinkErrorKind::Older`]), also has a hint ([`BannerVm::hint`]): where
/// the way out is. No other banner has one.
pub fn connection_banner(
    runtime: &str,
    connection: &Connection,
    failure: Option<&LinkFailure>,
) -> Option<BannerVm> {
    let headline = match connection {
        Connection::Connected => return None,
        Connection::Connecting => format!("Connecting to the daemon on {runtime}…"),
        Connection::Reconnecting => format!("Reconnecting to the daemon on {runtime}…"),
    };
    if let Some(LinkFailure::VersionMismatch { running, expected }) = failure {
        return Some(BannerVm {
            text: version_mismatch_text(running, expected),
            severity: BannerSeverity::Error,
            hint: None,
        });
    }
    if let Some(LinkFailure::Stopped { message, kind }) = failure {
        return Some(BannerVm {
            text: message.clone(),
            severity: BannerSeverity::Error,
            hint: match kind {
                LinkErrorKind::NotInstalled => Some(NOT_INSTALLED_HINT),
                LinkErrorKind::Older => Some(OLDER_HINT),
                _ => None,
            },
        });
    }
    let error = failure.map(LinkFailure::message);
    let text = match error.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        Some(error) => format!("{headline}\n{error}"),
        None => headline,
    };
    Some(BannerVm {
        text,
        severity: BannerSeverity::Warning,
        hint: None,
    })
}

/// The text of [`connection_banner`].
pub fn banner_text(
    runtime: &str,
    connection: &Connection,
    failure: Option<&LinkFailure>,
) -> Option<String> {
    connection_banner(runtime, connection, failure).map(|banner| banner.text)
}

// ---- Status bar --------------------------------------------------------------

/// How a status message is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Error,
}

/// One line for the status bar's center.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMessage {
    pub text: String,
    pub kind: StatusKind,
}

impl StatusMessage {
    /// An `Info` message. All whitespace, newlines included, collapses to
    /// single spaces: the bar shows one line.
    pub fn info(text: impl AsRef<str>) -> Self {
        Self::new(text.as_ref(), StatusKind::Info)
    }

    /// An `Error` message, normalised like [`StatusMessage::info`].
    pub fn error(text: impl AsRef<str>) -> Self {
        Self::new(text.as_ref(), StatusKind::Error)
    }

    fn new(text: &str, kind: StatusKind) -> Self {
        Self {
            text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            kind,
        }
    }
}

/// What the status bar's center shows. While the connection is not
/// `Connected` that is the connection's own status (the banner's wording on
/// one line, the link's error after a colon; an error when the banner is
/// one, its lines joined by a space), which a transient message never
/// replaces; otherwise the transient message, if any. The banner's hint is
/// never part of it.
pub fn status_to_show(
    runtime: &str,
    connection: &Connection,
    failure: Option<&LinkFailure>,
    transient: Option<&StatusMessage>,
) -> Option<StatusMessage> {
    match connection_banner(runtime, connection, failure) {
        Some(banner) => Some(match banner.severity {
            BannerSeverity::Warning => StatusMessage::info(banner.text.replacen('\n', ": ", 1)),
            // An error's lines are sentences: joined by one space.
            BannerSeverity::Error => StatusMessage::error(&banner.text),
        }),
        None => transient.cloned(),
    }
}

/// The status line for a repository that was added.
pub fn repository_added_text(path: &Path) -> String {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    format!("Repository added: {name}")
}

/// The version as the status bar shows it.
pub fn version_text(version: &str) -> String {
    format!("v{version}")
}

/// The update chip in the title bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateButtonVm {
    pub label: String,
    pub enabled: bool,
    /// The accessible name, which includes the version.
    pub a11y_label: String,
}

/// The update chip for `state`, or `None` when there is nothing to
/// install.
pub fn update_button(state: &UpdateState) -> Option<UpdateButtonVm> {
    let (label, enabled, version) = match state {
        UpdateState::UpToDate => return None,
        UpdateState::Available { version } => ("Update available", true, version),
        UpdateState::Installing { version } => ("Installing…", false, version),
        UpdateState::Failed { version, .. } => ("Update failed, retry", true, version),
        UpdateState::RestartRequired { version } => ("Restart to update", true, version),
    };
    Some(UpdateButtonVm {
        label: label.to_owned(),
        enabled,
        a11y_label: format!("{label}: {}", version_text(version)),
    })
}

/// The title of an agent's center tab: its name.
pub fn tab_title(agent: &Agent) -> String {
    agent.name.clone()
}

/// The center content area's rectangle for the web engine.
///
/// Input: GPUI's window-relative logical pixels (origin at the top-left of the
/// window's content area) and the window's scale factor. Output: **device
/// pixels**, each coordinate multiplied by the scale, with `scale` carried
/// along so a host that positions views in points can divide it back out.
///
/// Defensive against bad input, so a host never receives a nonsense frame: a
/// non-finite coordinate becomes 0, a negative or non-finite size becomes 0,
/// and a scale that is not a finite positive number is treated as 1.
pub fn center_rect(x: f32, y: f32, w: f32, h: f32, scale: f32) -> PixelRect {
    let finite = |v: f32| if v.is_finite() { f64::from(v) } else { 0.0 };
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale)
    } else {
        1.0
    };
    PixelRect {
        x: finite(x) * scale,
        y: finite(y) * scale,
        w: finite(w).max(0.0) * scale,
        h: finite(h).max(0.0) * scale,
        scale,
    }
}

/// The left pane's two modes. It is never hidden: compact is a narrow,
/// fixed-width strip (markers only), expanded is the resizable full pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LeftPaneMode {
    #[default]
    Expanded,
    Compact,
}

impl LeftPaneMode {
    /// The other mode: what the left-pane toggle switches to.
    pub fn toggled(self) -> Self {
        match self {
            LeftPaneMode::Expanded => LeftPaneMode::Compact,
            LeftPaneMode::Compact => LeftPaneMode::Expanded,
        }
    }

    /// The persisted spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            LeftPaneMode::Expanded => "expanded",
            LeftPaneMode::Compact => "compact",
        }
    }

    /// Reads [`LeftPaneMode::as_str`]'s spelling; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "expanded" => Some(LeftPaneMode::Expanded),
            "compact" => Some(LeftPaneMode::Compact),
            _ => None,
        }
    }
}

// ---- Agents pane -------------------------------------------------------------

/// What the agents pane shows of an agent's activity. Each kind has one label
/// and one status token, so a state never reads as an agent color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateKind {
    Idle,
    Working,
    Quiet,
    Done,
    /// The process died; the next message resumes the session.
    Dead,
}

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

/// How a state's status dot is drawn. The fill is a second cue next to the
/// color, so no state is told apart by color alone: green, yellow and red
/// differ only in hue, which not everyone sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DotStyle {
    /// The theme token the dot (or its ring) paints with.
    pub token: &'static str,
    /// How much of the dot is painted.
    pub fill: DotFill,
    /// Drawn at reduced opacity.
    pub dimmed: bool,
}

/// How much of a status dot's outline is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DotFill {
    /// All of it.
    Solid,
    /// The outline with a hole at half its size, about the box's centre.
    Ring,
    /// Solid below the box's centre, the ring above it.
    Half,
    /// Solid, but for an unpainted band [`SPLIT_BAND`] of the box tall
    /// across the middle of the outline's height.
    Split,
}

impl DotFill {
    /// Its text, as in a dot's id: "solid", "ring", "half" or "split".
    pub fn as_str(self) -> &'static str {
        match self {
            DotFill::Solid => "solid",
            DotFill::Ring => "ring",
            DotFill::Half => "half",
            DotFill::Split => "split",
        }
    }
}

/// Split's unpainted band, as a share of the dot's box.
pub const SPLIT_BAND: f32 = 0.25;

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

/// The theme token a state's status dot paints with ([`state_dot`]).
pub fn state_token(kind: StateKind) -> &'static str {
    state_dot(kind).token
}

/// One agent as the pane shows it, in either mode.
#[derive(Clone, PartialEq)]
pub struct AgentRowVm {
    pub id: AgentId,
    pub name: String,
    /// What a compact marker shows: [`agent_initial`] of the name.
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
    /// The marks the row draws after the name ([`agent_marks`]).
    pub marks: Vec<AgentMark>,
    /// The agent's intent's title as one clean line; `None` when the agent
    /// has no intent, the app does not have it, or its title is blank once
    /// cleaned. Line 2 shows it, else `state_label`.
    pub intent_title: Option<String>,
    /// The program's name on line 1; `None`: not drawn.
    pub program: Option<RowProgramVm>,
}

/// The program as line 1 draws it, after the agent's name and before the
/// marks: its name, and why it is warned of in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowProgramVm {
    pub name: &'static str,
    /// The theme token it is drawn in: "status-warn" or "muted-foreground".
    pub token: &'static str,
    /// Why it is warned of: held, or it cannot run; `None` while it is fine.
    pub warning: Option<ProgramWarning>,
}

impl RowProgramVm {
    /// Whether the program is warned of: drawn in `status-warn`, its words
    /// ([`RowProgramVm::text`]) saying why, so its colour is not the only
    /// cue.
    pub fn warned(&self) -> bool {
        self.warning.is_some()
    }

    /// What line 1 draws: "<name> (held)", "<name> (cannot run)", or the
    /// name alone ([`program_text`]).
    pub fn text(&self) -> String {
        program_text(self.name, self.warning)
    }

    /// What line 1 draws of the program once its name has gone from a
    /// narrow row: "(held)" or "(cannot run)"; `None` while it is fine.
    pub fn warning_text(&self) -> Option<String> {
        self.warning.map(|warning| format!("({})", warning.word()))
    }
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

/// Why a program is warned of: what its line in [`RowPrograms::warnings`]
/// is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramWarning {
    /// It is held: the line is its hold's.
    Held,
    /// It is not usable and not held: the line is its status line.
    CannotRun,
}

impl ProgramWarning {
    /// The words after the program's name in a row's accessible label: "is
    /// held", "cannot run".
    pub fn words(self) -> &'static str {
        match self {
            Self::Held => "is held",
            Self::CannotRun => "cannot run",
        }
    }

    /// The word line 1 puts in brackets after the program's name: "held" or
    /// "cannot run".
    pub fn word(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::CannotRun => "cannot run",
        }
    }
}

/// What the rows know of the programs.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RowPrograms {
    /// The runtime's default program; `None` while the agent defaults are not read.
    pub default: Option<AgentProgram>,
    /// `program_warnings`: each program held or not usable, why, and its line.
    pub warnings: Vec<(AgentProgram, ProgramWarning, String)>,
    /// `program_notes`: each `unknown_version` program's sentence.
    pub notes: Vec<(AgentProgram, String)>,
}

/// A warning or a note can be the daemon's sentence or name a machine: only
/// the programs they are of, and why each is warned of, are printed.
impl std::fmt::Debug for RowPrograms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let warnings: Vec<(AgentProgram, ProgramWarning)> = self
            .warnings
            .iter()
            .map(|(program, kind, _)| (*program, *kind))
            .collect();
        let notes: Vec<AgentProgram> = self.notes.iter().map(|(program, _)| *program).collect();
        f.debug_struct("RowPrograms")
            .field("default", &self.default)
            .field("warnings", &warnings)
            .field("notes", &notes)
            .finish()
    }
}

impl RowPrograms {
    /// `program`'s line in `warnings`, if it has one.
    pub fn warning_of(&self, program: AgentProgram) -> Option<&str> {
        self.warning(program).map(|(_, line)| line.as_str())
    }

    /// Why `program` is in `warnings`, if it is ([`warning_kind_in`]).
    pub fn warning_kind_of(&self, program: AgentProgram) -> Option<ProgramWarning> {
        warning_kind_in(&self.warnings, program)
    }

    /// `program`'s sentence in `notes`, if it has one.
    pub fn note_of(&self, program: AgentProgram) -> Option<&str> {
        self.notes
            .iter()
            .find(|(listed, _)| *listed == program)
            .map(|(_, line)| line.as_str())
    }

    /// `program`'s entry in `warnings`, without the program.
    fn warning(&self, program: AgentProgram) -> Option<(&ProgramWarning, &String)> {
        self.warnings
            .iter()
            .find(|(listed, _, _)| *listed == program)
            .map(|(_, kind, line)| (kind, line))
    }
}

/// Why `program` is in `warnings` (each program held or not usable, as
/// [`RowPrograms::warnings`] holds them), if it is: what makes an agent's or
/// an intent's dot blocked, and what a queued intent's waiting sentence says
/// of its program, so the two never disagree.
pub fn warning_kind_in(
    warnings: &[(AgentProgram, ProgramWarning, String)],
    program: AgentProgram,
) -> Option<ProgramWarning> {
    warnings
        .iter()
        .find(|(listed, _, _)| *listed == program)
        .map(|(_, kind, _)| *kind)
}

/// The token line 1 draws a warned program's name in.
const PROGRAM_WARN_TOKEN: &str = "status-warn";
/// The token line 1 draws the name of a program other than the default in.
const PROGRAM_MUTED_TOKEN: &str = "muted-foreground";

/// How line 1 draws `program`'s name: in [`PROGRAM_WARN_TOKEN`], with why in
/// words ([`RowProgramVm::text`]), while `programs` warns of it, whether or
/// not it is the default; else in
/// [`PROGRAM_MUTED_TOKEN`] while the defaults are read and name another
/// program; else not at all.
fn row_program(program: AgentProgram, programs: &RowPrograms) -> Option<RowProgramVm> {
    let warning = programs.warning_kind_of(program);
    let token = if warning.is_some() {
        PROGRAM_WARN_TOKEN
    } else if programs.default.is_some_and(|default| default != program) {
        PROGRAM_MUTED_TOKEN
    } else {
        return None;
    };
    Some(RowProgramVm {
        name: program.name(),
        token,
        warning,
    })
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

/// The marks of `agent`: `Container` for a container agent, else its sandbox's tool, else
/// none.
pub fn agent_marks(agent: &Agent) -> Vec<AgentMark> {
    if agent.isolation == Isolation::Container {
        return vec![AgentMark::Container];
    }
    match agent.sandbox.map(|sandbox| sandbox.provider) {
        Some(SandboxKind::StrandsBox) => vec![AgentMark::StrandsBox],
        Some(SandboxKind::DockerSandboxes) => vec![AgentMark::DockerSandboxes],
        None => Vec::new(),
    }
}

/// Every open agent in the model's order (oldest first), each with its
/// intent's title from the model's intents.
pub fn agent_rows(model: &ShellModel) -> Vec<AgentRowVm> {
    agent_rows_from(model.agents(), model.selected(), model.tabs(), |id| {
        model.intent(id).map(|intent| intent.content.title.clone())
    })
}

/// Every open agent in `agents`'s order. `intent_title` gives the title of
/// the intent an agent was started for, `None` when the app does not have
/// that intent; it is asked only for an agent with an intent. Nothing is
/// known of the programs: line 1 draws no program's name. Every dot is the
/// circle, and no label names a runtime.
pub fn agent_rows_from<'a>(
    agents: impl IntoIterator<Item = &'a Agent>,
    selected: Option<AgentId>,
    tabs: &[AgentId],
    intent_title: impl Fn(IntentId) -> Option<String>,
) -> Vec<AgentRowVm> {
    agent_rows_with(
        agents,
        selected,
        tabs,
        intent_title,
        &RowPrograms::default(),
        RuntimeShape::Circle,
        None,
    )
}

/// [`agent_rows_from`], each row with what `programs` says of its agent's
/// program: its name on line 1 ([`AgentRowVm::program`]), and whether its
/// label says it is held or cannot run; each dot drawn in `shape`; and each
/// label naming `runtime`, when given, after the state.
pub fn agent_rows_with<'a>(
    agents: impl IntoIterator<Item = &'a Agent>,
    selected: Option<AgentId>,
    tabs: &[AgentId],
    intent_title: impl Fn(IntentId) -> Option<String>,
    programs: &RowPrograms,
    shape: RuntimeShape,
    runtime: Option<&str>,
) -> Vec<AgentRowVm> {
    agents
        .into_iter()
        .map(|agent| {
            let kind = state_kind(agent.state);
            let marks = agent_marks(agent);
            // The names' cleaning, not this module's own `one_line`: a hidden
            // character ends a line too, so nothing in the title reorders the row.
            let title = agent
                .intent_id
                .and_then(&intent_title)
                .map(|title| crate::workspace_vm::clean_line(&title))
                .filter(|title| !title.is_empty());
            AgentRowVm {
                id: agent.id,
                name: agent.name.clone(),
                initial: agent_initial(&agent.name),
                state_label: state_label(kind),
                state_kind: kind,
                dot: agent_dot(kind, programs.warning_kind_of(agent.program)),
                shape,
                accent_hue: agent.color.h,
                selected: selected == Some(agent.id),
                has_open_tab: tabs.contains(&agent.id),
                a11y_label: agent_label(
                    &agent.name,
                    agent.program,
                    programs.warning_kind_of(agent.program),
                    kind,
                    runtime,
                    &marks,
                    title.as_deref(),
                ),
                marks,
                intent_title: title,
                program: row_program(agent.program, programs),
            }
        })
        .collect()
}

/// What a blank name reads as in labels.
const UNNAMED: &str = "Unnamed agent";

/// "<name>, <program>, <state label>", then ", on <runtime>" when `runtime`
/// is given, then ", <mark>" for each mark, then ", <title>" when there is an
/// intent title. A warned program reads "<program> is held" or "<program>
/// cannot run" ([`ProgramWarning::words`]), never its warning's sentence.
fn agent_label(
    name: &str,
    program: AgentProgram,
    warning: Option<ProgramWarning>,
    kind: StateKind,
    runtime: Option<&str>,
    marks: &[AgentMark],
    title: Option<&str>,
) -> String {
    let name = if name.trim().is_empty() {
        UNNAMED
    } else {
        name
    };
    let mut label = format!("{name}, {}", program.name());
    if let Some(warning) = warning {
        label.push(' ');
        label.push_str(warning.words());
    }
    label.push_str(", ");
    label.push_str(state_label(kind));
    if let Some(runtime) = runtime {
        label.push_str(", on ");
        label.push_str(runtime);
    }
    for mark in marks {
        label.push_str(", ");
        label.push_str(mark.label());
    }
    if let Some(title) = title {
        label.push_str(", ");
        label.push_str(title);
    }
    label
}

/// The first grapheme of `name` (after leading blanks), uppercased: "Mercury"
/// and "mars" both give "M", an emoji stays whole. A blank name gives "?".
pub fn agent_initial(name: &str) -> String {
    name.trim_start()
        .graphemes(true)
        .next()
        .map_or_else(|| "?".to_owned(), str::to_uppercase)
}

/// Whether New agent's chooser (the menu beside it) lists repository entries
/// under each program, and in what order. New agent's own click makes its
/// agent at once in [`new_agent_repo`] ([`new_agent_click`]).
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

/// Decides what New agent's chooser lists. With several repositories the
/// first is [`new_agent_repo`]'s: `last_used` while it still exists, else the
/// oldest with source control, else the oldest (by `created_at`; on a tie, the
/// earlier in `repos`).
pub fn new_agent_plan(repos: &[Repo], last_used: Option<RepoId>) -> NewAgentPlan {
    new_agent_plan_offering(repos, last_used, None)
}

/// [`new_agent_plan`], where one repository with source control and an `offer` is
/// listed in the chooser: it has two entries.
pub fn new_agent_plan_offering(
    repos: &[Repo],
    last_used: Option<RepoId>,
    offer: Option<Isolation>,
) -> NewAgentPlan {
    new_agent_plan_with(repos, last_used, offer, &[])
}

/// [`new_agent_plan_offering`], where one repository is also listed in the chooser when a
/// sandbox is offered (`sandboxes`): it has an entry for each. With several repositories the
/// chooser lists [`new_agent_repo`]'s first, then the rest newest first, so its first entry is
/// what New agent's own click makes.
pub fn new_agent_plan_with(
    repos: &[Repo],
    last_used: Option<RepoId>,
    offer: Option<Isolation>,
    sandboxes: &[SandboxChoice],
) -> NewAgentPlan {
    match repos {
        [] => NewAgentPlan::NeedRepo,
        [only] if !sandboxes.is_empty() || (offer.is_some() && only.source_control.is_some()) => {
            NewAgentPlan::Pick {
                repos: vec![only.id],
            }
        }
        [only] => NewAgentPlan::Create(only.id),
        _ => {
            let mut sorted: Vec<&Repo> = repos.iter().collect();
            // Reversed, then a stable sort: a tie keeps the later one first.
            sorted.reverse();
            sorted.sort_by_key(|repo| std::cmp::Reverse(repo.created_at));
            // Never the newest here: with repositories, `new_agent_repo` has one.
            let first = new_agent_repo(repos, last_used).unwrap_or(sorted[0].id);
            let mut order = vec![first];
            order.extend(sorted.iter().map(|repo| repo.id).filter(|id| *id != first));
            NewAgentPlan::Pick { repos: order }
        }
    }
}

/// The repository New agent makes its agent in: `last_chosen` while it is one of `repos`, else the
/// oldest with source control (by `created_at`; on a tie, the earlier in `repos`), else the
/// oldest. `None` without a repository.
pub fn new_agent_repo(repos: &[Repo], last_chosen: Option<RepoId>) -> Option<RepoId> {
    if let Some(id) = last_chosen.filter(|id| repos.iter().any(|repo| repo.id == *id)) {
        return Some(id);
    }
    // `min_by_key` keeps the first of a tie.
    repos
        .iter()
        .filter(|repo| !repo.is_plain())
        .min_by_key(|repo| repo.created_at)
        .or_else(|| repos.iter().min_by_key(|repo| repo.created_at))
        .map(|repo| repo.id)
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

/// Not `connected` first, then no repository; else [`NewAgentClick::Create`] in [`new_agent_repo`].
pub fn new_agent_click(
    connected: bool,
    repos: &[Repo],
    last_chosen: Option<RepoId>,
) -> NewAgentClick {
    if !connected {
        return NewAgentClick::NotConnected;
    }
    new_agent_repo(repos, last_chosen).map_or(NewAgentClick::NeedRepo, NewAgentClick::Create)
}

/// How many working copies a new agent's set is made of, as far as the app can tell: the
/// repositories of `repos` with source control, at least 1 and at most [`MAX_SET_COPIES`].
pub fn new_set_copies(repos: &[Repo]) -> usize {
    repos
        .iter()
        .filter(|repo| !repo.is_plain())
        .count()
        .clamp(1, MAX_SET_COPIES)
}

/// One repository of a menu that chooses one: the New intent screen's, or feedback's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChoiceVm {
    pub id: RepoId,
    /// The folder's name ([`repo_title`]).
    pub title: String,
    /// The full path, shown as secondary text.
    pub path: String,
    pub preselected: bool,
}

/// The New intent screen's repository entries, in `order`'s order, `preselected` marked. Ids
/// not in `repos` are skipped.
pub fn repo_choices(repos: &[Repo], order: &[RepoId], preselected: RepoId) -> Vec<RepoChoiceVm> {
    in_order(repos, order)
        .map(|repo| RepoChoiceVm {
            id: repo.id,
            title: repo_title(&repo.path),
            path: repo.path.display().to_string(),
            preselected: repo.id == preselected,
        })
        .collect()
}

/// The repositories of `repos` that `order` names, in `order`'s order; ids not in `repos` are
/// skipped.
fn in_order<'a>(repos: &'a [Repo], order: &'a [RepoId]) -> impl Iterator<Item = &'a Repo> + 'a {
    order
        .iter()
        .filter_map(|id| repos.iter().find(|repo| repo.id == *id))
}

/// How long the app waits for a create in a container and for a Deliver: the daemon's
/// clone, and a minute more (a push has less).
pub const CONTAINER_COMMAND_TIMEOUT: Duration =
    CONTAINER_CLONE_TIMEOUT.saturating_add(Duration::from_secs(60));

/// The isolation New agent offers beside the runtime's default for a repository with source
/// control: `Worktree` under a `container` default; `Container` when a container agent is open
/// (`container_agent_open`) and the engine is not `unknown`. Any stored default but `Container`
/// (`Worktree`, and `Folder` too) is the worktree side.
pub fn isolation_offer(
    defaults: Option<&AgentDefaults>,
    engine: Option<&ContainerEngineStatus>,
    container_agent_open: bool,
) -> Option<Isolation> {
    let stored = defaults.map_or(Isolation::Worktree, |d| d.isolation.default);
    match stored {
        Isolation::Container => Some(Isolation::Worktree),
        // The engine is wanted here only while a container agent is open: a
        // status held after that is stale, whatever state it holds.
        _ => engine
            .filter(|engine| container_agent_open && engine.state != EngineState::Unknown)
            .map(|_| Isolation::Container),
    }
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

/// How long the app waits for a create in Docker Sandboxes: its create (a first image pull),
/// the git calls and the stop, and the repository's lock.
pub const SANDBOX_CREATE_TIMEOUT: Duration = Duration::from_secs(600);

/// The sandboxes New agent offers beside the default's own entry: none under a `container`
/// default; each tool that is not the default and whose held status is `Ready` (a tool not
/// checked since the daemon last started is `unknown`: the daemon checks only a tool that is
/// wanted, and holds its answer in memory); and "without a sandbox" when the default has a
/// tool. Defaults not yet loaded (`None`) read as no default sandbox and no `container`
/// default, as `isolation_offer` reads them.
pub fn sandbox_offer(
    defaults: Option<&AgentDefaults>,
    sandboxes: &[SandboxStatus],
) -> Vec<SandboxChoice> {
    let (isolation, default) = defaults.map_or((Isolation::Worktree, None), |d| {
        (d.isolation.default, d.isolation.sandbox.default)
    });
    if isolation == Isolation::Container {
        return Vec::new();
    }
    let ready = |kind: SandboxKind| {
        sandboxes
            .iter()
            .any(|status| status.provider == kind && status.state == SandboxState::Ready)
    };
    let mut offer: Vec<SandboxChoice> = SandboxKind::ALL
        .into_iter()
        .filter(|kind| default != Some(*kind) && ready(*kind))
        .map(choice_of)
        .collect();
    if default.is_some() {
        offer.push(SandboxChoice::None);
    }
    offer
}

/// The choice that asks for `kind`.
fn choice_of(kind: SandboxKind) -> SandboxChoice {
    match kind {
        SandboxKind::StrandsBox => SandboxChoice::StrandsBox,
        SandboxKind::DockerSandboxes => SandboxChoice::DockerSandboxes,
    }
}

/// The tool `choice` asks for; `None` for no sandbox.
fn chosen_kind(choice: SandboxChoice) -> Option<SandboxKind> {
    match choice {
        SandboxChoice::StrandsBox => Some(SandboxKind::StrandsBox),
        SandboxChoice::DockerSandboxes => Some(SandboxKind::DockerSandboxes),
        SandboxChoice::None => None,
    }
}

/// New agent's chooser's repository entries for a [`NewAgentPlan::Pick`], in its order, each
/// repository with source control followed by its second entry when `offer` is `Some`.
pub fn new_agent_entries(
    repos: &[Repo],
    order: &[RepoId],
    offer: Option<Isolation>,
) -> Vec<NewAgentEntryVm> {
    new_agent_entries_with(repos, order, offer, &[])
}

/// [`new_agent_entries`], each repository's own entries followed by one for each of
/// `sandboxes` ([`sandbox_offer`]): `<title> in <tool>`, or `<title> without a sandbox`,
/// each sending the runtime's default isolation.
pub fn new_agent_entries_with(
    repos: &[Repo],
    order: &[RepoId],
    offer: Option<Isolation>,
    sandboxes: &[SandboxChoice],
) -> Vec<NewAgentEntryVm> {
    let mut entries = Vec::new();
    for repo in in_order(repos, order) {
        let title = repo_title(&repo.path);
        let path = repo.path.display().to_string();
        let other = offer.filter(|_| repo.source_control.is_some());
        entries.push(NewAgentEntryVm {
            repo: repo.id,
            title: title.clone(),
            path: path.clone(),
            isolation: None,
            sandbox: None,
        });
        if let Some(isolation) = other {
            let place = match isolation {
                Isolation::Container => "a container",
                _ => "a worktree",
            };
            entries.push(NewAgentEntryVm {
                repo: repo.id,
                title: format!("{title} in {place}"),
                path: path.clone(),
                isolation: Some(isolation),
                sandbox: None,
            });
        }
        for &sandbox in sandboxes {
            let title = match chosen_kind(sandbox) {
                Some(kind) => format!("{title} in {}", kind.label()),
                None => format!("{title} without a sandbox"),
            };
            entries.push(NewAgentEntryVm {
                repo: repo.id,
                title,
                path: path.clone(),
                isolation: None,
                sandbox: Some(sandbox),
            });
        }
    }
    entries
}

/// How long a create of a chat agent with no sandbox chosen (the runtime's default applies) is
/// waited for, a set of one copy when it gets one: [`create_wait_placed`].
pub fn create_wait(
    isolation: Option<Isolation>,
    has_source_control: bool,
    defaults: Option<&AgentDefaults>,
    command_timeout: Duration,
) -> Duration {
    create_wait_placed(
        isolation,
        None,
        has_source_control,
        1,
        defaults,
        command_timeout,
    )
}

/// How long a create allows each working copy of its set: as long as the daemon allows each
/// copy's checkout (its `CHECKOUT_TIMEOUT`), since it makes the copies one after another.
pub const SET_COPY_TIMEOUT: Duration = Duration::from_secs(600);

/// How long a create of a chat agent is waited for: `CONTAINER_COMMAND_TIMEOUT` when the agent
/// will be in a container; when it gets a set ([`gets_a_set`], with or without a sandbox: the
/// daemon makes every copy before it answers), `copies` × [`SET_COPY_TIMEOUT`] and a minute
/// more, capped at the client's `LONG_OP_TOTAL_TIMEOUT`, which cuts every create, unless
/// `command_timeout` is longer, and never less than `SANDBOX_CREATE_TIMEOUT` in Docker
/// Sandboxes; `SANDBOX_CREATE_TIMEOUT` when it will be in Docker Sandboxes with no set; else
/// `command_timeout`. Never less than `command_timeout`. `copies` is [`new_set_copies`] of the
/// shown runtime's repositories; below 1 it counts as 1.
///
/// Before the defaults load, a create of a repository with source control waits as for a set
/// unless what it chose rules one out (a container or a folder): the daemon may make one under
/// its own worktree default, and the wait is only a ceiling. [`gets_a_set`] itself stays false
/// then, so nothing says a set is made before the defaults are known.
pub fn create_wait_placed(
    isolation: Option<Isolation>,
    sandbox: Option<SandboxChoice>,
    has_source_control: bool,
    copies: usize,
    defaults: Option<&AgentDefaults>,
    command_timeout: Duration,
) -> Duration {
    let in_container = has_source_control
        && match isolation {
            Some(chosen) => chosen == Isolation::Container,
            None => defaults.is_some_and(|d| d.isolation.default == Isolation::Container),
        };
    let in_docker_sandboxes = match sandbox {
        Some(chosen) => chosen == SandboxChoice::DockerSandboxes,
        None => defaults
            .is_some_and(|d| d.isolation.sandbox.default == Some(SandboxKind::DockerSandboxes)),
    };
    let may_get_a_set = defaults.is_none()
        && has_source_control
        && isolation.is_none_or(|chosen| chosen == Isolation::Worktree);
    if in_container {
        CONTAINER_COMMAND_TIMEOUT.max(command_timeout)
    } else if may_get_a_set || gets_a_set(isolation, has_source_control, defaults) {
        let set = SET_COPY_TIMEOUT
            .saturating_mul(u32::try_from(copies.max(1)).unwrap_or(u32::MAX))
            .saturating_add(Duration::from_secs(60))
            .min(LONG_OP_TOTAL_TIMEOUT)
            .max(command_timeout);
        if in_docker_sandboxes {
            set.max(SANDBOX_CREATE_TIMEOUT)
        } else {
            set
        }
    } else if in_docker_sandboxes {
        SANDBOX_CREATE_TIMEOUT.max(command_timeout)
    } else {
        command_timeout
    }
}

/// A repository's short name: the last component of its path, or the whole
/// path when it has none (such as `/`).
pub fn repo_title(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// What a failed command says when the daemon cannot be reached.
pub const NOT_CONNECTED_TEXT: &str = "Not connected to the daemon";
/// What a command says when the daemon took the request but never answered
/// in time, or the connection dropped while it waited.
pub const DAEMON_SILENT_TEXT: &str = "The daemon did not answer";
/// What the New agent button says when there is no repository.
pub const NEED_REPO_TEXT: &str = "Add a source repository first";
/// What New agent says while its create makes working copies of two or more repositories.
pub const MAKING_COPIES_TEXT: &str = "Making a working copy of each repository\u{2026}";

/// The title of the notification for a chat tab that did not open, and the
/// start of its status line ("Cannot open the chat: <error>").
pub const OPEN_CHAT_FAILED: &str = "Cannot open the chat";

/// A tab that did not open, as the notification's sentence: the error's
/// words with a capital first letter ([`NOT_CONNECTED_TEXT`] when there is
/// no connection). Never carries the token: no [`TabError`] does.
pub fn tab_error_text(error: &TabError) -> String {
    match error {
        TabError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        error => {
            let text = error.to_string();
            let mut chars = text.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => text,
            }
        }
    }
}

/// A failed command as one line for a notification: the daemon's own message
/// when it sent one, else the error.
pub fn command_error_text(error: &LinkError) -> String {
    match error {
        LinkError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        LinkError::Stopped => "The daemon link has stopped".to_owned(),
        LinkError::Client(ClientError::Api { message, .. }) if !message.trim().is_empty() => {
            message.trim().to_owned()
        }
        LinkError::Client(_) => error.to_string(),
    }
}

/// What the close question says of an agent with a worktree, a set of one working copy or none
/// among them: one working copy is one worktree.
pub const CLOSE_WORKTREE_TEXT: &str =
    "Its chat tab closes and it leaves the list. Its worktree stays on disk.";
/// What the close question says of an agent with a set of two or more working copies.
pub const CLOSE_SET_TEXT: &str =
    "Its chat tab closes and it leaves the list. Its working copies stay on disk.";
/// What it says of an agent that works in place (`Agent::works_in_place`).
pub const CLOSE_IN_PLACE_TEXT: &str =
    "Its chat tab closes and it leaves the list. The folder is not touched.";
/// What it says of an agent in a container: its work is removed with the container.
pub const CLOSE_CONTAINER_TEXT: &str = "Its chat tab closes and it leaves the list. Its container's work is removed after it is closed. Deliver it first if you want to keep it.";
/// What it says of a Strands Box agent with a worktree.
pub const CLOSE_BOX_WORKTREE_TEXT: &str = "Its chat tab closes and it leaves the list. Its worktree stays on disk. Its Strands Box profile is removed; SmithAgents keeps the records.";
/// What it says of a Strands Box agent with a set, of one working copy or more: its copies
/// stay, and its box can no longer write to them.
pub const CLOSE_BOX_SET_TEXT: &str = "Its chat tab closes and it leaves the list. Its working copies stay on disk. Its Strands Box profile is removed, so the box can no longer write to them.";
/// What it says of a Strands Box agent that works in place.
pub const CLOSE_BOX_IN_PLACE_TEXT: &str = "Its chat tab closes and it leaves the list. The folder is not touched. Its Strands Box profile is removed; SmithAgents keeps the records.";
/// What it says of a Docker Sandboxes agent on a branch: its sandbox goes, its branch stays.
pub const CLOSE_SANDBOX_WORKTREE_TEXT: &str = "Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branch stays on this computer.";
/// What it says of a Docker Sandboxes agent with working copies of two or more repositories:
/// its sandbox goes, each repository's branch stays.
pub const CLOSE_SANDBOX_SET_TEXT: &str = "Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branches stay on this computer.";
/// What it says of a Docker Sandboxes agent that works in place.
pub const CLOSE_SANDBOX_IN_PLACE_TEXT: &str =
    "Its chat tab closes and it leaves the list. The folder is not touched. Its sandbox is removed.";
/// The danger button of the second question, which asks about work that was not delivered.
pub const CLOSE_AND_DISCARD_LABEL: &str = "Close and discard";

/// What closing `agent` does, for the close question's text: a container agent's, else by its
/// sandbox's tool and whether it works in place; an agent with no sandbox and a set gets
/// [`CLOSE_SET_TEXT`] for two or more working copies, [`CLOSE_WORKTREE_TEXT`] for one or none,
/// a Docker Sandboxes agent with a set of two or more [`CLOSE_SANDBOX_SET_TEXT`], and a
/// Strands Box agent with a set, of any size, [`CLOSE_BOX_SET_TEXT`].
pub fn close_description(agent: &Agent) -> &'static str {
    if agent.isolation == Isolation::Container {
        return CLOSE_CONTAINER_TEXT;
    }
    let in_place = agent.works_in_place();
    let several = agent.has_set && agent.working_copies.len() >= 2;
    match agent.sandbox.map(|sandbox| sandbox.provider) {
        Some(SandboxKind::StrandsBox) if agent.has_set => CLOSE_BOX_SET_TEXT,
        Some(SandboxKind::StrandsBox) if in_place => CLOSE_BOX_IN_PLACE_TEXT,
        Some(SandboxKind::StrandsBox) => CLOSE_BOX_WORKTREE_TEXT,
        Some(SandboxKind::DockerSandboxes) if several => CLOSE_SANDBOX_SET_TEXT,
        Some(SandboxKind::DockerSandboxes) if in_place => CLOSE_SANDBOX_IN_PLACE_TEXT,
        Some(SandboxKind::DockerSandboxes) => CLOSE_SANDBOX_WORKTREE_TEXT,
        None if several => CLOSE_SET_TEXT,
        None if agent.has_set => CLOSE_WORKTREE_TEXT,
        None if in_place => CLOSE_IN_PLACE_TEXT,
        None => CLOSE_WORKTREE_TEXT,
    }
}

/// The second question's title: "Discard the work of {name}?"; a missing or blank name
/// reads as "Unnamed agent".
pub fn discard_title(name: Option<&str>) -> String {
    let name = name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(UNNAMED);
    format!("Discard the work of {name}?")
}

/// Whether `error` is the daemon's answer that a container agent holds work that was not
/// delivered (`undelivered_work`), which a person may choose to discard.
pub fn is_undelivered_work(error: &LinkError) -> bool {
    matches!(error, LinkError::Client(ClientError::Api { code, .. }) if code == "undelivered_work")
}

// ---- Settings pane -----------------------------------------------------------

/// A collapsible section of the Settings pane, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    /// App scope: theme, text size, font, side pane text.
    Appearance,
    /// Workspace scope: the limit on agents working at once. The limits, in
    /// the same record, have a section of their own.
    AgentDefaults,
    /// Runtime scope: what the runtime's daemon is signed in to, and Check
    /// now, Check all and Check every.
    SignIns,
    /// Workspace scope: where the daemon's secrets point and whether each
    /// resolves (never a value).
    Secrets,
    /// Workspace scope: the daemon's source repositories.
    Repositories,
    /// Workspace scope: the limits that hold the queue, and what the daemon
    /// measures. They are part of the same record as Agent defaults.
    Limits,
    /// Runtime scope: the daemon's prompt-based operations, a person's own
    /// with Edit… and Delete….
    PromptOperations,
}

impl SettingsSection {
    /// Every section, in the pane's order (the order is the scroll index).
    pub const ALL: [SettingsSection; 7] = [
        SettingsSection::Appearance,
        SettingsSection::AgentDefaults,
        SettingsSection::SignIns,
        SettingsSection::Secrets,
        SettingsSection::Repositories,
        SettingsSection::Limits,
        SettingsSection::PromptOperations,
    ];

    /// The section's heading, also its accessible group name.
    pub fn title(self) -> &'static str {
        match self {
            SettingsSection::Appearance => "Appearance",
            SettingsSection::AgentDefaults => "Agent defaults",
            SettingsSection::SignIns => "Sign-ins",
            SettingsSection::Secrets => "Secrets",
            SettingsSection::Repositories => "Source repositories",
            SettingsSection::Limits => "Limits",
            SettingsSection::PromptOperations => "Prompt-based operations",
        }
    }

    /// The persisted spelling (in `app-state.json`).
    pub fn as_str(self) -> &'static str {
        match self {
            SettingsSection::Appearance => "appearance",
            SettingsSection::AgentDefaults => "agent_defaults",
            SettingsSection::SignIns => "sign_ins",
            SettingsSection::Secrets => "secrets",
            SettingsSection::Repositories => "repositories",
            SettingsSection::Limits => "limits",
            SettingsSection::PromptOperations => "prompt_operations",
        }
    }

    /// Reads [`SettingsSection::as_str`]'s spelling; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|section| section.as_str() == text)
    }

    /// The section's position in the pane.
    pub fn index(self) -> usize {
        match self {
            SettingsSection::Appearance => 0,
            SettingsSection::AgentDefaults => 1,
            SettingsSection::SignIns => 2,
            SettingsSection::Secrets => 3,
            SettingsSection::Repositories => 4,
            SettingsSection::Limits => 5,
            SettingsSection::PromptOperations => 6,
        }
    }
}

/// What the theme choice calls following the OS appearance.
pub const SYSTEM_THEME_LABEL: &str = "System";

/// What a card of the theme gallery stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    /// Following the OS between the light and the dark theme.
    System,
    /// A theme that comes with the app.
    BuiltIn,
    /// A theme of the person's own.
    Own,
}

/// A theme the gallery can show.
#[derive(Debug, Clone, PartialEq)]
pub struct GalleryTheme {
    pub id: String,
    pub name: String,
    pub kind: CardKind,
    pub appearance: Appearance,
    /// The colour of each part of the window in the theme.
    pub regions: RegionColors,
}

/// A card's picture of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum PictureVm {
    /// The window in one theme's colours.
    Whole(RegionColors),
    /// System's: the light theme's window on the left half, the dark
    /// theme's on the right.
    Halves {
        light: RegionColors,
        dark: RegionColors,
    },
}

/// One card of the theme gallery.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeCardVm {
    pub choice: ThemeChoice,
    pub label: String,
    pub kind: CardKind,
    pub selected: bool,
    pub picture: PictureVm,
}

/// The set's themes as BuiltIn, each with its native's regions, in the set's
/// order. A theme whose colours do not convert (a validated set has none)
/// has no colours to picture ([`missing_picture_colours`] counts it).
pub fn built_in_themes(set: &ThemeSet) -> Vec<GalleryTheme> {
    set.themes
        .iter()
        .map(|theme| GalleryTheme {
            id: theme.id.clone(),
            name: theme.name.clone(),
            kind: CardKind::BuiltIn,
            appearance: theme.appearance,
            regions: set
                .native(&theme.id)
                .ok()
                .flatten()
                .map(|native| native.regions)
                .unwrap_or_default(),
        })
        .collect()
}

/// How many of the gallery's pictures would show no colours: each theme in
/// `themes` whose colours did not convert, and each of `pair`'s halves that
/// names no theme in `themes`. A validated set has none.
pub fn missing_picture_colours(pair: &SystemPair, themes: &[GalleryTheme]) -> usize {
    let blank = RegionColors::default();
    let unconverted = themes.iter().filter(|theme| theme.regions == blank).count();
    let missing_halves = [&pair.light, &pair.dark]
        .into_iter()
        .filter(|id| !themes.iter().any(|theme| theme.id == **id))
        .count();
    unconverted + missing_halves
}

/// System (Halves of the pair's light and dark entries in `themes`), then
/// BuiltIn with the light ones first (set order within), then Own by name,
/// case ignored. `current` naming no theme in `themes` selects System, as
/// the controller resolves such a choice to the system pair too. A half
/// whose theme `themes` lacks has no colours to picture
/// ([`missing_picture_colours`] counts it).
pub fn theme_gallery(
    pair: &SystemPair,
    themes: &[GalleryTheme],
    current: &ThemeChoice,
) -> Vec<ThemeCardVm> {
    let regions = |id: &str| {
        themes
            .iter()
            .find(|theme| theme.id == id)
            .map(|theme| theme.regions.clone())
            .unwrap_or_default()
    };
    let mut built_in: Vec<&GalleryTheme> = themes
        .iter()
        .filter(|theme| theme.kind == CardKind::BuiltIn)
        .collect();
    built_in.sort_by_key(|theme| theme.appearance != Appearance::Light);
    let mut own: Vec<&GalleryTheme> = themes
        .iter()
        .filter(|theme| theme.kind == CardKind::Own)
        .collect();
    own.sort_by_cached_key(|theme| theme.name.to_lowercase());
    let themed: Vec<ThemeCardVm> = built_in
        .into_iter()
        .chain(own)
        .map(|theme| ThemeCardVm {
            choice: ThemeChoice::Id(theme.id.clone()),
            label: theme.name.clone(),
            kind: theme.kind,
            selected: matches!(current, ThemeChoice::Id(id) if *id == theme.id),
            picture: PictureVm::Whole(theme.regions.clone()),
        })
        .collect();
    let system = ThemeCardVm {
        choice: ThemeChoice::System,
        label: SYSTEM_THEME_LABEL.to_owned(),
        kind: CardKind::System,
        selected: !themed.iter().any(|card| card.selected),
        picture: PictureVm::Halves {
            light: regions(&pair.light),
            dark: regions(&pair.dark),
        },
    };
    std::iter::once(system).chain(themed).collect()
}

/// `value` in hundredths, for exact step arithmetic.
fn hundredths(value: f64) -> i64 {
    (value * 100.0).round() as i64
}

/// The text sizes the keys step through: `min` to `max` in 0.05 steps, each
/// rounded to two decimals, plus `max` itself and the default (clamped into
/// the bounds) when they fall between steps; sorted, without repeats. Bounds
/// that are not finite or are inverted give only the default (or 1.0).
pub fn text_scale_steps(scale: &TextScale) -> Vec<f64> {
    let bounds = text_scale_bounds(scale);
    let default = default_hundredths(scale, bounds);
    let Some((min, max)) = bounds else {
        return vec![default as f64 / 100.0];
    };
    let mut steps: Vec<i64> = (min..=max).step_by(5).collect();
    steps.push(max);
    steps.push(default);
    steps.sort_unstable();
    steps.dedup();
    steps.into_iter().map(|c| c as f64 / 100.0).collect()
}

/// The default text size as [`text_scale_steps`] holds it, the size the
/// text size's reset returns to: rounded to two decimals and clamped into
/// the bounds; 1.0 for a default that is not a number, and the default
/// alone when the bounds are not finite or are inverted.
pub fn default_text_scale(scale: &TextScale) -> f64 {
    default_hundredths(scale, text_scale_bounds(scale)) as f64 / 100.0
}

/// `scale`'s bounds in hundredths, when they are finite and in order.
fn text_scale_bounds(scale: &TextScale) -> Option<(i64, i64)> {
    (scale.min.is_finite() && scale.max.is_finite() && scale.min <= scale.max)
        .then(|| (hundredths(scale.min), hundredths(scale.max)))
}

/// `scale`'s default in hundredths (1.0 for one that is not a number),
/// clamped into `bounds` when there are any.
fn default_hundredths(scale: &TextScale, bounds: Option<(i64, i64)>) -> i64 {
    let default = if scale.default.is_finite() {
        scale.default
    } else {
        1.0
    };
    let default = hundredths(default);
    bounds.map_or(default, |(min, max)| default.clamp(min, max))
}

/// The step closest to `value`; `default` when `value` is not finite, lies
/// outside the steps' range, or there are no steps.
pub fn nearest_step(steps: &[f64], value: f64, default: f64) -> f64 {
    const SLACK: f64 = 1e-9;
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
        return default;
    };
    if !value.is_finite() || value < first - SLACK || value > last + SLACK {
        return default;
    }
    steps
        .iter()
        .copied()
        .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
        .unwrap_or(default)
}

/// The step after (or before) the one nearest `current`; `None` at either
/// end, where the keys change nothing.
pub fn stepped_text_scale(steps: &[f64], current: f64, up: bool) -> Option<f64> {
    let nearest = nearest_step(steps, current, f64::NAN);
    let ix = steps.iter().position(|step| *step == nearest)?;
    let next = if up {
        ix.checked_add(1)?
    } else {
        ix.checked_sub(1)?
    };
    steps.get(next).copied()
}

/// A text scale as it shows on the Settings caption's line, above the
/// presets: "100%".
pub fn text_scale_label(scale: f64) -> String {
    let scale = if scale.is_finite() { scale } else { 1.0 };
    format!("{}%", hundredths(scale))
}

/// The text size presets of the Settings pane, by name and scale. Each is a
/// whole number of the keys' 5% steps, so the keys move on from a preset in
/// their own steps.
pub const TEXT_SIZE_PRESETS: [(&str, f64); 4] = [
    ("Small", 0.90),
    ("Default", 1.00),
    ("Large", 1.15),
    ("Larger", 1.30),
];

/// One preset of the text size choice.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSizePresetVm {
    pub label: &'static str,
    pub scale: f64,
    pub selected: bool,
}

/// The text size presets, in order. One is selected only when `current`
/// equals its scale at two decimals (as the size shows); none for a size
/// between presets or one that is not finite.
pub fn text_size_presets(current: f64) -> Vec<TextSizePresetVm> {
    let current = current.is_finite().then(|| hundredths(current));
    TEXT_SIZE_PRESETS
        .into_iter()
        .map(|(label, scale)| TextSizePresetVm {
            label,
            scale,
            selected: current == Some(hundredths(scale)),
        })
        .collect()
}

/// The side pane text levels of the Settings pane, by name, from the
/// strongest.
pub const SIDE_PANE_TEXT_OPTIONS: [(SidePaneText, &str); 4] = [
    (SidePaneText::SameAsMain, "Same as main"),
    (SidePaneText::Soft, "Soft"),
    (SidePaneText::Muted, "Muted"),
    (SidePaneText::Faint, "Faint"),
];

/// One entry of the font choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontOptionVm {
    pub id: String,
    pub label: String,
    pub selected: bool,
}

/// Each font of `set` by its label; `current`, or the first font when
/// `current` is unknown (as the controller resolves it), is selected.
pub fn font_options(set: &ThemeSet, current: &str) -> Vec<FontOptionVm> {
    let fonts = &set.base.fonts;
    let selected = fonts
        .iter()
        .position(|font| font.id == current)
        .unwrap_or(0);
    fonts
        .iter()
        .enumerate()
        .map(|(ix, font)| FontOptionVm {
            id: font.id.clone(),
            label: font.label.clone(),
            selected: ix == selected,
        })
        .collect()
}

/// The choices of the "Add repository" form, in the order it offers them;
/// the first is selected until another is chosen. The git choices are always
/// offered: the daemon runs no git before it is asked, so only its answer
/// (`git_not_installed`) says that git cannot run.
pub const ADD_CHOICES: [(AddSourceControl, &str); 4] = [
    (AddSourceControl::None, "A folder, no source control"),
    (AddSourceControl::Git, "An existing git repository"),
    (AddSourceControl::NewGit, "A new git repository"),
    (AddSourceControl::Clone, "A clone of a hosted repository"),
];

/// One row of the Source repositories list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRowVm {
    pub id: RepoId,
    /// The folder's name ([`repo_title`]).
    pub name: String,
    /// The full path, for display.
    pub path: String,
    /// The line under the path: "Source control: None", or "Source control:
    /// Git, default branch <name>".
    pub source_control: String,
    /// `false` for a plain folder.
    pub has_source_control: bool,
    /// Intents and feedback go to this repository
    /// ([`effective_meta_repo`]).
    pub is_meta: bool,
    /// The row offers "Use for intents and feedback": it has source control,
    /// it is not the meta repository, there is a choice to make (two
    /// repositories or more with source control), and the settings are
    /// loaded.
    pub can_set_meta: bool,
    /// The repository's host line ([`repo_host_line`]); `None` for a plain folder, or while
    /// the hosts are not known or do not list it.
    pub host: Option<String>,
}

/// The daemon's repositories by name (ignoring case), then path. Names and
/// paths are shown as they are, spaces and any script included. `settings`
/// is `None` until the daemon's feedback settings are loaded: then nothing
/// is stored, and no row can be chosen. A plain folder is never the meta
/// repository and never offers to become it.
pub fn repo_rows(
    repos: &[Repo],
    settings: Option<&FeedbackSettings>,
    hosts: Option<&[RepoHost]>,
) -> Vec<RepoRowVm> {
    let meta = effective_meta_repo(settings.and_then(|s| s.meta_repo_id), repos);
    let eligible = repos.iter().filter(|repo| !repo.is_plain()).count();
    let mut rows: Vec<RepoRowVm> = repos
        .iter()
        .map(|repo| {
            let is_meta = meta == Some(repo.id);
            let has_source_control = !repo.is_plain();
            RepoRowVm {
                id: repo.id,
                name: repo_title(&repo.path),
                path: repo.path.display().to_string(),
                source_control: match repo.default_branch() {
                    Some(branch) => format!("Source control: Git, default branch {branch}"),
                    None => "Source control: None".to_owned(),
                },
                has_source_control,
                is_meta,
                can_set_meta: settings.is_some() && has_source_control && !is_meta && eligible >= 2,
                host: hosts
                    .and_then(|hosts| hosts.iter().find(|host| host.repo_id == repo.id))
                    .map(repo_host_line)
                    .filter(|line| !line.is_empty()),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.path.cmp(&b.path))
    });
    rows
}

/// What a failed command says when the request never got an answer (the
/// connection failed or broke). The error itself is not shown: it is
/// transport detail.
pub const DAEMON_UNREACHABLE_TEXT: &str = "Could not reach the daemon";

/// What a failed upload says when a local file to send could not be opened
/// (nothing was sent).
pub const FILE_UNREADABLE_TEXT: &str = "A file to upload could not be opened";

/// A failed add, or a failed switch of a repository's source control, as
/// one line under the path field or in the repository's row.
///
/// A daemon answer with a known code reads as our own sentence (the daemon's
/// messages carry its internal `git: ` / `store: ` prefixes, see
/// [`repo_code_text`]). Any other answer shows the daemon's message without
/// that prefix, first letter capitalized, on one line. A connection or
/// transport failure reads as a generic line. Nothing here prints a request
/// (so never a token).
pub fn repo_error_text(error: &LinkError) -> String {
    match error {
        LinkError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        LinkError::Stopped => "The daemon link has stopped".to_owned(),
        LinkError::Client(ClientError::Api { code, message, .. }) => match repo_code_text(code) {
            Some(text) => text.to_owned(),
            None => daemon_message_text(message),
        },
        LinkError::Client(
            ClientError::Timeout
            | ClientError::Connect(_)
            | ClientError::Transport(_)
            | ClientError::Decode { .. }
            | ClientError::ResponseTooLarge { .. }
            | ClientError::WebSocket(_)
            | ClientError::EventsHandshakeTooLarge
            | ClientError::InvalidPathSegment,
        ) => DAEMON_UNREACHABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::File { .. }) => FILE_UNREADABLE_TEXT.to_owned(),
    }
}

/// Our sentence for a daemon error code an add, a switch of source control
/// or a choice of the meta repository can answer with. The codes and the
/// messages they replace are the daemon's (`crates/server/src/api.rs`,
/// `service.rs`, `git.rs`, `store.rs`); the daemon's own sentence is never
/// shown for these:
///
/// | code | daemon message, or what it answers |
/// |---|---|
/// | `path_not_found` | `git: no directory at <path>` |
/// | `not_a_git_repo` | `git: not a git repository` |
/// | `bare_repo` | `git: bare repositories are not supported` |
/// | `no_default_branch` | `git: could not determine the default branch` |
/// | `repo_exists` | `store: a repo with this path already exists` |
/// | `folder_busy` | another agent of the plain folder is in a turn |
/// | `repo_in_use` | the repository is in use by an agent that is not closed or an intent that is not resolved |
/// | `repo_overlaps` | a plain folder would contain or lie in another repository's, or the daemon's home |
/// | `repo_has_feedback_intents` | a Feedback intent of it is not Resolved |
/// | `needs_source_control` | the repository is a plain folder |
/// | `git_not_installed` | git cannot run |
/// | `git_identity_missing` | a new repository's first commit has no author |
/// | `folder_not_empty` | a new repository's folder holds something |
/// | `not_repo_root` | the folder is a subfolder of a git repository |
/// | `sandbox_folder_refused` | an agent in a sandbox works in a folder that holds the repository's git folder (the daemon's own sentence, which says what to close, is shown as it is) |
fn repo_code_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "path_not_found" => "No directory at that path.",
        "not_a_git_repo" => "That directory is not a git repository.",
        "bare_repo" => "Bare repositories are not supported.",
        "no_default_branch" => "Could not determine the repository's default branch.",
        "repo_exists" => "That repository is already added.",
        "folder_busy" => FOLDER_BUSY_TEXT,
        "repo_in_use" => "Close the agents and resolve the intents that use this repository first.",
        "repo_overlaps" => {
            "That folder overlaps another repository of this runtime, or SmithAgents' own folder."
        }
        "repo_has_feedback_intents" => "Resolve this repository's feedback intents first.",
        "needs_source_control" => "That needs a repository with source control.",
        "git_not_installed" => "git is not installed.",
        "git_identity_missing" => {
            "git has no name and email to commit with. Set them, then try again."
        }
        "folder_not_empty" => {
            "A new repository needs a folder that is empty or does not exist yet."
        }
        "not_repo_root" => {
            "That folder is inside a git repository. Add the repository's own folder."
        }
        _ => return None,
    })
}

/// What a message refused with `folder_busy` says: one agent works in a plain
/// folder at a time.
pub const FOLDER_BUSY_TEXT: &str = "Another agent is working in this folder.";

/// What an add without its own sentence says when the daemon's message is
/// blank (or only a prefix).
pub const REPO_ADD_FAILED_TEXT: &str = "The daemon could not add the repository.";

/// The daemon's message for display: one line, without the daemon's
/// internal `git: ` or `store: ` prefix, first letter capitalized.
fn daemon_message_text(message: &str) -> String {
    let message = one_line(message);
    let message = ["git:", "store:"]
        .iter()
        .find_map(|prefix| message.strip_prefix(prefix))
        .map_or(message.as_str(), str::trim_start);
    if message.is_empty() {
        REPO_ADD_FAILED_TEXT.to_owned()
    } else {
        capitalized(message)
    }
}

/// Whether `repo` (a path the daemon reports for a newly added repository) is
/// the one an add was sent for: the same path, or, as the daemon records the
/// git top level of the canonical path, `sent_canonical` inside it.
pub fn repo_matches_sent_path(sent: &Path, sent_canonical: Option<&Path>, repo: &Path) -> bool {
    sent == repo || sent_canonical.is_some_and(|canonical| canonical.starts_with(repo))
}

pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What the path field says when it is empty.
pub const ENTER_A_PATH_TEXT: &str = "Enter a path";
/// What the path field says about a relative path.
pub const ABSOLUTE_PATH_TEXT: &str = "Enter an absolute path";
/// What the path field says about an address typed in it: a clone has its own choice.
pub const CLONE_UNSUPPORTED_TEXT: &str =
    "Enter a local folder here. To clone from an address, choose A clone of a hosted repository.";
/// What the Source repositories section says when there is none.
pub const NO_REPOS_TEXT: &str =
    "No repositories yet. Add a folder or a git repository to create agents.";

/// [`validate_repo_path_input_in`] with the user's home directory.
pub fn validate_repo_path_input(raw: &str) -> Result<PathBuf, &'static str> {
    validate_repo_path_input_in(raw, std::env::home_dir().as_deref())
}

/// The path to send to the daemon for the typed `raw`, or the line to show
/// under the field. It trims, rejects an empty field and a URL (a clone is
/// asked for with its own choice), expands a leading `~` or `~/` to `home`,
/// and requires an absolute path. Whether the path exists and is a git
/// repository is the daemon's call: its answer is shown the same way.
pub fn validate_repo_path_input_in(
    raw: &str,
    home: Option<&Path>,
) -> Result<PathBuf, &'static str> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ENTER_A_PATH_TEXT);
    }
    if looks_like_url(text) {
        return Err(CLONE_UNSUPPORTED_TEXT);
    }
    let path = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let home = home.ok_or(ABSOLUTE_PATH_TEXT)?;
            match rest.trim_start_matches('/') {
                "" => home.to_path_buf(),
                rest => home.join(rest),
            }
        }
        _ => PathBuf::from(text),
    };
    if !path.is_absolute() {
        return Err(ABSOLUTE_PATH_TEXT);
    }
    Ok(path)
}

/// A git remote rather than a local path: a URL scheme git clones from, or
/// the scp-like `git@host:` form.
fn looks_like_url(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["http://", "https://", "ssh://", "git://", "git@"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}
