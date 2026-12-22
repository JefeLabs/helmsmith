//! AG-UI 1.0: Helmsmith's frames as the events of one run. A live text is a
//! text message, a thought a reasoning message in its span, a tool call both
//! a standard call and an Activity, and every other card an Activity of its
//! own type. Each event is one `data: {json}\n\n`; nothing follows the run's
//! last event.
//!
//! No member of an event is a JSON `null`: an empty option is left out, a
//! part's `null` members included (a `null` inside a list is kept as it is,
//! which the real client takes). Everything open is closed before the run
//! ends.
//!
//! # For a client of the daemon's route
//!
//! `POST /v1/agents/{id}/chat/ag-ui` takes an AG-UI `RunAgentInput` whose
//! `threadId` is the agent's id. The daemon reads only the last message,
//! which must be the person's, and `forwardedProps.helmsmith.mode` (`ask`,
//! `plan` or `agent`): the agent's own transcript is the history. A client
//! sends only its last message, not the whole history as `HttpAgent` does by
//! default: every body is at most 1 MiB, and a long chat's history passes
//! that and is refused with a 413. Read the history from
//! `GET /v1/agents/{id}/messages`. A `resume` is refused until a turn can
//! wait for a person.

use std::collections::{HashMap, HashSet};

use helmsmith_protocol::agent::Role;
use helmsmith_protocol::chat::{
    ByeReason, LiveKind, TurnOutcome, TURN_FAILED, TURN_FAILED_SENTENCE,
};
use helmsmith_protocol::parts::PartKind;
use serde_json::{json, Map, Value};

use crate::ai_sdk::pieces;
use crate::{ChatEncoder, Flow, FrameView, RowView, CLOSED, LAGGED};

/// The protocol version this encoder speaks.
pub const PROTOCOL_VERSION: &str = "1.0";

/// The `CUSTOM` event of a running thought's count.
pub const THINKING_EVENT: &str = "helmsmith.thinking";

/// The Activity type of a row with no kind, or of a kind this build does
/// not know: its plain line.
pub const LINE_ACTIVITY: &str = "helmsmith.line";

/// The key under which every event's `metadata` holds Helmsmith's own.
const METADATA_KEY: &str = "helmsmith";

/// The AG-UI encoder of one run.
#[derive(Debug)]
pub struct AgUi {
    thread_id: String,
    run_id: String,
    /// The text message open now, by its id.
    open_text: Option<String>,
    /// The reasoning message (and its span) open now, by its id.
    open_thought: Option<String>,
    /// The kind of each live part started in this run.
    kinds: HashMap<String, LiveKind>,
    /// The tool calls started, by their row's id, in order.
    calls: Vec<String>,
    /// The same calls, to look one up.
    started: HashSet<String>,
    /// The tool calls answered.
    answered: HashSet<String>,
}

impl AgUi {
    /// The encoder of the run `run_id` in the thread `thread_id`.
    pub fn new(thread_id: &str, run_id: &str) -> AgUi {
        AgUi {
            thread_id: thread_id.to_owned(),
            run_id: run_id.to_owned(),
            open_text: None,
            open_thought: None,
            kinds: HashMap::new(),
            calls: Vec::new(),
            started: HashSet::new(),
            answered: HashSet::new(),
        }
    }

    /// Opens the live part `id` of `kind`, closing another that is open.
    fn start(&mut self, id: &str, kind: LiveKind, out: &mut Vec<String>) {
        match kind {
            LiveKind::Text => {
                if self.open_text.as_deref() == Some(id) {
                    return;
                }
                self.end_live(out);
                push(
                    out,
                    json!({"type": "TEXT_MESSAGE_START", "messageId": id, "role": "assistant"}),
                );
                self.open_text = Some(id.to_owned());
            }
            LiveKind::Thought => {
                if self.open_thought.as_deref() == Some(id) {
                    return;
                }
                self.end_live(out);
                push(out, json!({"type": "REASONING_START", "messageId": id}));
                push(
                    out,
                    json!({"type": "REASONING_MESSAGE_START", "messageId": id, "role": "reasoning"}),
                );
                self.open_thought = Some(id.to_owned());
            }
        }
    }

    /// Closes the open text message, if one is.
    fn end_text(&mut self, out: &mut Vec<String>) {
        if let Some(id) = self.open_text.take() {
            push(out, json!({"type": "TEXT_MESSAGE_END", "messageId": id}));
        }
    }

    /// Closes the open reasoning message and its span, if one is.
    fn end_thought(&mut self, out: &mut Vec<String>) {
        if let Some(id) = self.open_thought.take() {
            push(
                out,
                json!({"type": "REASONING_MESSAGE_END", "messageId": id}),
            );
            push(out, json!({"type": "REASONING_END", "messageId": id}));
        }
    }

    fn end_live(&mut self, out: &mut Vec<String>) {
        self.end_text(out);
        self.end_thought(out);
    }

