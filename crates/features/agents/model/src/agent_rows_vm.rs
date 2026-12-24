//! The agents pane's rows and New agent's choices: an agent's state as a
//! kind, a label and a dot, its marks, and what New agent offers.

use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Isolation, Repo};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::program::{ContainerEngineStatus, EngineState};
use helmsmith_protocol::sandbox::{SandboxChoice, SandboxKind, SandboxState, SandboxStatus};

use helmsmith_desktop_model::banners::{DotFill, DotStyle, StateKind};
use helmsmith_desktop_model::center_tabs::CenterTab;
use helmsmith_desktop_model::shell_model::ShellCore;
use helmsmith_desktop_model::words::{
    agent_initial, repo_title, NEED_REPO_TEXT, NOT_CONNECTED_TEXT, UNNAMED_AGENT_TEXT,
};
use helmsmith_desktop_model::workspaces::RuntimeShape;
use helmsmith_programs_model::programs_vm::{ProgramWarning, RowProgramVm, RowPrograms};

pub use helmsmith_programs_model::programs_vm::{program_text, warning_kind_in};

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
    /// [`agent_initial`](helmsmith_desktop_model::words::agent_initial) of the name.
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
    /// (`agent_marks`).
    pub marks: Vec<AgentMark>,
    /// The agent's intent's title as one clean line; `None` when the agent
    /// has no intent, the app does not have it, or its title is blank once
    /// cleaned. Line 2 shows it, else `state_label`.
    pub intent_title: Option<String>,
    /// The program's name on line 1; `None`: not drawn.
    pub program: Option<RowProgramVm>,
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
/// agent at once in `new_agent_repo` (`new_agent_click`).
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
    /// ([`repo_title`](helmsmith_desktop_model::words::repo_title)).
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

// ---- The agents pane's rows and New agent's choices, made ------------------

/// The theme token a state's status dot paints with ([`state_dot`]).
pub fn state_token(kind: StateKind) -> &'static str {
    state_dot(kind).token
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

/// Every open agent in the shell's order (oldest first), each with its
/// intent's title from the shell's intents: of the shell's state, the
/// agents, the selection, the tabs and the intents.
pub fn agent_rows(model: &ShellCore) -> Vec<AgentRowVm> {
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
    tabs: &[CenterTab],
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
    tabs: &[CenterTab],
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
            // The names' cleaning, not view_models' own `one_line`: a hidden
            // character ends a line too, so nothing in the title reorders the row.
            let title = agent
                .intent_id
                .and_then(&intent_title)
                .map(|title| helmsmith_desktop_model::workspace_vm::clean_line(&title))
                .filter(|title| !title.is_empty());
            // In CLI mode the person works in it: the row says so in its state's place.
            let state = if agent.in_cli.is_some() {
                crate::cli_vm::CLI_STATE
            } else {
                state_label(kind)
            };
            AgentRowVm {
                id: agent.id,
                name: agent.name.clone(),
                initial: agent_initial(&agent.name),
                state_label: state,
                state_kind: kind,
                dot: agent_dot(kind, programs.warning_kind_of(agent.program)),
                shape,
                accent_hue: agent.color.h,
                selected: selected == Some(agent.id),
                has_open_tab: tabs.contains(&CenterTab::Chat(agent.id)),
                a11y_label: agent_label(
                    &agent.name,
                    agent.program,
                    programs.warning_kind_of(agent.program),
                    state,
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

/// "<name>, <program>, <state label>", then ", on <runtime>" when `runtime`
/// is given, then ", <mark>" for each mark, then ", <title>" when there is an
/// intent title. A warned program reads "<program> is held" or "<program>
/// cannot run" ([`ProgramWarning::words`]), never its warning's sentence.
fn agent_label(
    name: &str,
    program: AgentProgram,
    warning: Option<ProgramWarning>,
    state: &str,
    runtime: Option<&str>,
    marks: &[AgentMark],
    title: Option<&str>,
) -> String {
    let name = if name.trim().is_empty() {
        UNNAMED_AGENT_TEXT
    } else {
        name
    };
    let mut label = format!("{name}, {}", program.name());
    if let Some(warning) = warning {
        label.push(' ');
        label.push_str(warning.words());
    }
    label.push_str(", ");
    label.push_str(state);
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
