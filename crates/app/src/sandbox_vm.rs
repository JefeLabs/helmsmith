//! The texts, marks and choices of the Sandbox part in Settings, derived
//! without GPUI so they can be unit-tested.
//!
//! The part is drawn from [`sandbox_group`]; a choice becomes the record the
//! daemon stores through [`with_sandbox_change`], which changes the one
//! member and keeps the rest. Each tool's line is the engine line's model
//! ([`crate::isolation_vm::engine_line`]): a tool is checked only once it is
//! wanted. A sentence the daemon wrote is shown as it came.

use smithagents_core::agent::{Agent, Isolation};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sandbox::{BoxPolicy, SandboxKind, SandboxState};

use crate::isolation_vm::EngineMark;

/// The caption of the part.
pub const SANDBOX_CAPTION: &str = "Sandbox";
/// The radio's first choice: no sandbox.
pub const NO_SANDBOX_LABEL: &str = "None";
/// The help line under the radio.
pub const SANDBOX_HELP: &str = "A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.";
/// The note under the radio when a sandbox and a container are both defaults.
pub const CONTAINER_NOTE: &str = "This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.";
/// The note in Docker Sandboxes' block.
pub const DOCKER_NOTE: &str =
    "The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.";
/// The caption of Strands Box's policy.
pub const POLICY_CAPTION: &str = "Policy";
/// The caption of Strands Box's tools.
pub const TOOLS_CAPTION: &str = "Tools";
/// The link to a tool's install page.
pub const INSTALL_PAGE_LABEL: &str = "Install page";
/// The tools Strands Box's checkboxes offer, in order.
pub const BOX_TOOLS: [&str; 3] = ["git", "cargo", "npm"];

/// A Strands Box policy as the radio says it.
pub fn policy_label(policy: BoxPolicy) -> &'static str {
    match policy {
        BoxPolicy::Open => "Open",
        BoxPolicy::Scoped => "Scoped",
        BoxPolicy::Locked => "Locked",
    }
}

/// The help line under the chosen Strands Box policy.
pub fn policy_help(policy: BoxPolicy) -> &'static str {
    match policy {
        BoxPolicy::Open => "Runs any command and reaches any host on the internet.",
        BoxPolicy::Scoped => "Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.",
        BoxPolicy::Locked => "Reads the project and changes nothing; runs no command, not even git. For agents that review or report.",
    }
}

/// What the tool records of an agent's turn.
pub fn records_text(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "Strands Box recorded the commands the agent ran, the files those commands touched, the hosts it reached and its MCP tool calls. It does not record the agent's own file reads and edits. Its record is a plain file on this computer, not tamper-proof.",
        SandboxKind::DockerSandboxes => "Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.",
    }
}

/// The tool's install page: the `install_url` of its embedded manifest.
pub fn install_url(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "https://github.com/strands-agents/box",
        SandboxKind::DockerSandboxes => "https://docs.docker.com/ai/sandboxes/install/",
    }
}

/// The tool's label as a possessive: `Strands Box's`, `Docker Sandboxes'`.
fn possessive(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "Strands Box's",
        SandboxKind::DockerSandboxes => "Docker Sandboxes'",
    }
}

/// Whether anything wants the tool: it is the default sandbox, or an agent
/// runs in it.
pub fn sandbox_wanted<'a>(
    kind: SandboxKind,
    defaults: &AgentDefaults,
    agents: impl IntoIterator<Item = &'a Agent>,
) -> bool {
    defaults.isolation.sandbox.default == Some(kind)
        || agents.into_iter().any(|agent| {
            agent
                .sandbox
                .is_some_and(|sandbox| sandbox.provider == kind)
        })
}

/// A tool's line: its sentence, its mark, whether Check is offered, what the
/// tool warned of, and whether its install page is linked.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolLineVm {
    /// The tool.
    pub kind: SandboxKind,
    /// The sentence.
    pub text: String,
    /// The mark.
    pub mark: EngineMark,
    /// Whether the line has a Check button.
    pub check: bool,
    /// What the tool said that is worth showing, each its own line.
    pub warnings: Vec<String>,
    /// Whether the line links the tool's install page.
    pub install: bool,
}

/// The sentence and the warnings are what the daemon and the tool wrote: only
/// how many warnings there are is printed.
impl std::fmt::Debug for ToolLineVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolLineVm")
            .field("kind", &self.kind)
            .field("mark", &self.mark)
            .field("check", &self.check)
            .field("install", &self.install)
            .field("warnings", &self.warnings.len())
            .finish_non_exhaustive()
    }
}

/// The line of `kind` for the status the app holds (`None`: it could not be
/// read) and whether the tool is wanted. A status held while nothing wants
/// the tool is stale whatever state it holds, so the line says the tool is
/// not in use and offers no Check. A status without the tool (a daemon that
/// provides none) reads as not checked.
pub fn tool_line(kind: SandboxKind, status: Option<&ProgramsStatus>, wanted: bool) -> ToolLineVm {
    let label = kind.label();
    let unread = || {
        format!(
            "{} state could not be read from this runtime.",
            possessive(kind)
        )
    };
    let line = |text: String, mark, check| ToolLineVm {
        kind,
        text,
        mark,
        check,
        warnings: Vec::new(),
        install: false,
    };
    let Some(status) = status else {
        return line(unread(), EngineMark::Unknown, true);
    };
    if !wanted {
        let text = format!("{label} is checked only once it is chosen or an agent runs in it.");
        return line(text, EngineMark::Unknown, false);
    }
    let not_checked = || format!("{label} has not been checked yet. Press Check.");
    let Some(tool) = status.sandboxes.iter().find(|tool| tool.provider == kind) else {
        return line(not_checked(), EngineMark::Unknown, true);
    };
    let (text, mark) = match tool.state {
        SandboxState::Unknown => return line(not_checked(), EngineMark::Unknown, true),
        SandboxState::Ready => match &tool.version {
            Some(version) => (format!("{label} {version} is ready."), EngineMark::Ready),
            // The daemon sends the version with `ready` once a check read it;
            // the line must still say so without one.
            None => (format!("{label} is ready."), EngineMark::Ready),
        },
        _ => (
            tool.sentence.clone().unwrap_or_else(unread),
            EngineMark::Warning,
        ),
    };
    ToolLineVm {
        warnings: tool.warnings.clone(),
        install: matches!(
            tool.state,
            SandboxState::NotInstalled | SandboxState::TooOld
        ),
        ..line(text, mark, true)
    }
}

