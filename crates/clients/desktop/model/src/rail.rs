//! What the rail's state names of the active agent's tools: which tools
//! there are, in the rail's order, their names, and how one is drawn. The
//! rule that lights each tool for an agent is the agents feature's. Also what
//! a tool's open alerts put on its button ([`AlertMark`]), in a level's token
//! ([`level_token`]).

use helmsmith_protocol::monitor::AlertLevel;

/// The agent's tools on the rail, top to bottom; a tool joins only once it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentTool {
    Intent,
    Files,
    ChangedFiles,
    Terminal,
}

/// How a tool is drawn: bright, or muted with the sentence that says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolLight {
    Bright,
    Muted(&'static str),
}

impl AgentTool {
    /// Every tool, in the rail's order.
    pub const ALL: [AgentTool; 4] = [
        AgentTool::Intent,
        AgentTool::Files,
        AgentTool::ChangedFiles,
        AgentTool::Terminal,
    ];

    /// The rail's tooltip for a bright tool, and its panel's title.
    pub fn label(self) -> &'static str {
        match self {
            AgentTool::Intent => "Intent",
            AgentTool::Files => "Files",
            AgentTool::ChangedFiles => "Changed files",
            AgentTool::Terminal => "Terminal",
        }
    }

    /// Whether the tool opens a center tab, not a right-dock panel.
    pub fn opens_a_tab(self) -> bool {
        matches!(self, AgentTool::Terminal)
    }
}

/// What a tool's open alerts come to: the worst level among them and how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertMark {
    pub level: AlertLevel,
    pub open: u32,
}

/// The theme token of a warning, which a table's `warn` tone is drawn in too.
pub const STATUS_WARN_TOKEN: &str = "status-warn";
/// The theme token of an error, which a table's `error` tone is drawn in too.
pub const STATUS_ERROR_TOKEN: &str = "status-error";

/// The theme token a level is drawn in: [`STATUS_WARN_TOKEN`] or
/// [`STATUS_ERROR_TOKEN`].
pub fn level_token(level: AlertLevel) -> &'static str {
    match level {
        AlertLevel::Warn => STATUS_WARN_TOKEN,
        AlertLevel::Alert => STATUS_ERROR_TOKEN,
    }
}
