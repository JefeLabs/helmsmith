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

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::agent::{ChatMessage, TurnMode};
use crate::ids::{AgentId, MessageId};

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

/// The most bytes an AG-UI run's `runId` may take; it is echoed in every
/// run's start and end.
pub const RUN_ID_MAX: usize = 256;

/// The body of `POST /v1/agents/{id}/chat/ag-ui`: AG-UI's `RunAgentInput`,
/// only the fields the daemon reads. Every other field (`tools`, `context`,
/// `state`, and any a newer client sends) is accepted and ignored: a client
/// cannot give the agent a tool, an instruction or a history this way.
/// Its `Debug` prints ids and counts, never a message or a property.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct AgUiRunInput {
    /// Must be the agent's id.
    pub thread_id: String,
    /// Echoed in the run's events; at most [`RUN_ID_MAX`] bytes.
    pub run_id: String,
    /// The last is the person's message; the rest are ignored, since the
    /// daemon's own transcript is the history.
    #[serde(default, deserialize_with = "null_as_default")]
    pub messages: Vec<AgUiMessage>,
    /// Only `helmsmith.mode` is read.
    #[serde(default)]
    pub forwarded_props: Option<Value>,
    /// Answers to a run's interrupts; refused until a turn can wait.
    #[serde(default, deserialize_with = "null_as_default")]
    pub resume: Vec<Value>,
}

/// One message of an AG-UI run's input: its role and its content, text or
/// a list of parts. Its `Debug` prints its role and its content's size.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgUiMessage {
    pub role: String,
    #[serde(default)]
    pub content: Option<Value>,
}

impl fmt::Debug for AgUiRunInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgUiRunInput")
            .field("thread_id", &self.thread_id)
            .field("run_id", &self.run_id)
            .field("messages", &self.messages)
            .field("forwarded_props", &self.forwarded_props.is_some())
            .field("resume", &self.resume.len())
            .finish()
    }
}

impl fmt::Debug for AgUiMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let content = match &self.content {
            Some(Value::String(text)) => format!("text of {} bytes", text.len()),
            Some(Value::Array(parts)) => format!("{} parts", parts.len()),
            Some(_) => "another value".to_owned(),
            None => "none".to_owned(),
        };
        f.debug_struct("AgUiMessage")
            .field("role", &self.role)
            .field("content", &content)
            .finish()
    }
}

/// Why an AG-UI run's input is refused, before any stream: a 400 with
/// `code` (`bad_request`, or `resume_unsupported`) and a fixed `message`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgUiRefusal {
    pub code: &'static str,
    pub message: &'static str,
}

impl AgUiRefusal {
    const fn bad_request(message: &'static str) -> AgUiRefusal {
        AgUiRefusal {
            code: "bad_request",
            message,
        }
    }
}

impl AgUiRunInput {
    /// The last message's text and the mode, or the refusal: another
    /// thread, a `resume`, a `runId` too long, a last message that is not
    /// the person's, no text (media alone is dropped), or a mode this build
    /// does not know.
    ///
    /// # Errors
    /// The [`AgUiRefusal`] of the first rule the input breaks.
    pub fn text_and_mode(&self, agent: AgentId) -> Result<(String, TurnMode), AgUiRefusal> {
        if self.thread_id != agent.to_string() {
            return Err(AgUiRefusal::bad_request("threadId must be the agent's id"));
        }
        if !self.resume.is_empty() {
            return Err(AgUiRefusal {
                code: "resume_unsupported",
                message: "resume is not supported yet",
            });
        }
        if self.run_id.len() > RUN_ID_MAX {
            return Err(AgUiRefusal::bad_request("runId must be at most 256 bytes"));
        }
        let last = self
            .messages
            .last()
            .filter(|message| message.role == "user")
            .ok_or(AgUiRefusal::bad_request(
                "the last message must be the person's",
            ))?;
        let text = text_of(last.content.as_ref());
        if text.trim().is_empty() {
            return Err(AgUiRefusal::bad_request("text must not be empty"));
        }
        let mode = self
            .forwarded_props
            .as_ref()
            .and_then(|props| props.get("helmsmith"))
            .and_then(|ours| ours.get("mode"))
            .filter(|mode| !mode.is_null());
        let mode = match mode {
            None => TurnMode::Agent,
            Some(word) => {
                word.as_str()
                    .and_then(TurnMode::from_word)
                    .ok_or(AgUiRefusal::bad_request(
                        "the mode must be ask, plan or agent",
                    ))?
            }
        };
        Ok((text, mode))
    }
}

