//! Test helpers for Claude Code's cards, shared by this crate's tests and
//! other crates' (behind the `test-util` feature): the shared fixtures, the
//! recorded line shapes and readers of the events the cards make.

use helmsmith_contracts::agent::{HarnessEvent, PartEvent, TodoChange};
use helmsmith_protocol::parts::ToolCall;
use serde_json::{json, Value};

use crate::claude_cards::{Cards, TurnFacts};

/// The text of the fixture `name`.
pub fn fixture(name: &str) -> String {
    let path = helmsmith_test_support::repo_root()
        .join("crates/daemons/runtime/tests/fixtures")
        .join(name);
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Every tool call of `events`, in order.
pub fn tool_calls(events: &[HarnessEvent]) -> impl Iterator<Item = &ToolCall> {
    events.iter().filter_map(|e| match e {
        HarnessEvent::Part(PartEvent::ToolCall(call)) => Some(call.as_ref()),
        _ => None,
    })
}

/// The part events of `lines`, through one [`Cards`] given `facts`.
pub fn cards_of_with_lines(lines: &[Value], facts: TurnFacts) -> Vec<HarnessEvent> {
    let mut cards = Cards::new(facts);
    lines.iter().flat_map(|line| cards.line(line)).collect()
}

/// A part event's part as JSON, every field as it would be stored;
/// `null` for an event that holds no words.
pub fn part_json(event: &HarnessEvent) -> Value {
    let HarnessEvent::Part(part) = event else {
        return Value::Null;
    };
    match part {
        PartEvent::ToolCall(call) => serde_json::to_value(call),
        PartEvent::Plan(plan) => serde_json::to_value(plan),
        PartEvent::Artifact(link) => serde_json::to_value(link),
        PartEvent::Todo(TodoChange::Replaced(entries) | TodoChange::Resync(entries)) => {
            serde_json::to_value(entries)
        }
        PartEvent::Todo(TodoChange::Added {
            task_id,
            content,
            active_form,
        }) => Ok(json!([task_id, content, active_form])),
        PartEvent::Todo(TodoChange::Status { task_id, .. }) => Ok(json!(task_id)),
        PartEvent::ThoughtText { text } => Ok(json!(text)),
        PartEvent::ThoughtStarted
        | PartEvent::ThinkingTokens { .. }
        | PartEvent::ThoughtEnded { .. } => Ok(Value::Null),
    }
    .unwrap_or_else(|e| panic!("{e}"))
}

/// An init line, written here in the recorded shape: the turn's folder
/// and its mode.
pub fn init_line(cwd: &str, mode: &str) -> Value {
    json!({"type": "system", "subtype": "init", "cwd": cwd, "permissionMode": mode,
        "session_id": "session-fx-99"})
}

/// An `assistant` line holding one call of `tool` with `input`.
pub fn call_line(id: &str, tool: &str, input: Value) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
        {"type": "tool_use", "id": id, "name": tool, "input": input},
    ]}})
}

/// A `user` line holding the result of the call `id`, an error when
/// `failed`, with its `tool_use_result`.
pub fn result_line(id: &str, failed: bool, tool_use_result: Value) -> Value {
    json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
        {"type": "tool_result", "tool_use_id": id, "content": "Done", "is_error": failed},
    ]}, "tool_use_result": tool_use_result})
}

/// A call's lines, written here in the recorded shapes: its start, its
/// input, and its result with `tool_use_result`.
pub fn call_lines(id: &str, tool: &str, input: Value, tool_use_result: Value) -> [Value; 3] {
    [
        json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
            "type": "content_block_start", "index": 0,
            "content_block": {"type": "tool_use", "id": id, "name": tool, "input": {}}}}),
        call_line(id, tool, input),
        result_line(id, false, tool_use_result),
    ]
}

/// The configuration folder the plan fixture names.
pub fn config() -> TurnFacts {
    TurnFacts {
        config_dir: Some("/config".into()),
        ..TurnFacts::default()
    }
}

/// The string at `key` of `v`: the cards' own reader.
pub fn str_at<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    crate::claude_cards::str_at(v, key)
}