    /// More of the live part `id`, in pieces of at most 64 KiB; opened
    /// again if it was closed. A delta for an id never started in this run
    /// is dropped, and an empty one sends nothing.
    fn delta(&mut self, id: &str, text: &str, out: &mut Vec<String>) {
        let Some(&kind) = self.kinds.get(id) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.start(id, kind, out);
        let event = match kind {
            LiveKind::Text => "TEXT_MESSAGE_CONTENT",
            LiveKind::Thought => "REASONING_MESSAGE_CONTENT",
        };
        for piece in pieces(text) {
            push(out, json!({"type": event, "messageId": id, "delta": piece}));
        }
    }

    /// A stored row: the end of its live part, a text that never streamed,
    /// a tool call, an Activity, or nothing (a person's row, a thought that
    /// never streamed, a text already ended).
    fn row(&mut self, row: &RowView<'_>, out: &mut Vec<String>) {
        if row.role == Role::User {
            return;
        }
        let Some(kind) = row.kind else {
            push(out, line_activity(row));
            return;
        };
        match kind {
            PartKind::Text => self.text_row(row, out),
            PartKind::Thought => {
                if self.open_thought.as_deref() == Some(row.id.as_ref()) {
                    self.end_thought(out);
                }
            }
            PartKind::ToolCall => self.call_row(row, out),
            PartKind::Plan
            | PartKind::Todo
            | PartKind::Artifact
            | PartKind::Notice
            | PartKind::Approval
            | PartKind::Ask
            | PartKind::Step
            | PartKind::Task => push(out, activity(row, kind)),
            PartKind::Unknown => push(out, line_activity(row)),
        }
    }

    /// A text row: the end of its live message; for a text that never
    /// streamed (a failure line, a reply given only at the end), the whole
    /// message at once, its row's `seq` and `rev` in the start's metadata and
    /// its text in pieces of at most 64 KiB, as a live text's.
    fn text_row(&mut self, row: &RowView<'_>, out: &mut Vec<String>) {
        let id = row.id.as_ref();
        if self.open_text.as_deref() == Some(id) {
            self.end_text(out);
            return;
        }
        if self.kinds.contains_key(id) {
            return;
        }
        self.end_live(out);
        let mut start = json!({"type": "TEXT_MESSAGE_START", "messageId": id, "role": "assistant"});
        set_metadata(&mut start, json!({"seq": row.seq, "rev": row.rev}));
        push(out, start);
        for piece in pieces(row.text) {
            push(
                out,
                json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": id, "delta": piece}),
            );
        }
        push(out, json!({"type": "TEXT_MESSAGE_END", "messageId": id}));
    }

    /// A tool call's revision: its Activity, then the standard call once
    /// its status is past `pending` (its input as the arguments, or `{}`
    /// when the part holds none, with `more` its part's own fold), and its
    /// result once it has completed or failed. The arguments are those of
    /// the first revision past `pending`: input that comes in a later
    /// revision is in that revision's Activity only.
    fn call_row(&mut self, row: &RowView<'_>, out: &mut Vec<String>) {
        push(out, activity(row, PartKind::ToolCall));
        let Some(part) = row.part else {
            return;
        };
        let id = row.id.as_ref();
        let status = part["status"].as_str().unwrap_or("pending");
        if status != "pending" && !self.started.contains(id) {
            let name = part["_meta"]["tool"].as_str().unwrap_or(row.text);
            push(
                out,
                json!({"type": "TOOL_CALL_START", "toolCallId": id, "toolCallName": name,
                       "parentMessageId": format!("{id}:call")}),
            );
            let arguments = match part.get("rawInput") {
                Some(input) if !input.is_null() => input.to_string(),
                Some(_) | None => "{}".to_owned(),
            };
            let more = part["_meta"]["more"].as_bool().unwrap_or(false);
            let mut args = json!({"type": "TOOL_CALL_ARGS", "toolCallId": id, "delta": arguments});
            set_metadata(&mut args, json!({"status": status, "more": more}));
            push(out, args);
            push(out, json!({"type": "TOOL_CALL_END", "toolCallId": id}));
            self.calls.push(id.to_owned());
            self.started.insert(id.to_owned());
        }
        let ended = matches!(status, "completed" | "failed");
        if ended && self.started.contains(id) && self.answered.insert(id.to_owned()) {
            let more = part["_meta"]["more"].as_bool().unwrap_or(false);
            push(out, result(id, &output_text(part), status, more));
        }
    }

    /// Closes everything open: the live part, and every call started with
    /// no result, answered with `""` and `status: "failed"`.
    fn close_all(&mut self, out: &mut Vec<String>) {
        self.end_live(out);
        for id in &self.calls {
            if !self.answered.contains(id) {
                push(out, result(id, "", "failed", false));
            }
        }
        self.answered.extend(self.calls.iter().cloned());
    }

    /// The run ends in an error of `code` and `message`, everything open
    /// closed first.
    fn run_error(&mut self, code: &str, message: &str, out: &mut Vec<String>) -> Flow {
        self.close_all(out);
        push(
            out,
            json!({"type": "RUN_ERROR", "message": message, "code": code}),
        );
        Flow::Done
    }

