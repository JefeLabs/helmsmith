//! Helmsmith's chat protocol: the frames a turn is told in, in the order
//! things happened. A stored row comes as a `part` frame holding the
//! [`ChatMessage`] the list route and the event feed carry; a live text or
//! thought comes as `part_started` and its deltas until its row arrives.
//!
//! The AI SDK stream and AG-UI are encodings of these frames, made by the
//! chat adapters; the frames themselves are this crate's.
//!
//! A frame's `Debug` prints its type and ids only, never a text or a part.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::agent::{ChatMessage, TurnMode};
use crate::ids::MessageId;

/// The chat protocol's version, for readers not built with the daemon. It
/// is a draft until the desktop draws every built kind from it.
pub const CHAT_VERSION: &str = "1.0-draft";

/// The code of a failed turn's error.
pub const TURN_FAILED: &str = "turn_failed";

/// The sentence of a failed turn's error.
pub const TURN_FAILED_SENTENCE: &str = "The agent stopped unexpectedly.";

/// One frame of an agent's chat stream.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatFrame {
    /// A turn began. Its id is the person's message that started it.
    TurnStarted { turn: MessageId, mode: TurnMode },
    /// A stored row, new or changed.
    Part { message: Box<ChatMessage> },
    /// A live text or thought begins, empty.
    PartStarted { id: MessageId, kind: LiveKind },
    /// More of a live part.
    PartDelta { id: MessageId, text: String },
    /// A running thought's count of tokens. Drawn, never kept.
    PartTokens {
        id: MessageId,
        estimated_tokens: u64,
    },
    /// The turn ended, after its last row.
    TurnEnded {
        turn: MessageId,
        outcome: TurnOutcome,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<TurnError>,
    },
    /// The daemon closes the stream.
    Bye { reason: ByeReason },
}

impl ChatFrame {
    /// Every frame's type, in the order of the enum.
    pub const TYPES: [&'static str; 7] = [
        "turn_started",
        "part",
        "part_started",
        "part_delta",
        "part_tokens",
        "turn_ended",
        "bye",
    ];

    /// The frame's `type` on the wire.
    pub fn type_name(&self) -> &'static str {
        match self {
            ChatFrame::TurnStarted { .. } => "turn_started",
            ChatFrame::Part { .. } => "part",
            ChatFrame::PartStarted { .. } => "part_started",
            ChatFrame::PartDelta { .. } => "part_delta",
            ChatFrame::PartTokens { .. } => "part_tokens",
            ChatFrame::TurnEnded { .. } => "turn_ended",
            ChatFrame::Bye { .. } => "bye",
        }
    }
}

impl fmt::Debug for ChatFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChatFrame::TurnStarted { turn, mode } => f
                .debug_struct("TurnStarted")
                .field("turn", turn)
                .field("mode", mode)
                .finish(),
            ChatFrame::Part { message } => f
                .debug_struct("Part")
                .field("id", &message.id)
                .field("seq", &message.seq)
                .field("rev", &message.rev)
                .field("kind", &message.kind)
                .finish(),
            ChatFrame::PartStarted { id, kind } => f
                .debug_struct("PartStarted")
                .field("id", id)
                .field("kind", kind)
                .finish(),
            ChatFrame::PartDelta { id, text } => f
                .debug_struct("PartDelta")
                .field("id", id)
                .field("text", &text.len())
                .finish(),
            ChatFrame::PartTokens {
                id,
                estimated_tokens,
            } => f
                .debug_struct("PartTokens")
                .field("id", id)
                .field("estimated_tokens", estimated_tokens)
                .finish(),
            ChatFrame::TurnEnded {
                turn,
                outcome,
                error,
            } => f
                .debug_struct("TurnEnded")
                .field("turn", turn)
                .field("outcome", outcome)
                .field("error", &error.as_ref().map(|e| e.code.as_str()))
                .finish(),
            ChatFrame::Bye { reason } => f.debug_struct("Bye").field("reason", reason).finish(),
        }
    }
}

/// The kinds of part that stream live before their row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LiveKind {
    Text,
    Thought,
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    Stopped,
    Failed,
}

/// A failed turn's error: a fixed code and a fixed sentence. The program's
/// own words, when it gave any, are a stored row of the turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnError {
    pub code: String,
    pub message: String,
}

impl TurnError {
    /// The error of a turn whose program stopped unexpectedly.
    pub fn turn_failed() -> TurnError {
        TurnError {
            code: TURN_FAILED.to_owned(),
            message: TURN_FAILED_SENTENCE.to_owned(),
        }
    }
}

/// Why the daemon closes a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ByeReason {
    /// The reader fell behind the turn.
    Lagged,
    /// The agent was closed.
    AgentClosed,
    /// The daemon is closing.
    Closing,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_frame_s_type_is_its_word_on_the_wire() {
        let id = MessageId(uuid::Uuid::from_u128(1));
        let frames = [
            ChatFrame::TurnStarted {
                turn: id,
                mode: TurnMode::Agent,
            },
            ChatFrame::PartStarted {
                id,
                kind: LiveKind::Text,
            },
            ChatFrame::PartDelta {
                id,
                text: "a".into(),
            },
            ChatFrame::PartTokens {
                id,
                estimated_tokens: 3,
            },
            ChatFrame::TurnEnded {
                turn: id,
                outcome: TurnOutcome::Completed,
                error: None,
            },
            ChatFrame::Bye {
                reason: ByeReason::Lagged,
            },
        ];
        for frame in frames {
            let written = serde_json::to_value(&frame).unwrap();
            assert_eq!(written["type"], json!(frame.type_name()));
            assert!(ChatFrame::TYPES.contains(&frame.type_name()));
        }
    }

    #[test]
    fn a_completed_turn_s_end_holds_no_error_field() {
        let id = MessageId(uuid::Uuid::from_u128(1));
        let written = serde_json::to_value(ChatFrame::TurnEnded {
            turn: id,
            outcome: TurnOutcome::Completed,
            error: None,
        })
        .unwrap();
        assert_eq!(
            written,
            json!({"type": "turn_ended", "turn": "00000000-0000-0000-0000-000000000001", "outcome": "completed"})
        );
        let failed = serde_json::to_value(ChatFrame::TurnEnded {
            turn: id,
            outcome: TurnOutcome::Failed,
            error: Some(TurnError::turn_failed()),
        })
        .unwrap();
        assert_eq!(
            failed["error"],
            json!({"code": "turn_failed", "message": "The agent stopped unexpectedly."})
        );
    }
}
