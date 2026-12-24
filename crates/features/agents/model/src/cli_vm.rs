//! CLI mode's words: the chat header's Chat | CLI toggle, the lock line every view that does
//! not hold the CLI shows, the line while an ended CLI is brought into the chat, the agent
//! row's state, and the texts of CLI's notices.

use helmsmith_desktop_model::times::LocalZone;
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState};
use helmsmith_protocol::cli::{
    in_cli_sentence, CliNotice, CLEARED, COMPACTED, CUT, GAVE_UP, MOVED, NOT_CLAUDE_CODE,
    NOT_IN_A_BOX, NO_SESSION_YET, OPEN_ELSEWHERE, REWOUND,
};

/// The toggle's two sides.
pub const CHAT_SIDE: &str = "Chat";
pub const CLI_SIDE: &str = "CLI";
/// The toggle's tooltip while a turn runs.
pub const STOP_THE_TURN: &str = "Stop the turn to open CLI";
/// The hint above an open CLI: Claude Code's own questions are answered there.
pub const TRUST_HINT: &str = "Claude Code may ask you to trust a folder; answer in the terminal.";
/// The line while an ended CLI's work is brought into the chat.
pub const IMPORTING: &str = "Bringing CLI's work into the chat…";
/// The agent row's state while it is in CLI mode.
pub const CLI_STATE: &str = "CLI";

/// Which side the toggle is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliSide {
    Chat,
    Cli,
}

/// Who holds an agent's CLI in this app: this view, another view, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliHold {
    Here,
    Elsewhere,
    Nobody,
}

/// The toggle as the header draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliToggleVm {
    pub side: CliSide,
    pub chat_enabled: bool,
    pub cli_enabled: bool,
    /// The sentence that says why a side is off, or the last refusal's.
    pub tooltip: Option<String>,
}

/// The toggle of `agent`'s chat, held as `hold`; `refused` is the last refusal's sentence,
/// kept until the next press.
pub fn cli_toggle(agent: &Agent, hold: CliHold, refused: Option<&str>) -> CliToggleVm {
    if agent.in_cli.is_some() {
        if hold == CliHold::Elsewhere {
            return CliToggleVm {
                side: CliSide::Cli,
                chat_enabled: false,
                cli_enabled: false,
                tooltip: Some(OPEN_ELSEWHERE.to_owned()),
            };
        }
        return CliToggleVm {
            side: CliSide::Cli,
            chat_enabled: hold == CliHold::Here,
            cli_enabled: false,
            tooltip: refused.map(str::to_owned),
        };
    }
    let off = if agent.program != AgentProgram::ClaudeCode {
        Some(NOT_CLAUDE_CODE)
    } else if !agent.terminal_applies() {
        Some(NOT_IN_A_BOX)
    } else if agent.cli_waits_for_a_session() {
        Some(NO_SESSION_YET)
    } else if matches!(agent.state, AgentState::Working | AgentState::Quiet) {
        Some(STOP_THE_TURN)
    } else {
        None
    };
    CliToggleVm {
        side: CliSide::Chat,
        chat_enabled: true,
        cli_enabled: off.is_none(),
        tooltip: off
            .map(str::to_owned)
            .or_else(|| refused.map(str::to_owned)),
    }
}

/// The line every view that does not hold the CLI shows in the composer's place.
pub fn lock_line(name: &str) -> String {
    in_cli_sentence(name)
}

