//! A borrowed view of a chat frame, its ids as text. A view's `Debug`
//! prints its type, ids, kinds and lengths, never a text or a part.

use std::borrow::Cow;
use std::fmt;

use helmsmith_protocol::agent::{ChatMessage, Role, TurnMode};
use helmsmith_protocol::chat::{ByeReason, ChatFrame, LiveKind, TurnError, TurnOutcome};
use helmsmith_protocol::parts::PartKind;
use serde_json::Value;

/// A frame as an encoder reads it. Ids are `Cow`: a golden script borrows
/// `"t1"`; [`FrameView::of`] owns each `MessageId`'s text.
#[derive(Clone, PartialEq)]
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
#[derive(Clone, PartialEq)]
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

impl fmt::Debug for RowView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowView")
            .field("id", &self.id)
            .field("seq", &self.seq)
            .field("rev", &self.rev)
            .field("role", &self.role)
            .field("kind", &self.kind)
            .field("text", &self.text.len())
            .field("part", &self.part.is_some())
            .field("open", &self.open)
            .finish()
    }
}

impl fmt::Debug for FrameView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameView::TurnStarted { turn, mode } => f
                .debug_struct("TurnStarted")
                .field("turn", turn)
                .field("mode", mode)
                .finish(),
            FrameView::Part(row) => f.debug_tuple("Part").field(row).finish(),
            FrameView::PartStarted { id, kind } => f
                .debug_struct("PartStarted")
                .field("id", id)
                .field("kind", kind)
                .finish(),
            FrameView::PartDelta { id, text } => f
                .debug_struct("PartDelta")
                .field("id", id)
                .field("text", &text.len())
                .finish(),
            FrameView::PartTokens {
                id,
                estimated_tokens,
            } => f
                .debug_struct("PartTokens")
                .field("id", id)
                .field("estimated_tokens", estimated_tokens)
                .finish(),
            FrameView::TurnEnded {
                turn,
                outcome,
                error,
            } => f
                .debug_struct("TurnEnded")
                .field("turn", turn)
                .field("outcome", outcome)
                .field("error", &error.map(|e| e.code.as_str()))
                .finish(),
            FrameView::Bye { reason } => f.debug_struct("Bye").field("reason", reason).finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_view_prints_no_text() {
        let part = json!({"title": "s3cr3t-title"});
        let row = RowView {
            id: Cow::Borrowed("r1"),
            seq: 2,
            rev: 0,
            role: Role::Assistant,
            kind: Some(PartKind::Plan),
            text: "s3cr3t-line",
            part: Some(&part),
            open: false,
        };
        let shown = format!("{row:?}");
        assert!(!shown.contains("s3cr3t") && shown.contains("r1"), "{shown}");
        let delta = FrameView::PartDelta {
            id: Cow::Borrowed("t1"),
            text: "s3cr3t-delta",
        };
        for frame in [delta, FrameView::Part(row)] {
            let shown = format!("{frame:?}");
            assert!(!shown.contains("s3cr3t"), "{shown}");
        }
    }
}
