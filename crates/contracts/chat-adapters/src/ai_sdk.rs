//! The Vercel AI SDK "UI message stream" (SSE): Helmsmith's frames as the
//! `ai` package's reader takes them. A live text or thought is a text or
//! reasoning part; every card is a `data-part`, never a chunk type of its
//! own, since an unknown type ends the stream for the real reader.

use std::collections::HashMap;

use helmsmith_protocol::agent::Role;
use helmsmith_protocol::chat::{ByeReason, LiveKind, TurnOutcome, TURN_FAILED_SENTENCE};
use helmsmith_protocol::parts::PartKind;
use serde::Serialize;
use serde_json::Value;

use crate::{ChatEncoder, Flow, FrameView, RowView, CLOSED, LAGGED};

/// Response header that marks a UI message stream.
pub const STREAM_HEADER: (&str, &str) = ("x-vercel-ai-ui-message-stream", "v1");

/// Terminal sentinel event.
pub const DONE_SSE: &str = "data: [DONE]\n\n";

/// The most bytes one `text-delta` or `reasoning-delta` carries: a longer
/// text is sent as several of the same id, each cut at a character's
/// boundary.
pub const DELTA_MAX: usize = 64 * 1024;

/// The event a chunk that cannot be written is sent as. No chunk fails to
/// write today; this keeps a failure from panicking a stream.
const UNWRITTEN_SSE: &str =
    "data: {\"type\":\"error\",\"errorText\":\"A part of the reply could not be written.\"}\n\n";

/// One UI message stream chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Chunk {
    Start {
        #[serde(rename = "messageId")]
        message_id: String,
    },
    StartStep,
    TextStart {
        id: String,
    },
    TextDelta {
        id: String,
        delta: String,
    },
    TextEnd {
        id: String,
    },
    ReasoningStart {
        id: String,
    },
    ReasoningDelta {
        id: String,
        delta: String,
    },
    ReasoningEnd {
        id: String,
    },
    /// A part row, its part folded, sent again whole with each change.
    DataPart {
        id: String,
        data: PartData,
    },
    /// The running thought's count; `transient`: never kept in the message.
    DataThinking {
        id: String,
        data: ThinkingData,
        transient: bool,
    },
    FinishStep,
    Finish,
    Error {
        #[serde(rename = "errorText")]
        error_text: String,
    },
}

/// A `data-part` chunk's data: the row's `seq`, `rev` and `kind`, and its
/// part folded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PartData {
    pub seq: u64,
    pub rev: u64,
    pub kind: PartKind,
    pub part: Value,
}

/// A `data-thinking` chunk's data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThinkingData {
    #[serde(rename = "estimatedTokens")]
    pub estimated_tokens: u64,
}

impl Chunk {
    /// Encode as one SSE event: `data: {json}\n\n`. JSON escaping guarantees
    /// no raw newline inside the data line. A chunk that cannot be written
    /// is sent as an `error` chunk with a fixed sentence.
    pub fn to_sse(&self) -> String {
        match serde_json::to_string(self) {
            Ok(json) => format!("data: {json}\n\n"),
            Err(_) => UNWRITTEN_SSE.to_owned(),
        }
    }
}

/// `text` in pieces of at most [`DELTA_MAX`] bytes, each cut at a
/// character's boundary.
pub fn pieces(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let mut end = text.len().min(DELTA_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, rest) = text.split_at(end);
        text = rest;
        Some(piece)
    })
}

/// What a stream has open: a text or a thought, by its id.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    id: String,
    kind: LiveKind,
}

/// The AI SDK encoder of one turn's stream.
#[derive(Debug)]
pub struct AiSdk {
    message_id: String,
    open: Option<Open>,
    /// The kind of each live part started on this stream, kept after it
    /// ends: a delta after a new card opens it again under its id.
    kinds: HashMap<String, LiveKind>,
}

impl AiSdk {
    /// An encoder whose `start` chunk names `message_id`.
    pub fn new(message_id: &str) -> AiSdk {
        AiSdk {
            message_id: message_id.to_owned(),
            open: None,
            kinds: HashMap::new(),
        }
    }

    /// Ends the text or thought that is open, if one is.
    fn end_open(&mut self, out: &mut Vec<String>) {
        if let Some(open) = self.open.take() {
            let chunk = match open.kind {
                LiveKind::Text => Chunk::TextEnd { id: open.id },
                LiveKind::Thought => Chunk::ReasoningEnd { id: open.id },
            };
            out.push(chunk.to_sse());
        }
    }

