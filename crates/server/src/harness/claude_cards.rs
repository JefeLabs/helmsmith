//! The turn's mapper: the part events Claude Code's lines make. A card is
//! made of several lines (a thought's start, its text, the line that gives
//! its length, its stop; a tool call's start, its input, its result), so
//! the line reader keeps one [`Cards`] for the turn and gives it every line,
//! after the line's other events.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use serde_json::Value;
use smithagents_core::parts::ToolCall;

use super::{HarnessEvent, PartEvent};
use tools::{begun, makes_card, tool_call};

mod tools;

/// What the daemon knows of a turn before its first line. `Debug` prints
/// whether a folder is known, never it.
#[derive(Clone, Default)]
pub struct TurnFacts {
    /// The program's configuration folder, when the daemon knows it.
    pub config_dir: Option<PathBuf>,
}

impl fmt::Debug for TurnFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnFacts")
            .field("config_dir_known", &self.config_dir.is_some())
            .finish()
    }
}

/// A turn's cards: the part events Claude Code's lines make, in order.
/// `Debug` prints counts only.
pub struct Cards {
    facts: TurnFacts,
    /// The thought a line began and no line has ended yet.
    thought: Option<RunningThought>,
    /// The tool calls begun whose result has not come, by tool use id.
    calls: HashMap<String, ToolCall>,
}

/// What a running thought's lines have said of it so far.
struct RunningThought {
    /// Its block's index in its message: the stop of this index ends it.
    index: Option<u64>,
    /// Its length, as the `assistant` line that holds it gives it.
    duration_ms: Option<u64>,
    /// Whether any of its text was given.
    texted: bool,
}

impl fmt::Debug for Cards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cards")
            .field("facts", &self.facts)
            .field("thought_running", &self.thought.is_some())
            .field("calls_running", &self.calls.len())
            .finish_non_exhaustive()
    }
}

impl Cards {
    /// A turn's mapper, before the turn's first line.
    pub fn new(facts: TurnFacts) -> Cards {
        Cards {
            facts,
            thought: None,
            calls: HashMap::new(),
        }
    }

