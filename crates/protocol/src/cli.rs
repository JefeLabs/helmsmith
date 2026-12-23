//! CLI mode: an agent's own Claude Code session run as the interactive program in a terminal,
//! in place of its chat. What CLI does is brought into the chat when it ends; these are the
//! words, codes and notices of that.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What a notice brought in from CLI says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CliNotice {
    /// The divider before what one CLI did: when it was opened and when it ended.
    Session {
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        opened_at: DateTime<Utc>,
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        ended_at: DateTime<Utc>,
    },
    /// The session was rewound in CLI: the agent no longer remembers the messages above.
    Rewound,
    /// The session's context was compacted in CLI.
    Compacted,
    /// The context was cleared in CLI, and CLI went on in the session the log names.
    Cleared,
    /// CLI left the agent's session for one its log does not name.
    Moved,
    /// CLI ended during a reply.
    Cut,
    /// CLI's work could not be brought into the chat.
    GaveUp,
}

/// The error code of an open of CLI that is refused.
pub const CLI_UNAVAILABLE: &str = "cli_unavailable";
/// The error code of a sidekick refused while its folder is in CLI mode.
pub const SIDEKICK_IN_CLI: &str = "sidekick_in_cli";
/// A CLI notice's source in its `_meta`.
pub const CLI_SOURCE: &str = "cli";

/// CLI refused for an agent whose program is not Claude Code.
pub const NOT_CLAUDE_CODE: &str = "CLI mode is for Claude Code agents for now.";
/// CLI refused for an agent in a container or a sandbox.
pub const NOT_IN_A_BOX: &str =
    "CLI mode is not available for an agent in a container or a sandbox yet.";
/// CLI refused for a flow run's step agent.
pub const NOT_A_FLOW_STEP: &str = "A flow run's step agent has no CLI mode.";
/// CLI refused for an agent that has no session yet.
pub const NO_SESSION_YET: &str =
    "CLI mode opens once the agent has a session: send it a message first.";
/// CLI refused for an agent an operation made, until its first turn has ended.
pub const AUTOMATIC_START: &str =
    "This agent is starting an automatic task; try CLI when it's done.";
/// CLI refused while a sidekick runs in the agent's folder.
pub const BESIDE_A_SIDEKICK: &str = "CLI mode cannot open while a sidekick runs in this folder.";
/// CLI refused while the end of the last one is not stored.
pub const LAST_CLI_UNSETTLED: &str =
    "CLI mode cannot open now: the last CLI's end is not stored yet.";
/// CLI refused while the runtime's limits hold new work.
pub const LIMITS_HOLD: &str =
    "CLI mode cannot open now: this runtime's limits are holding new work.";
/// A close refused while CLI is open.
pub const CLOSE_IN_CLI: &str = "End CLI first; its work is brought into the chat.";
/// A sidekick refused while its folder is in CLI mode.
pub const SIDEKICK_IN_CLI_SENTENCE: &str =
    "A sidekick cannot open while this folder is in CLI mode.";
/// The toggle's tooltip in a window that does not hold the CLI.
pub const OPEN_ELSEWHERE: &str = "CLI is open in another window.";
/// The notice of a rewind in CLI.
pub const REWOUND: &str =
    "Rewound in CLI: the agent no longer remembers the messages above this line.";
/// The notice of a compaction in CLI.
pub const COMPACTED: &str = "Context compacted in CLI";
/// The notice of a clear in CLI that went on in a session its log names.
pub const CLEARED: &str = "Context cleared in CLI";
/// The notice of CLI leaving for a session its log does not name.
pub const MOVED: &str = "CLI moved to another session; its work there is not in the chat.";
/// The notice of CLI ended during a reply.
pub const CUT: &str = "CLI ended during a reply";
/// The notice of an import given up.
pub const GAVE_UP: &str =
    "CLI's work could not be brought into the chat. The agent's session still holds it.";

/// The sentence of a message (or any turn) refused while the agent is in CLI mode.
pub fn in_cli_sentence(name: &str) -> String {
    format!("{name} is in CLI mode.")
}

/// The divider's stored title, in UTC: `In CLI, 14:02 UTC to 14:31 UTC`.
pub fn divider_title(opened_at: DateTime<Utc>, ended_at: DateTime<Utc>) -> String {
    format!(
        "In CLI, {} UTC to {} UTC",
        opened_at.format("%H:%M"),
        ended_at.format("%H:%M")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{Agent, ChatMessage};
    use crate::parts::{Notice, NoticeMeta, NoticeSeverity};
    use serde_json::json;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn an_agent_without_in_cli_reads_as_none() {
        let agent: Agent = serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "name": "Mercury",
            "color": {"l": 0.7, "c": 0.1, "h": 200.0},
            "repo_id": "00000000-0000-0000-0000-000000000002",
            "worktree_path": "/path/to/shop-web",
            "branch": "mercury",
            "harness_session_id": null,
            "state": "idle",
            "created_at": "2027-01-01T14:02:00Z",
            "closed_at": null
        }))
        .unwrap();
        assert_eq!(agent.in_cli, None);
    }

    #[test]
    fn a_message_without_from_cli_reads_as_false() {
        let message: ChatMessage = serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000003",
            "agent_id": "00000000-0000-0000-0000-000000000001",
            "seq": 1,
            "role": "user",
            "text": "hello",
            "created_at": "2027-01-01T14:02:00Z"
        }))
        .unwrap();
        assert!(!message.from_cli);
    }

    #[test]
    fn a_cli_notice_writes_its_kind() {
        assert_eq!(
            serde_json::to_value(CliNotice::Rewound).unwrap(),
            json!({"kind": "rewound"})
        );
        assert_eq!(
            serde_json::to_value(CliNotice::Moved).unwrap(),
            json!({"kind": "moved"})
        );
        let session = CliNotice::Session {
            opened_at: at("2027-01-01T14:02:00Z"),
            ended_at: at("2027-01-01T14:31:00Z"),
        };
        let written = serde_json::to_value(session).unwrap();
        assert_eq!(
            written,
            json!({
                "kind": "session",
                "opened_at": "2027-01-01T14:02:00Z",
                "ended_at": "2027-01-01T14:31:00Z"
            })
        );
        assert_eq!(
            serde_json::from_value::<CliNotice>(written).unwrap(),
            session
        );
    }

    #[test]
    fn a_notice_without_cli_writes_no_cli_key() {
        let notice = Notice {
            title: "Signed in again.".into(),
            severity: NoticeSeverity::Info,
            meta: NoticeMeta {
                source: "sign_in".into(),
                more: false,
                cli: None,
            },
        };
        let written = serde_json::to_value(&notice).unwrap();
        assert!(written["_meta"].get("cli").is_none(), "{written}");
        let with_cli = Notice {
            meta: NoticeMeta {
                source: CLI_SOURCE.into(),
                more: false,
                cli: Some(CliNotice::Cut),
            },
            ..notice
        };
        let written = serde_json::to_value(&with_cli).unwrap();
        assert_eq!(written["_meta"]["cli"], json!({"kind": "cut"}));
    }

    #[test]
    fn the_divider_title_is_in_utc() {
        assert_eq!(
            divider_title(at("2027-01-01T14:02:00Z"), at("2027-01-01T14:31:00Z")),
            "In CLI, 14:02 UTC to 14:31 UTC"
        );
    }

    #[test]
    fn the_lock_and_the_close_have_their_sentences() {
        assert_eq!(in_cli_sentence("Mercury"), "Mercury is in CLI mode.");
        assert_eq!(
            CLOSE_IN_CLI,
            "End CLI first; its work is brought into the chat."
        );
    }
}
