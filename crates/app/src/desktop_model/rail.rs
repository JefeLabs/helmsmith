//! What the rail's state names of the active agent's tools: which tools
//! there are, in the rail's order, their names, and how one is drawn. The
//! rule that lights each tool for an agent is the agents feature's.

/// The agent's tools on the rail, top to bottom; a tool joins only once it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentTool {
    Intent,
    Files,
    ChangedFiles,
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
}
