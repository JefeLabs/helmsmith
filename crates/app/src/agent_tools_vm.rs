//! The active agent's tools on the rail, as a model: which tools there are, in the rail's
//! order, and whether each is bright or muted for the agent, with the sentence that says why.
//! Each tool keeps its own rule in [`AgentTool::light`], so the rail, the shell and the panels
//! never ask which tool it is to decide whether it applies.

use smithagents_core::agent::{Agent, Repo};

/// A muted tool's hover, and a shown panel's line, with no active agent.
pub const NO_AGENT: &str = "Open an agent's chat to use its tools.";
/// A muted `Files` or `Changed files`, for an agent in a container or a sandbox.
pub const UNAVAILABLE: &str = "Not available yet for an agent in a container or a sandbox.";
/// A muted `Changed files`, for a repository without source control.
pub const NO_SOURCE_CONTROL: &str = "This repository was added without source control.";
/// A muted `Intent`.
pub const NO_INTENT: &str = "This agent is not working on an intent.";
/// An empty changes list.
pub const NO_CHANGES: &str = "No changes yet.";
/// Under a folder cut at the daemon's bound.
pub const FOLDER_CUT: &str = "Only the first 2,000 entries are shown.";
/// Under a changes list cut at the daemon's bound.
pub const CHANGES_CUT: &str = "Only the first 1,000 changed files are shown.";
/// A read that failed, whatever the reason.
pub const READ_FAILED: &str = "Could not read the agent's files. Press ↻ to try again.";
/// The Intent panel's button.
pub const OPEN_IN_INTENTS: &str = "Open in Intents";
/// The refresh button's hover.
pub const REFRESH: &str = "Refresh";

/// The agent's tools on the rail, top to bottom; a tool joins only once it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentTool {
    Intent,
    Files,
    ChangedFiles,
}

/// What a tool's rule reads of the active agent.
pub struct ToolSubject<'a> {
    pub agent: &'a Agent,
    /// The agent's repository, as far as the app knows it.
    pub repo: Option<&'a Repo>,
    /// The app knows the intent the agent works on.
    pub intent_known: bool,
}

/// How a tool is drawn: bright, or muted with the sentence that says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolLight {
    Bright,
    Muted(&'static str),
}

impl AgentTool {
    /// Every tool, in the rail's order.
    pub const ALL: [AgentTool; 3] = [AgentTool::Intent, AgentTool::Files, AgentTool::ChangedFiles];

    /// The rail's tooltip for a bright tool, and its panel's title.
    pub fn label(self) -> &'static str {
        match self {
            AgentTool::Intent => "Intent",
            AgentTool::Files => "Files",
            AgentTool::ChangedFiles => "Changed files",
        }
    }

    /// Whether the tool is bright for `subject`, the active agent; with none, every tool is
    /// muted with [`NO_AGENT`]. When several reasons apply, the first in this order says
    /// why: a container or a sandbox, then no source control.
    pub fn light(self, subject: Option<&ToolSubject<'_>>) -> ToolLight {
        let Some(subject) = subject else {
            return ToolLight::Muted(NO_AGENT);
        };
        let readable = subject.agent.folder_is_readable();
        match self {
            // Whatever the intent's state: a finished intent still lights it.
            AgentTool::Intent if subject.agent.intent_id.is_some() && subject.intent_known => {
                ToolLight::Bright
            }
            AgentTool::Intent => ToolLight::Muted(NO_INTENT),
            AgentTool::Files | AgentTool::ChangedFiles if !readable => {
                ToolLight::Muted(UNAVAILABLE)
            }
            AgentTool::Files => ToolLight::Bright,
            // A repository the app does not know is taken as one without source control.
            AgentTool::ChangedFiles if subject.repo.is_none_or(Repo::is_plain) => {
                ToolLight::Muted(NO_SOURCE_CONTROL)
            }
            AgentTool::ChangedFiles => ToolLight::Bright,
        }
    }
}