    /// The part events of `line`, given after the line's other events.
    pub fn line(&mut self, line: &Value) -> Vec<HarnessEvent> {
        // A sub-agent's lines are marked with the id of the tool call that
        // started it: they are not this agent's reply, and make no card.
        if line.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
            return Vec::new();
        }
        let events = match str_at(line, "type") {
            Some("stream_event") => match line.get("event") {
                Some(event) => self.stream_event(event),
                None => Vec::new(),
            },
            Some("system") if str_at(line, "subtype") == Some("thinking_tokens") => {
                thinking_tokens(line)
            }
            Some("assistant") => self.assistant(line),
            Some("user") => self.user(line),
            _ => Vec::new(),
        };
        events.into_iter().map(HarnessEvent::Part).collect()
    }

    /// A thinking block's start, text and stop; a tool call's start.
    fn stream_event(&mut self, event: &Value) -> Vec<PartEvent> {
        let index = event.get("index").and_then(Value::as_u64);
        match str_at(event, "type") {
            Some("content_block_start") => match event.get("content_block") {
                Some(block) => self.block_started(block, index),
                None => Vec::new(),
            },
            Some("content_block_delta") => match event.get("delta") {
                Some(delta) => self.thinking_delta(delta),
                None => Vec::new(),
            },
            // The thought is let go at its stop: each message counts its
            // blocks from 0 again, so a later block of the same index (a
            // tool call's) ends nothing.
            Some("content_block_stop")
                if self
                    .thought
                    .as_ref()
                    .is_some_and(|thought| thought.index == index) =>
            {
                let duration_ms = self.thought.take().and_then(|thought| thought.duration_ms);
                vec![PartEvent::ThoughtEnded { duration_ms }]
            }
            _ => Vec::new(),
        }
    }

    /// A block's start: a thought's begins; a tool call's is made
    /// `pending`, its tool's name for its title, and kept by its id.
    fn block_started(&mut self, block: &Value, index: Option<u64>) -> Vec<PartEvent> {
        match str_at(block, "type") {
            Some("thinking") => {
                self.thought = Some(RunningThought {
                    index,
                    duration_ms: None,
                    texted: false,
                });
                vec![PartEvent::ThoughtStarted]
            }
            Some("tool_use") => {
                let (Some(id), Some(tool)) = (str_at(block, "id"), str_at(block, "name")) else {
                    return Vec::new();
                };
                if !makes_card(tool) {
                    return Vec::new();
                }
                let call = begun(id, tool);
                self.calls.insert(id.to_owned(), call.clone());
                vec![tool_call(call)]
            }
            _ => Vec::new(),
        }
    }

    /// A `thinking_delta`'s text, when it has any; a `signature_delta` and
    /// every other delta give nothing.
    fn thinking_delta(&mut self, delta: &Value) -> Vec<PartEvent> {
        if str_at(delta, "type") != Some("thinking_delta") {
            return Vec::new();
        }
        match str_at(delta, "thinking") {
            Some(text) if !text.is_empty() => {
                if let Some(thought) = &mut self.thought {
                    thought.texted = true;
                }
                vec![PartEvent::ThoughtText {
                    text: text.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// An `assistant` line: the running thought's block, then the input of
    /// each of its tool calls, in the line's order.
    fn assistant(&mut self, line: &Value) -> Vec<PartEvent> {
        let blocks = line
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let mut events = self.thinking_block(line, blocks);
        events.extend(
            blocks
                .iter()
                .filter(|block| str_at(block, "type") == Some("tool_use"))
                .filter_map(|block| self.call_input(block)),
        );
        events
    }

    /// The running thought's block of an `assistant` line: its length is
    /// kept for the thought's stop, and its text is given when none of it
    /// streamed (a version that writes it only here).
    fn thinking_block(&mut self, line: &Value, blocks: &[Value]) -> Vec<PartEvent> {
        let Some(thought) = &mut self.thought else {
            return Vec::new();
        };
        let Some(block) = blocks
            .iter()
            .find(|block| str_at(block, "type") == Some("thinking"))
        else {
            return Vec::new();
        };
        if let Some(duration_ms) = line.get("thinking_duration_ms").and_then(Value::as_u64) {
            thought.duration_ms = Some(duration_ms);
        }
        match str_at(block, "thinking") {
            Some(text) if !thought.texted && !text.is_empty() => {
                thought.texted = true;
                vec![PartEvent::ThoughtText {
                    text: text.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// A `user` line's tool results, each matched to its call by id. The
    /// line's `tool_use_result` is a result's only when the line holds that
    /// one result.
    fn user(&mut self, line: &Value) -> Vec<PartEvent> {
        let results: Vec<&Value> = line
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|block| str_at(block, "type") == Some("tool_result"))
                    .collect()
            })
            .unwrap_or_default();
        let tool_use_result = match results.len() {
            1 => line.get("tool_use_result"),
            _ => None,
        };
        results
            .into_iter()
            .filter_map(|result| self.call_ended(result, tool_use_result))
            .collect()
    }
}

/// A `system` `thinking_tokens` line's estimate of the running thought.
fn thinking_tokens(line: &Value) -> Vec<PartEvent> {
    line.get("estimated_tokens")
        .and_then(Value::as_u64)
        .map(|estimated| PartEvent::ThinkingTokens { estimated })
        .into_iter()
        .collect()
}

/// The string at `key` of `v`.
fn str_at<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::harness::claude::ClaudeLines;
    use crate::harness::run::RunParser;

    /// The text of the fixture `name`.
    fn fixture(name: &str) -> String {
        let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    pub(super) fn lines_of(name: &str) -> Vec<Value> {
        fixture(name)
            .lines()
            .enumerate()
            .map(|(n, line)| {
                serde_json::from_str(line).unwrap_or_else(|e| panic!("{name}:{n}: {e}"))
            })
            .collect()
    }

    /// The part events of `lines`, through one [`Cards`].
    pub(super) fn cards_of_lines(lines: &[Value]) -> Vec<HarnessEvent> {
        let mut cards = Cards::new(TurnFacts::default());
        lines.iter().flat_map(|line| cards.line(line)).collect()
    }

    /// The part events of every line of the fixture `name`, through one
    /// [`Cards`].
    pub(super) fn cards_of(name: &str) -> Vec<HarnessEvent> {
        cards_of_lines(&lines_of(name))
    }

    /// Every event of the fixture `name` through [`ClaudeLines`], so a part
    /// event is seen among the line's other events.
    fn parts_of(name: &str) -> Vec<HarnessEvent> {
        let mut lines = ClaudeLines::new(TurnFacts::default());
        fixture(name)
            .lines()
            .enumerate()
            .flat_map(|(n, line)| {
                lines
                    .line(line)
                    .unwrap_or_else(|e| panic!("{name}:{n}: {e}"))
            })
            .collect()
    }

    fn part(event: PartEvent) -> HarnessEvent {
        HarnessEvent::Part(event)
    }

    /// The text of every `ThoughtText`, joined.
    fn thought_texts(events: &[HarnessEvent]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtText { text }) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The duration of every `ThoughtEnded`, in order.
    fn ended(events: &[HarnessEvent]) -> Vec<Option<u64>> {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtEnded { duration_ms }) => Some(*duration_ms),
                _ => None,
            })
            .collect()
    }

    /// The thinking fixture's lines from its thought's start to its stop:
    /// the counts, the deltas, the signature, the `assistant` line.
    fn thinking_lines() -> Vec<Value> {
        let lines = lines_of("claude_cards_thinking.jsonl");
        let at = |kind: &str| {
            lines
                .iter()
                .position(|line| line["event"]["type"] == kind)
                .unwrap_or_else(|| panic!("no {kind}"))
        };
        lines[at("content_block_start")..=at("content_block_stop")].to_vec()
    }

    /// Every tool call of `events`, in order.
    pub(super) fn tool_calls(events: &[HarnessEvent]) -> impl Iterator<Item = &ToolCall> {
        events.iter().filter_map(|e| match e {
            HarnessEvent::Part(PartEvent::ToolCall(call)) => Some(call.as_ref()),
            _ => None,
        })
    }

    /// The last of each tool call `events` give, in the order their ids
    /// first came.
    pub(super) fn last_call_by_id(events: &[HarnessEvent]) -> Vec<ToolCall> {
        let mut calls: Vec<ToolCall> = Vec::new();
        for call in tool_calls(events) {
            match calls
                .iter_mut()
                .find(|kept| kept.tool_call_id == call.tool_call_id)
            {
                Some(kept) => *kept = call.clone(),
                None => calls.push(call.clone()),
            }
        }
        calls
    }

    /// `lines` as a sub-agent's: each marked with the tool call that
    /// started it.
    fn as_sub_agent(lines: &[Value]) -> Vec<Value> {
        lines
            .iter()
            .cloned()
            .map(|mut line| {
                line["parent_tool_use_id"] = json!("toolu_fx_09");
                line
            })
            .collect()
    }

    #[test]
    fn a_summarized_thought_starts_streams_counts_and_ends_with_its_duration() {
        let events = cards_of("claude_cards_thinking.jsonl");
        assert_eq!(events.first(), Some(&part(PartEvent::ThoughtStarted)));
        let text: String = thought_texts(&events);
        assert_eq!(
            text.len(),
            232,
            "the deltas once, not the assistant line's copy too"
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. })))
                .count(),
            18,
            "one for each delta that holds text, as it streams"
        );
        assert!(
            events
                .iter()
                .filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. })))
                .count()
                >= 2
        );
        assert_eq!(ended(&events), [Some(1809)]);
        let at_end = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. })))
            .unwrap();
        assert!(!events[at_end..]
            .iter()
            .any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. }))));
    }

    #[test]
    fn a_thought_with_no_text_keeps_its_count_and_duration() {
        let events = cards_of("claude_cards_thinking_omitted.jsonl");
        assert_eq!(thought_texts(&events), "");
        assert_eq!(ended(&events), [Some(880)]);
        assert!(events
            .iter()
            .any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. }))));
    }

    #[test]
    fn unrecorded_a_thought_whose_text_comes_only_on_the_assistant_line() {
        let lines = [
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": ""}}}),
            json!({"type": "assistant", "parent_tool_use_id": null, "thinking_duration_ms": 1200,
                "message": {"content": [{"type": "thinking", "thinking": "Why", "signature": "sig"}]}}),
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_stop", "index": 0}}),
        ];
        assert_eq!(
            cards_of_lines(&lines),
            [
                part(PartEvent::ThoughtStarted),
                part(PartEvent::ThoughtText { text: "Why".into() }),
                part(PartEvent::ThoughtEnded {
                    duration_ms: Some(1200)
                }),
            ]
        );
    }

    #[test]
    fn each_message_s_thought_ends_once_though_indexes_start_again() {
        // Three of the six messages open with a thought at index 0; the other three open with
        // an Edit, a text and a Read at index 0, after a thought at index 0 has stopped.
        let marks: Vec<&str> = cards_of("claude_cards_edits.jsonl")
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtStarted) => Some("start"),
                HarnessEvent::Part(PartEvent::ThoughtEnded { .. }) => Some("end"),
                _ => None,
            })
            .collect();
        assert_eq!(marks, ["start", "end", "start", "end", "start", "end"]);
    }

    #[test]
    fn a_sub_agent_s_thinking_gives_nothing() {
        assert!(
            !cards_of_lines(&thinking_lines()).is_empty(),
            "the main agent's lines make a thought"
        );
        assert!(cards_of_lines(&as_sub_agent(&thinking_lines())).is_empty());
    }

    #[test]
    fn text_and_thought_events_keep_the_order_of_their_lines() {
        let events = parts_of("claude_cards_thinking.jsonl");
        let ended = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. })))
            .unwrap();
        let text = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::AssistantText { .. }))
            .unwrap();
        assert!(ended < text);
    }

    #[test]
    fn a_turn_s_facts_and_cards_print_no_folder() {
        let facts = TurnFacts {
            config_dir: Some("/config-s3cr3t".into()),
        };
        let mut cards = Cards::new(facts.clone());
        cards.line(&thinking_lines()[0]);
        for printed in [format!("{facts:?}"), format!("{cards:?}")] {
            assert!(printed.contains("config_dir_known: true"), "{printed}");
            assert!(!printed.contains("s3cr3t"), "the folder is printed");
        }
    }
}