/// What a CLI notice says: the divider with its two times in the app's zone (`HH:MM`), the
/// others their sentences.
pub fn cli_notice_text(notice: &CliNotice, zone: &dyn LocalZone) -> String {
    match notice {
        CliNotice::Session {
            opened_at,
            ended_at,
        } => format!(
            "In CLI, {} to {}",
            zone.local(*opened_at).format("%H:%M"),
            zone.local(*ended_at).format("%H:%M")
        ),
        CliNotice::Rewound => REWOUND.to_owned(),
        CliNotice::Compacted => COMPACTED.to_owned(),
        CliNotice::Cleared => CLEARED.to_owned(),
        CliNotice::Moved => MOVED.to_owned(),
        CliNotice::Cut => CUT.to_owned(),
        CliNotice::GaveUp => GAVE_UP.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, FixedOffset, Utc};
    use helmsmith_protocol::agent::Isolation;
    use helmsmith_protocol::ids::TerminalId;

    use super::*;

    fn agent() -> Agent {
        serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "name": "Mercury",
            "color": {"l": 0.7, "c": 0.1, "h": 200.0},
            "repo_id": "00000000-0000-0000-0000-000000000002",
            "worktree_path": "/path/to/shop-web",
            "branch": "mercury",
            "harness_session_id": "0b6c-session",
            "state": "idle",
            "created_at": "2027-01-01T14:02:00Z",
            "closed_at": null
        }))
        .unwrap()
    }

    #[test]
    fn the_toggle_says_why_cli_is_off() {
        let on = |vm: CliToggleVm| (vm.side, vm.chat_enabled, vm.cli_enabled, vm.tooltip);
        let idle = agent();
        assert_eq!(
            on(cli_toggle(&idle, CliHold::Nobody, None)),
            (CliSide::Chat, true, true, None)
        );
        // An agent with no session opens CLI on a new one, but an intent's, whose start
        // sends its first message.
        let fresh = Agent {
            harness_session_id: None,
            ..agent()
        };
        assert_eq!(
            on(cli_toggle(&fresh, CliHold::Nobody, None)),
            (CliSide::Chat, true, true, None)
        );
        let starting = Agent {
            intent_id: Some(helmsmith_protocol::ids::IntentId::new()),
            ..fresh
        };
        assert_eq!(
            on(cli_toggle(&starting, CliHold::Nobody, None)),
            (CliSide::Chat, true, false, Some(NO_SESSION_YET.into()))
        );
        let working = Agent {
            state: AgentState::Working,
            ..agent()
        };
        assert_eq!(
            on(cli_toggle(&working, CliHold::Nobody, None)),
            (
                CliSide::Chat,
                true,
                false,
                Some("Stop the turn to open CLI".into())
            )
        );
        let agy = Agent {
            program: AgentProgram::Agy,
            ..agent()
        };
        assert_eq!(
            cli_toggle(&agy, CliHold::Nobody, None).tooltip.as_deref(),
            Some("CLI mode is for Claude Code agents for now.")
        );
        let boxed = Agent {
            isolation: Isolation::Container,
            ..agent()
        };
        assert_eq!(
            cli_toggle(&boxed, CliHold::Nobody, None).tooltip.as_deref(),
            Some("CLI mode is not available for an agent in a container or a sandbox yet.")
        );
        let in_cli = Agent {
            in_cli: Some(TerminalId::new()),
            ..agent()
        };
        assert_eq!(
            on(cli_toggle(&in_cli, CliHold::Here, None)),
            (CliSide::Cli, true, false, None)
        );
        assert_eq!(
            on(cli_toggle(&in_cli, CliHold::Elsewhere, None)),
            (
                CliSide::Cli,
                false,
                false,
                Some("CLI is open in another window.".into())
            )
        );
        let refused = "CLI mode cannot open now: this runtime's limits are holding new work.";
        assert_eq!(
            cli_toggle(&idle, CliHold::Nobody, Some(refused))
                .tooltip
                .as_deref(),
            Some(refused)
        );
    }

    #[test]
    fn a_row_in_cli_reads_cli() {
        use crate::agent_rows_vm::agent_rows_with;
        use helmsmith_desktop_model::workspaces::RuntimeShape;
        use helmsmith_programs_model::programs_vm::RowPrograms;
        let in_cli = Agent {
            in_cli: Some(TerminalId::new()),
            ..agent()
        };
        let rows = agent_rows_with(
            [&in_cli],
            None,
            &[],
            |_| None,
            &RowPrograms::default(),
            RuntimeShape::Circle,
            None,
        );
        assert_eq!(rows[0].state_label, CLI_STATE);
        assert!(
            rows[0].a11y_label.contains(", CLI"),
            "{}",
            rows[0].a11y_label
        );
    }

    #[test]
    fn a_transcript_tells_a_cli_row_and_its_notice() {
        use crate::chat_vm::Transcript;
        use helmsmith_protocol::agent::{ChatMessage, Role};
        let divider = CliNotice::Session {
            opened_at: "2027-01-01T14:02:00Z".parse().unwrap(),
            ended_at: "2027-01-01T14:31:00Z".parse().unwrap(),
        };
        let row = |seq: u64, from_cli: bool, part: Option<serde_json::Value>| ChatMessage {
            id: helmsmith_protocol::ids::MessageId::new(),
            agent_id: agent().id,
            seq,
            role: if part.is_some() {
                Role::Tool
            } else {
                Role::User
            },
            text: "x".into(),
            created_at: "2027-01-01T14:02:00Z".parse().unwrap(),
            mode: None,
            kind: part
                .as_ref()
                .map(|_| helmsmith_protocol::parts::PartKind::Notice)
                .or(Some(helmsmith_protocol::parts::PartKind::Text)),
            part,
            open: false,
            rev: 0,
            updated_at: None,
            from_cli,
        };
        let notice = serde_json::json!({
            "title": "In CLI, 14:02 UTC to 14:31 UTC",
            "severity": "info",
            "_meta": {"source": "cli", "more": false, "cli": divider}
        });
        let mut transcript = Transcript::default();
        transcript.take(vec![row(1, false, None), row(2, true, Some(notice))]);
        assert!(!transcript.from_cli(1));
        assert!(transcript.from_cli(2));
        assert_eq!(transcript.cli_notice(2), Some(divider));
        assert_eq!(transcript.cli_notice(1), None);
    }

    #[test]
    fn the_lock_line_names_the_agent() {
        assert_eq!(lock_line("Mercury"), "Mercury is in CLI mode.");
    }

    struct Plus2;

    impl LocalZone for Plus2 {
        fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
            let zone = FixedOffset::east_opt(2 * 3600).unwrap();
            at.with_timezone(&zone)
        }
    }

    #[test]
    fn the_divider_is_drawn_in_the_app_s_zone() {
        let notice = CliNotice::Session {
            opened_at: "2027-01-01T14:02:00Z".parse().unwrap(),
            ended_at: "2027-01-01T14:31:00Z".parse().unwrap(),
        };
        assert_eq!(cli_notice_text(&notice, &Plus2), "In CLI, 16:02 to 16:31");
        assert_eq!(cli_notice_text(&CliNotice::Rewound, &Plus2), REWOUND);
    }
}