    /// The run finishes, everything open closed first: with no outcome for a
    /// completed turn (absent means success), cancelled for a stopped one.
    fn run_finished(&mut self, cancelled: bool, out: &mut Vec<String>) -> Flow {
        self.close_all(out);
        let mut finished =
            json!({"type": "RUN_FINISHED", "threadId": self.thread_id, "runId": self.run_id});
        if cancelled {
            finished["outcome"] = json!({"type": "cancelled"});
        }
        push(out, finished);
        Flow::Done
    }
}

impl ChatEncoder for AgUi {
    fn open(&mut self, out: &mut Vec<String>) {
        push(
            out,
            json!({"type": "RUN_STARTED", "threadId": self.thread_id, "runId": self.run_id,
                   "protocolVersion": PROTOCOL_VERSION}),
        );
    }

    fn frame(&mut self, frame: &FrameView<'_>, out: &mut Vec<String>) -> Flow {
        match frame {
            FrameView::TurnStarted { .. } => {}
            FrameView::PartStarted { id, kind } => {
                self.kinds.insert(id.to_string(), *kind);
                self.start(id, *kind, out);
            }
            FrameView::PartDelta { id, text } => self.delta(id, text, out),
            FrameView::PartTokens {
                id,
                estimated_tokens,
            } => {
                if self.kinds.get(id.as_ref()) == Some(&LiveKind::Thought) {
                    push(
                        out,
                        json!({"type": "CUSTOM", "name": THINKING_EVENT,
                               "value": {"estimatedTokens": estimated_tokens}}),
                    );
                }
            }
            FrameView::Part(row) => self.row(row, out),
            FrameView::TurnEnded { outcome, error, .. } => {
                return match outcome {
                    TurnOutcome::Completed => self.run_finished(false, out),
                    TurnOutcome::Stopped => self.run_finished(true, out),
                    TurnOutcome::Failed => {
                        let (code, message) = error
                            .map_or((TURN_FAILED, TURN_FAILED_SENTENCE), |e| {
                                (e.code.as_str(), e.message.as_str())
                            });
                        self.run_error(code, message, out)
                    }
                };
            }
            FrameView::Bye { reason } => {
                let (code, message) = match reason {
                    ByeReason::Lagged => ("lagged", LAGGED),
                    ByeReason::AgentClosed => ("agent_closed", CLOSED),
                    ByeReason::Closing => ("closing", CLOSED),
                };
                return self.run_error(code, message, out);
            }
        }
        Flow::Continue
    }
}

/// The Activity of a card row of `kind`: its type `helmsmith.<kind>`, its
/// content the row's `seq`, `rev`, `open` and part. A card with no part is
/// its plain line.
fn activity(row: &RowView<'_>, kind: PartKind) -> Value {
    let Some(part) = row.part else {
        return line_activity(row);
    };
    json!({
        "type": "ACTIVITY_SNAPSHOT",
        "messageId": row.id,
        "activityType": format!("helmsmith.{}", kind.as_str()),
        "content": {"seq": row.seq, "rev": row.rev, "open": row.open, "part": part},
    })
}

/// The Activity of a row with no kind, or of a kind this build does not
/// know: its plain line.
fn line_activity(row: &RowView<'_>) -> Value {
    json!({
        "type": "ACTIVITY_SNAPSHOT",
        "messageId": row.id,
        "activityType": LINE_ACTIVITY,
        "content": {"seq": row.seq, "rev": row.rev, "text": row.text},
    })
}

/// A call's result: its own message, `<row id>:result`, holding `content`,
/// with the call's status and whether its part was folded.
fn result(id: &str, content: &str, status: &str, more: bool) -> Value {
    let mut event = json!({
        "type": "TOOL_CALL_RESULT",
        "messageId": format!("{id}:result"),
        "toolCallId": id,
        "content": content,
    });
    set_metadata(&mut event, json!({"status": status, "more": more}));
    event
}

/// A call part's text output: its text items joined by a line break.
fn output_text(part: &Value) -> String {
    let Some(items) = part["content"].as_array() else {
        return String::new();
    };
    items
        .iter()
        .filter(|item| item["type"] == "content" && item["content"]["type"] == "text")
        .filter_map(|item| item["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Puts `ours` in `event`'s metadata, under Helmsmith's one key.
fn set_metadata(event: &mut Value, ours: Value) {
    event["metadata"] = json!({ METADATA_KEY: ours });
}

/// Writes `event` as one SSE event, its keys sorted at every level and every
/// object's `null` members left out, so its bytes are the same in every
/// build.
fn push(out: &mut Vec<String>, event: Value) {
    let event = without_nulls(event);
    out.push(format!("data: {event}\n\n"));
}

/// `value` with every object's `null` members left out and its keys in
/// sorted order, at every level.
fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut members: Vec<(String, Value)> = map
                .into_iter()
                .filter(|(_, member)| !member.is_null())
                .map(|(key, member)| (key, without_nulls(member)))
                .collect();
            members.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(members.into_iter().collect::<Map<String, Value>>())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(without_nulls).collect()),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => value,
    }
}
