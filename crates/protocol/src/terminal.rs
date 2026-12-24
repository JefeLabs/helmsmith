//! An agent's terminals: shells its daemon runs in the agent's folder, as
//! `/v1/agents/{id}/terminals` answers them, and the frames of a terminal's socket.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, TerminalId};

/// The most terminals one agent has at a time.
pub const MAX_TERMINALS_PER_AGENT: usize = 4;
/// The most terminals one daemon runs at a time.
pub const MAX_TERMINALS: usize = 16;
/// The most bytes one binary frame carries, either way.
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
/// The most bytes the daemon keeps of a terminal's output to send again at an attach.
pub const REPLAY_BYTES: usize = 256 * 1024;
/// A terminal's columns and its rows are each at most this.
pub const MAX_TERMINAL_SIDE: u16 = 1000;
/// The WebSocket close code a socket gets when another attach takes the terminal.
pub const CLOSE_TAKEN_OVER: u16 = 4001;

/// A terminal's size, in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

impl TerminalSize {
    /// Whether each side is between 1 and [`MAX_TERMINAL_SIDE`].
    pub fn is_valid(self) -> bool {
        let sides = 1..=MAX_TERMINAL_SIDE;
        sides.contains(&self.cols) && sides.contains(&self.rows)
    }
}

/// What a terminal runs: a shell, a sidekick (a fresh, interactive Claude Code session in the
/// agent's folder, with the runtime's Claude Code sign-in), or the agent's CLI. A sidekick is
/// not the agent: it shares only the folder's files. A CLI is the agent's own session, at most
/// one per agent, built by the daemon as a turn's process is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TerminalKind {
    #[default]
    Shell,
    Sidekick,
    /// The agent's own Claude Code session, run as the interactive program (CLI mode).
    Cli,
}

/// The body of `POST /v1/agents/{id}/terminals`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OpenTerminalRequest {
    pub size: TerminalSize,
    /// A shell when left out.
    #[serde(default)]
    pub kind: TerminalKind,
}

/// One running terminal of an agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Terminal {
    pub id: TerminalId,
    pub agent_id: AgentId,
    /// The size it was last given.
    pub size: TerminalSize,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    /// Whether a socket is attached to it now.
    pub attached: bool,
    /// What it runs; a shell when left out.
    #[serde(default)]
    pub kind: TerminalKind,
}

/// An agent's running terminals, oldest first (`GET /v1/agents/{id}/terminals`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TerminalList {
    pub terminals: Vec<Terminal>,
}

/// A text frame a client sends on a terminal's socket. What is typed goes in
/// binary frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalClientFrame {
    /// The terminal's new size.
    Resize { cols: u16, rows: u16 },
}

/// A text frame the daemon sends on a terminal's socket. The shell's output
/// goes in binary frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalServerFrame {
    /// Sent once, first. The next `bytes` bytes of binary frames are the
    /// replay, and every byte after them is live: a client draws the replay
    /// without answering it. `cut`: older output was no longer kept.
    Replay { cut: bool, bytes: u64 },
    /// This many bytes the client sent were not given to the shell, which
    /// does not read its input.
    InputDropped { bytes: u64 },
    /// The last frame before the socket closes. `code`: the shell's exit
    /// code; `None` when it was killed or closed.
    Ended { code: Option<i32> },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_without_a_kind_is_a_shell() {
        let open: OpenTerminalRequest =
            serde_json::from_str(r#"{"size":{"cols":80,"rows":24}}"#).unwrap();
        assert_eq!(open.kind, TerminalKind::Shell);
    }

    #[test]
    fn a_sidekick_open_reads_as_the_wire_has_it() {
        let open: OpenTerminalRequest =
            serde_json::from_str(r#"{"size":{"cols":80,"rows":24},"kind":"sidekick"}"#).unwrap();
        assert_eq!(open.kind, TerminalKind::Sidekick);
        let back = serde_json::to_value(&open).unwrap();
        assert_eq!(back["kind"], "sidekick");
    }

    #[test]
    fn a_cli_open_reads_as_the_wire_has_it() {
        let open: OpenTerminalRequest =
            serde_json::from_str(r#"{"size":{"cols":80,"rows":24},"kind":"cli"}"#).unwrap();
        assert_eq!(open.kind, TerminalKind::Cli);
        let back = serde_json::to_value(&open).unwrap();
        assert_eq!(back["kind"], "cli");
    }

    #[test]
    fn a_resize_frame_reads_as_the_wire_has_it() {
        let frame: TerminalClientFrame =
            serde_json::from_str(r#"{"type":"resize","cols":120,"rows":40}"#).unwrap();
        assert_eq!(
            frame,
            TerminalClientFrame::Resize {
                cols: 120,
                rows: 40
            }
        );
    }

    #[test]
    fn the_server_frames_write_as_the_wire_has_them() {
        let ended = serde_json::to_string(&TerminalServerFrame::Ended { code: Some(0) }).unwrap();
        assert_eq!(ended, r#"{"type":"ended","code":0}"#);
        let killed = serde_json::to_string(&TerminalServerFrame::Ended { code: None }).unwrap();
        assert_eq!(killed, r#"{"type":"ended","code":null}"#);
        let dropped =
            serde_json::to_string(&TerminalServerFrame::InputDropped { bytes: 12 }).unwrap();
        assert_eq!(dropped, r#"{"type":"input_dropped","bytes":12}"#);
    }

    #[test]
    fn the_replay_frame_names_its_length() {
        let replay = serde_json::to_string(&TerminalServerFrame::Replay {
            cut: true,
            bytes: 4096,
        })
        .unwrap();
        assert_eq!(replay, r#"{"type":"replay","cut":true,"bytes":4096}"#);
        let read: TerminalServerFrame = serde_json::from_str(&replay).unwrap();
        assert_eq!(
            read,
            TerminalServerFrame::Replay {
                cut: true,
                bytes: 4096
            }
        );
    }

    #[test]
    fn a_size_is_valid_only_between_one_and_the_side_limit() {
        assert!(TerminalSize { cols: 1, rows: 1 }.is_valid());
        assert!(TerminalSize {
            cols: 1000,
            rows: 1000
        }
        .is_valid());
        assert!(!TerminalSize { cols: 0, rows: 24 }.is_valid());
        assert!(!TerminalSize { cols: 80, rows: 0 }.is_valid());
        assert!(!TerminalSize {
            cols: 80,
            rows: 1001
        }
        .is_valid());
    }
}
