//! A borrowed view of a chat frame, its ids as text.

use std::borrow::Cow;

use helmsmith_protocol::agent::{ChatMessage, Role, TurnMode};
use helmsmith_protocol::chat::{ByeReason, ChatFrame, LiveKind, TurnError, TurnOutcome};
use helmsmith_protocol::parts::PartKind;
use serde_json::Value;

/// A frame as an encoder reads it. Ids are `Cow`: a golden script borrows
/// `"t1"`; [`FrameView::of`] owns each `MessageId`'s text.
#[derive(Debug, Clone, PartialEq)]
pub enum FrameView<'a> {
    TurnStarted {
        turn: Cow<'a, str>,
        mode: TurnMode,
    },
    Part(RowView<'a>),
    PartStarted {
        id: Cow<'a, str>,
        kind: LiveKind,
    },
    PartDelta {
        id: Cow<'a, str>,
        text: &'a str,
    },
    PartTokens {
        id: Cow<'a, str>,
        estimated_tokens: u64,
    },
    TurnEnded {
        turn: Cow<'a, str>,
        outcome: TurnOutcome,
        error: Option<&'a TurnError>,
    },
    Bye {
        reason: ByeReason,
    },
}

/// A stored row as an encoder reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct RowView<'a> {
    pub id: Cow<'a, str>,
    pub seq: u64,
    pub rev: u64,
    pub role: Role,
    pub kind: Option<PartKind>,
    /// The row's plain line.
    pub text: &'a str,
    pub part: Option<&'a Value>,
    pub open: bool,
}

impl<'a> RowView<'a> {
    /// The view of `message`.
    pub fn of(message: &'a ChatMessage) -> RowView<'a> {
        RowView {
            id: Cow::Owned(message.id.to_string()),
            seq: message.seq,
            rev: message.rev,
            role: message.role,
            kind: message.kind,
            text: &message.text,
            part: message.part.as_ref(),
            open: message.open,
        }
    }
}

impl<'a> FrameView<'a> {
    /// The view of `frame`.
    pub fn of(frame: &'a ChatFrame) -> FrameView<'a> {
        match frame {
            ChatFrame::TurnStarted { turn, mode } => FrameView::TurnStarted {
                turn: Cow::Owned(turn.to_string()),
                mode: *mode,
            },
            ChatFrame::Part { message } => FrameView::Part(RowView::of(message)),
            ChatFrame::PartStarted { id, kind } => FrameView::PartStarted {
                id: Cow::Owned(id.to_string()),
                kind: *kind,
            },
            ChatFrame::PartDelta { id, text } => FrameView::PartDelta {
                id: Cow::Owned(id.to_string()),
                text,
            },
            ChatFrame::PartTokens {
                id,
                estimated_tokens,
            } => FrameView::PartTokens {
                id: Cow::Owned(id.to_string()),
                estimated_tokens: *estimated_tokens,
            },
            ChatFrame::TurnEnded {
                turn,
                outcome,
                error,
            } => FrameView::TurnEnded {
                turn: Cow::Owned(turn.to_string()),
                outcome: *outcome,
                error: error.as_ref(),
            },
            ChatFrame::Bye { reason } => FrameView::Bye { reason: *reason },
        }
    }
}
