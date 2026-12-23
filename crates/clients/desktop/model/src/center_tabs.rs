//! The center's tabs: an agent's chat, a document of its folder, or one of its terminals. A
//! tab is an opaque key: a document is named by a number the tabs give it, so no path is in
//! an effect, a log line or a tab's `Debug`; a terminal by its slot among the agent's
//! terminal tabs.

use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::ids::AgentId;

/// A document tab's number, given by the tabs as it opens: unique while the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocumentId(pub u64);

/// One tab of the center.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CenterTab {
    Chat(AgentId),
    Document {
        agent: AgentId,
        id: DocumentId,
    },
    /// The agent's terminal tab number `slot`, from 0: the tab the rail opens is 0.
    Terminal {
        agent: AgentId,
        slot: u8,
    },
}

impl CenterTab {
    /// The agent the tab is of.
    pub fn agent(self) -> AgentId {
        match self {
            Self::Chat(agent) | Self::Document { agent, .. } | Self::Terminal { agent, .. } => {
                agent
            }
        }
    }

    /// The tab's part of an element's id: a chat's is its agent's id, as it always was; a
    /// document's `{agent}-doc-{id}`; a terminal's `{agent}-term-{slot}`.
    pub fn element_key(self) -> String {
        match self {
            Self::Chat(agent) => agent.to_string(),
            Self::Document { agent, id } => format!("{agent}-doc-{}", id.0),
            Self::Terminal { agent, slot } => format!("{agent}-term-{slot}"),
        }
    }

    /// Whether the tab is a chat.
    pub fn is_chat(self) -> bool {
        matches!(self, Self::Chat(_))
    }
}

/// An agent's chat.
impl From<AgentId> for CenterTab {
    fn from(agent: AgentId) -> Self {
        Self::Chat(agent)
    }
}

/// A terminal tab's title: `Terminal · Mercury`; from slot 1, `Terminal 2 · Mercury`.
pub fn terminal_title(agent_title: &str, slot: u8) -> String {
    match slot {
        0 => format!("Terminal · {agent_title}"),
        _ => format!("Terminal {} · {agent_title}", u16::from(slot) + 1),
    }
}

/// The `+` menu's entry that opens a sidekick, and the chat's Sidekick button's tooltip.
pub const NEW_SIDEKICK: &str = "Sidekick: Claude Code here";
/// Why no new terminal opens for an agent with all its terminal tabs open: the `+`'s tooltip
/// and the chat's Sidekick button's.
pub const AT_MOST_FOUR: &str = "An agent has at most 4 terminals.";

/// A sidekick tab's title: `Sidekick · Mercury` for the agent's first open sidekick (`rank`
/// 1), else `Sidekick 2 · Mercury`, numbered by its rank among the agent's open sidekicks.
pub fn sidekick_title(agent_title: &str, rank: usize) -> String {
    match rank {
        0 | 1 => format!("Sidekick · {agent_title}"),
        _ => format!("Sidekick {rank} · {agent_title}"),
    }
}

/// A document tab's title: its file's name, and ` (diff)` after a diff's.
pub fn document_title(document: &DocumentRef) -> String {
    match document {
        DocumentRef::File { .. } => document.name().to_owned(),
        DocumentRef::Diff { .. } => format!("{} (diff)", document.name()),
    }
}

/// A document tab's hover text: its path.
pub fn document_hover(document: &DocumentRef) -> String {
    document.path().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_hover_texts() {
        let file = DocumentRef::File {
            path: "src/login.rs".into(),
        };
        assert_eq!(document_title(&file), "login.rs");
        assert_eq!(document_hover(&file), "src/login.rs");
        let diff = DocumentRef::Diff {
            copy: "alpha".into(),
            path: "src/login.rs".into(),
            from: None,
        };
        assert_eq!(document_title(&diff), "login.rs (diff)");
        assert_eq!(document_hover(&diff), "src/login.rs");
    }

    #[test]
    fn a_tab_knows_its_agent() {
        let agent = AgentId::new();
        assert_eq!(CenterTab::Chat(agent).agent(), agent);
        let document = CenterTab::Document {
            agent,
            id: DocumentId(3),
        };
        assert_eq!(document.agent(), agent);
        assert_eq!(CenterTab::from(agent), CenterTab::Chat(agent));
    }

    #[test]
    fn a_terminal_tab_knows_its_agent_and_its_key() {
        let mercury = AgentId::new();
        let tab = CenterTab::Terminal {
            agent: mercury,
            slot: 1,
        };
        assert_eq!(tab.agent(), mercury);
        assert_eq!(tab.element_key(), format!("{mercury}-term-1"));
        assert!(!tab.is_chat());
        assert_eq!(terminal_title("Mercury", 0), "Terminal · Mercury");
        assert_eq!(terminal_title("Mercury", 1), "Terminal 2 · Mercury");
        assert_eq!(terminal_title("Mercury", 3), "Terminal 4 · Mercury");
        assert_eq!(sidekick_title("Mercury", 1), "Sidekick · Mercury");
        assert_eq!(sidekick_title("Mercury", 2), "Sidekick 2 · Mercury");
    }

    #[test]
    fn a_chat_s_element_key_is_its_agent_s_id() {
        let agent = AgentId::new();
        assert_eq!(CenterTab::Chat(agent).element_key(), agent.to_string());
        let document = CenterTab::Document {
            agent,
            id: DocumentId(3),
        };
        assert_eq!(document.element_key(), format!("{agent}-doc-3"));
    }
}