/// One of Strands Box's tool checkboxes.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolBoxVm {
    /// The tool's name.
    pub name: String,
    /// Whether the stored settings name it.
    pub checked: bool,
    /// Whether it cannot be changed: the only checked one.
    pub disabled: bool,
}

/// A name off the offered list is the owner's own value: it is not printed.
impl std::fmt::Debug for ToolBoxVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolBoxVm")
            .field("checked", &self.checked)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

/// The checkboxes for the stored tools: [`BOX_TOOLS`], then each stored name
/// off that list, in its stored order. The only checked box cannot be
/// unchecked, since Strands Box needs at least one tool.
pub fn tool_boxes(stored: &[String]) -> Vec<ToolBoxVm> {
    let mut names: Vec<&str> = BOX_TOOLS.to_vec();
    for name in stored {
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    let checked = |name: &str| stored.iter().any(|tool| tool == name);
    let only_one = names.iter().filter(|name| checked(name)).count() == 1;
    names
        .into_iter()
        .map(|name| ToolBoxVm {
            name: name.to_owned(),
            checked: checked(name),
            disabled: only_one && checked(name),
        })
        .collect()
}

/// The stored tools once the box `name` is pressed: a checked one is removed
/// unless it is the last, an unchecked one is added. The names are given in
/// the order the boxes show them.
pub fn toggled_tools(stored: &[String], name: &str) -> Vec<String> {
    let mut boxes = tool_boxes(stored);
    if !boxes.iter().any(|tool| tool.name == name) {
        boxes.push(ToolBoxVm {
            name: name.to_owned(),
            checked: false,
            disabled: false,
        });
    }
    boxes
        .into_iter()
        .filter(|tool| {
            if tool.name == name {
                !tool.checked || tool.disabled
            } else {
                tool.checked
            }
        })
        .map(|tool| tool.name)
        .collect()
}

/// One choice made in the part.
#[derive(Clone, PartialEq)]
pub enum SandboxChange {
    /// The radio: `None` is no sandbox.
    Default(Option<SandboxKind>),
    /// Strands Box's policy.
    Policy(BoxPolicy),
    /// Strands Box's tools.
    Tools(Vec<String>),
}

/// A tool's name may be the owner's own value: only how many there are is
/// printed.
impl std::fmt::Debug for SandboxChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Default(kind) => f.debug_tuple("Default").field(kind).finish(),
            Self::Policy(policy) => f.debug_tuple("Policy").field(policy).finish(),
            Self::Tools(tools) => f.debug_tuple("Tools").field(&tools.len()).finish(),
        }
    }
}

/// `stored` with the one member `change` names replaced.
pub fn with_sandbox_change(stored: &AgentDefaults, change: &SandboxChange) -> AgentDefaults {
    let mut changed = stored.clone();
    let sandbox = &mut changed.isolation.sandbox;
    match change {
        SandboxChange::Default(kind) => sandbox.default = *kind,
        SandboxChange::Policy(policy) => sandbox.strands_box.policy = *policy,
        SandboxChange::Tools(tools) => sandbox.strands_box.tools.clone_from(tools),
    }
    changed
}

/// Everything the part shows.
#[derive(Clone, PartialEq)]
pub struct SandboxGroupVm {
    /// The radio's choice: the stored default.
    pub selected: Option<SandboxKind>,
    /// Whether the container note shows.
    pub container_note: bool,
    /// Each tool's line, in [`SandboxKind::ALL`]'s order.
    pub tools: Vec<ToolLineVm>,
    /// Strands Box's stored policy.
    pub policy: BoxPolicy,
    /// Strands Box's tool checkboxes.
    pub boxes: Vec<ToolBoxVm>,
}

/// The tools' names are the owner's own values: only how many boxes there are
/// is printed.
impl std::fmt::Debug for SandboxGroupVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxGroupVm")
            .field("selected", &self.selected)
            .field("container_note", &self.container_note)
            .field("tools", &self.tools)
            .field("policy", &self.policy)
            .field("boxes", &self.boxes.len())
            .finish()
    }
}

/// The whole part for the stored defaults, the status the app holds and the
/// agents it lists.
pub fn sandbox_group<'a>(
    defaults: &AgentDefaults,
    status: Option<&ProgramsStatus>,
    agents: impl IntoIterator<Item = &'a Agent> + Clone,
) -> SandboxGroupVm {
    let sandbox = &defaults.isolation.sandbox;
    SandboxGroupVm {
        selected: sandbox.default,
        container_note: sandbox.default.is_some()
            && defaults.isolation.default == Isolation::Container,
        tools: SandboxKind::ALL
            .into_iter()
            .map(|kind| tool_line(kind, status, sandbox_wanted(kind, defaults, agents.clone())))
            .collect(),
        policy: sandbox.strands_box.policy,
        boxes: tool_boxes(&sandbox.strands_box.tools),
    }
}