    /// Opens `id` of `kind`, ending what else is open; nothing when it is
    /// open.
    fn open(&mut self, id: &str, kind: LiveKind, out: &mut Vec<String>) {
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.id == id && open.kind == kind)
        {
            return;
        }
        self.end_open(out);
        let chunk = match kind {
            LiveKind::Text => Chunk::TextStart { id: id.to_owned() },
            LiveKind::Thought => Chunk::ReasoningStart { id: id.to_owned() },
        };
        out.push(chunk.to_sse());
        self.open = Some(Open {
            id: id.to_owned(),
            kind,
        });
    }

    /// More of the live part `id`, opened first if it is not. A delta for
    /// an id never started on this stream is dropped.
    fn delta(&mut self, id: &str, text: &str, out: &mut Vec<String>) {
        let Some(&kind) = self.kinds.get(id) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.open(id, kind, out);
        for piece in pieces(text) {
            let chunk = match kind {
                LiveKind::Text => Chunk::TextDelta {
                    id: id.to_owned(),
                    delta: piece.to_owned(),
                },
                LiveKind::Thought => Chunk::ReasoningDelta {
                    id: id.to_owned(),
                    delta: piece.to_owned(),
                },
            };
            out.push(chunk.to_sse());
        }
    }

    /// A stored row. A text or thought row whose id is open ends it; any
    /// other text or thought row, a person's row and a row with no kind send
    /// nothing. Any other kind is a card: a new one (`rev` 0) ends what is
    /// open first; a change of one written while a text or a thought is open
    /// leaves it open, so its next delta goes on under the same id. A kind
    /// this build does not know carries the row's plain line as its part.
    fn row(&mut self, row: &RowView<'_>, out: &mut Vec<String>) {
        if row.role == Role::User {
            return;
        }
        let Some(kind) = row.kind else {
            return;
        };
        let part = match kind {
            PartKind::Text | PartKind::Thought => {
                if self.open.as_ref().is_some_and(|open| open.id == row.id) {
                    self.end_open(out);
                }
                return;
            }
            PartKind::ToolCall
            | PartKind::Plan
            | PartKind::Todo
            | PartKind::Artifact
            | PartKind::Notice
            | PartKind::Approval
            | PartKind::Ask
            | PartKind::Step
            | PartKind::Task => match row.part {
                Some(part) => part.clone(),
                None => return,
            },
            PartKind::Unknown => Value::String(row.text.to_owned()),
        };
        if row.rev == 0 {
            self.end_open(out);
        }
        let chunk = Chunk::DataPart {
            id: row.id.to_string(),
            data: PartData {
                seq: row.seq,
                rev: row.rev,
                kind,
                part,
            },
        };
        out.push(chunk.to_sse());
    }

    /// Ends the stream: what is open, then `error` when there is one, then
    /// the finish and `[DONE]`.
    fn finish(&mut self, error: Option<&str>, out: &mut Vec<String>) -> Flow {
        self.end_open(out);
        if let Some(error) = error {
            let chunk = Chunk::Error {
                error_text: error.to_owned(),
            };
            out.push(chunk.to_sse());
        }
        out.push(Chunk::FinishStep.to_sse());
        out.push(Chunk::Finish.to_sse());
        out.push(DONE_SSE.to_owned());
        Flow::Done
    }
}

impl ChatEncoder for AiSdk {
    fn open(&mut self, out: &mut Vec<String>) {
        let start = Chunk::Start {
            message_id: self.message_id.clone(),
        };
        out.push(start.to_sse());
        out.push(Chunk::StartStep.to_sse());
    }

    fn frame(&mut self, frame: &FrameView<'_>, out: &mut Vec<String>) -> Flow {
        match frame {
            FrameView::TurnStarted { .. } => {}
            FrameView::PartStarted { id, kind } => {
                self.kinds.insert(id.to_string(), *kind);
                self.open(id, *kind, out);
            }
            FrameView::PartDelta { id, text } => self.delta(id, text, out),
            FrameView::PartTokens {
                id,
                estimated_tokens,
            } => {
                if self.kinds.get(id.as_ref()) == Some(&LiveKind::Thought) {
                    let chunk = Chunk::DataThinking {
                        id: id.to_string(),
                        data: ThinkingData {
                            estimated_tokens: *estimated_tokens,
                        },
                        transient: true,
                    };
                    out.push(chunk.to_sse());
                }
            }
            FrameView::Part(row) => self.row(row, out),
            FrameView::TurnEnded { outcome, error, .. } => {
                return match outcome {
                    TurnOutcome::Completed | TurnOutcome::Stopped => self.finish(None, out),
                    TurnOutcome::Failed => {
                        let sentence = error.map_or(TURN_FAILED_SENTENCE, |e| e.message.as_str());
                        self.finish(Some(sentence), out)
                    }
                };
            }
            FrameView::Bye { reason } => {
                let sentence = match reason {
                    ByeReason::Lagged => LAGGED,
                    ByeReason::AgentClosed | ByeReason::Closing => CLOSED,
                };
                return self.finish(Some(sentence), out);
            }
        }
        Flow::Continue
    }
}