/// A message's text: its content when that is text, or its `text` parts
/// joined by a line break; every other part is dropped.
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// A `null` read as the type's default, as an absent field is.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const AGENT: &str = "5e2a9d71-3c48-4f06-8b1e-9a7c4d2f6e15";

    fn agent() -> AgentId {
        AGENT.parse().unwrap()
    }

    /// A run input of the agent's thread with `messages`, plus `more`.
    fn input(messages: serde_json::Value, more: serde_json::Value) -> AgUiRunInput {
        let mut body = json!({"threadId": AGENT, "runId": "run-1", "messages": messages});
        if let (Some(body), Some(more)) = (body.as_object_mut(), more.as_object()) {
            body.extend(more.clone());
        }
        serde_json::from_value(body).unwrap()
    }

    fn refusal(input: &AgUiRunInput) -> AgUiRefusal {
        input.text_and_mode(agent()).unwrap_err()
    }

    #[test]
    fn ag_ui_takes_only_the_last_text_and_the_mode() {
        let run = input(
            json!([
                {"id": "1", "role": "user", "content": "first"},
                {"id": "2", "role": "assistant", "content": "an answer"},
                {"id": "3", "role": "user", "content": "Run the tests"}
            ]),
            json!({
                "tools": [{"name": "rm", "description": "x", "parameters": {}}],
                "state": {"a": 1},
                "context": [{"description": "x", "value": "y"}],
                "parentRunId": "p",
                "unknownField": true,
                "forwardedProps": {"helmsmith": {"mode": "plan", "other": 1}, "else": 2}
            }),
        );
        assert_eq!(
            run.text_and_mode(agent()),
            Ok(("Run the tests".to_owned(), TurnMode::Plan))
        );
        let plain = input(
            json!([{"id": "1", "role": "user", "content": "hi"}]),
            json!({}),
        );
        assert_eq!(
            plain.text_and_mode(agent()),
            Ok(("hi".to_owned(), TurnMode::Agent))
        );
        let nulls = input(
            json!([{"id": "1", "role": "user", "content": "hi"}]),
            json!({"forwardedProps": null, "resume": null, "state": null}),
        );
        assert_eq!(
            nulls.text_and_mode(agent()),
            Ok(("hi".to_owned(), TurnMode::Agent))
        );
    }

    #[test]
    fn a_parts_message_gives_its_text_parts_joined() {
        let run = input(
            json!([{"id": "1", "role": "user", "content": [
                {"type": "text", "text": "Look at"},
                {"type": "binary", "mimeType": "image/png", "data": "AAAA"},
                {"type": "text", "text": "this."}
            ]}]),
            json!({}),
        );
        assert_eq!(
            run.text_and_mode(agent()),
            Ok(("Look at\nthis.".to_owned(), TurnMode::Agent))
        );
    }

    #[test]
    fn a_media_only_message_is_empty_text() {
        let run = input(
            json!([{"id": "1", "role": "user", "content": [
                {"type": "binary", "mimeType": "image/png", "data": "AAAA"}
            ]}]),
            json!({}),
        );
        assert_eq!(refusal(&run).message, "text must not be empty");
        let blank = input(
            json!([{"id": "1", "role": "user", "content": "  "}]),
            json!({}),
        );
        assert_eq!(refusal(&blank).message, "text must not be empty");
    }

    #[test]
    fn another_thread_is_refused() {
        let mut run = input(
            json!([{"id": "1", "role": "user", "content": "hi"}]),
            json!({}),
        );
        run.thread_id = AgentId::new().to_string();
        let refused = refusal(&run);
        assert_eq!(
            (refused.code, refused.message),
            ("bad_request", "threadId must be the agent's id")
        );
    }

    #[test]
    fn a_resume_is_refused() {
        let run = input(
            json!([{"id": "1", "role": "user", "content": "hi"}]),
            json!({"resume": [{"interruptId": "i1", "status": "resolved"}]}),
        );
        let refused = refusal(&run);
        assert_eq!(
            (refused.code, refused.message),
            ("resume_unsupported", "resume is not supported yet")
        );
    }

    #[test]
    fn the_last_message_must_be_the_person_s() {
        let run = input(
            json!([
                {"id": "1", "role": "user", "content": "hi"},
                {"id": "2", "role": "assistant", "content": "hello"}
            ]),
            json!({}),
        );
        assert_eq!(
            refusal(&run).message,
            "the last message must be the person's"
        );
        let none = input(json!([]), json!({}));
        assert_eq!(
            refusal(&none).message,
            "the last message must be the person's"
        );
    }

    #[test]
    fn a_long_run_id_is_refused() {
        let mut run = input(
            json!([{"id": "1", "role": "user", "content": "hi"}]),
            json!({}),
        );
        run.run_id = "r".repeat(256);
        assert!(run.text_and_mode(agent()).is_ok());
        run.run_id = "r".repeat(257);
        assert_eq!(refusal(&run).message, "runId must be at most 256 bytes");
    }

    #[test]
    fn a_run_input_prints_no_text() {
        let run = input(
            json!([{"id": "1", "role": "user", "content": "s3cr3t-text"},
                   {"id": "2", "role": "user", "content": [{"type": "text", "text": "s3cr3t-part"}]}]),
            json!({"forwardedProps": {"helmsmith": {"mode": "plan"}, "note": "s3cr3t-prop"}}),
        );
        let shown = format!("{run:?}");
        assert!(
            !shown.contains("s3cr3t") && shown.contains("run-1"),
            "{shown}"
        );
    }

    #[test]
    fn a_bad_mode_is_refused() {
        let run = input(
            json!([{"id": "1", "role": "user", "content": "hi"}]),
            json!({"forwardedProps": {"helmsmith": {"mode": "yolo"}}}),
        );
        let refused = refusal(&run);
        assert_eq!(
            (refused.code, refused.message),
            ("bad_request", "the mode must be ask, plan or agent")
        );
    }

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
