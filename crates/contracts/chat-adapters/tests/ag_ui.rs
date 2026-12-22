//! The AG-UI 1.0 encoder: its goldens, written by scripts of frames and
//! checked byte for byte, every event valid against the frozen schema.

mod common;

use std::fs;
use std::path::PathBuf;

use common::{
    check_golden, delta, encode, ended, example, own_fixtures, plain_line, row, started,
    turn_started,
};
use helmsmith_chat_adapters::ag_ui::AgUi;
use helmsmith_chat_adapters::FrameView;
use helmsmith_protocol::agent::Role;
use helmsmith_protocol::chat::{ByeReason, LiveKind, TurnError, TurnOutcome};
use helmsmith_protocol::parts::PartKind;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

/// The frozen schema's digest, upstream's own pin.
const SCHEMA_SHA256: &str = "4b5c93226838a0e72d88e6c5df20633c686c49fcb75d9be2815c6cbf9e48e71a";

const THREAD: &str = "a1";
const RUN: &str = "run-1";

/// The five goldens, by file name.
const GOLDENS: [&str; 5] = [
    "ag_ui_golden.sse",
    "ag_ui_coverage_golden.sse",
    "ag_ui_stopped_golden.sse",
    "ag_ui_failed_golden.sse",
    "ag_ui_lagged_golden.sse",
];

fn golden_path(name: &str) -> PathBuf {
    own_fixtures().join(name)
}

/// The events of a stream, each `data:` line read as JSON.
fn events(out: &str) -> Vec<Value> {
    out.split("\n\n")
        .filter(|event| !event.is_empty())
        .map(|event| {
            let data = event
                .strip_prefix("data: ")
                .unwrap_or_else(|| panic!("an event is not one data line: {event}"));
            serde_json::from_str(data).unwrap_or_else(|e| panic!("a data line is not JSON: {e}"))
        })
        .collect()
}

fn golden_events(name: &str) -> Vec<Value> {
    let text = fs::read_to_string(golden_path(name))
        .unwrap_or_else(|e| panic!("{name} did not read: {e}"));
    events(&text)
}

fn types(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|e| e["type"].as_str().unwrap_or_else(|| panic!("no type: {e}")))
        .collect()
}

/// A tool call part of `Bash`, in `status`, with or without its input.
fn call(status: &str, input: bool, output: &str) -> Value {
    let mut part = json!({
        "_meta": {"more": false, "tool": "Bash"},
        "content": [],
        "kind": "execute",
        "locations": [],
        "status": status,
        "title": "cargo test",
        "toolCallId": "toolu_01",
    });
    if input {
        part["rawInput"] = json!({"command": "cargo test"});
    }
    if !output.is_empty() {
        part["content"] = json!([{"content": {"text": output, "type": "text"}, "type": "content"}]);
    }
    part
}

fn tool_row<'a>(id: &'a str, seq: u64, rev: u64, part: &'a Value) -> FrameView<'a> {
    row(
        id,
        seq,
        rev,
        Role::Tool,
        Some(PartKind::ToolCall),
        "Bash: cargo test",
        Some(part),
    )
}

/// The cards turn: a thought, a text, and a call pending then completed.
fn cards_golden() -> String {
    let thought = example(PartKind::Thought);
    let pending = call("pending", false, "");
    let completed = call("completed", false, "test result: ok. 12 passed");
    let frames = [
        turn_started("u1"),
        started("m1", LiveKind::Thought),
        delta("m1", "Reading the tests first."),
        FrameView::PartTokens {
            id: common::id("m1"),
            estimated_tokens: 240,
        },
        row(
            "m1",
            2,
            0,
            Role::Tool,
            Some(PartKind::Thought),
            "Thought for 6 s",
            Some(&thought),
        ),
        started("m2", LiveKind::Text),
        delta("m2", "All 12 tests pass."),
        row(
            "m2",
            3,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "All 12 tests pass.",
            None,
        ),
        tool_row("m3", 4, 0, &pending),
        tool_row("m3", 4, 1, &completed),
        ended("u1", TurnOutcome::Completed, None),
    ];
    encode(&mut AgUi::new(THREAD, RUN), &frames)
}

/// The ids of the coverage script's card rows, in order.
const CARD_IDS: [&str; 10] = ["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10"];

/// Every kind and the sequences real turns make: a text and a thought; a
/// call in three revisions; while a text is open, a call's start and then
/// its result; while a thought is open, another call's start, and later a
/// revision with no event of its own; a row of every other kind, of an
/// unknown kind and of none.
fn coverage_golden() -> String {
    let thought = example(PartKind::Thought);
    let pending = call("pending", false, "");
    let running = call("in_progress", true, "");
    let completed = call("completed", true, "test result: ok. 12 passed");
    let later = call("in_progress", true, "");
    let parts: Vec<(PartKind, Value)> = PartKind::ALL
        .into_iter()
        .filter(|kind| {
            !matches!(
                kind,
                PartKind::Text | PartKind::Thought | PartKind::ToolCall
            )
        })
        .chain([PartKind::Unknown])
        .map(|kind| (kind, example(kind)))
        .collect();
    let mut frames = vec![
        turn_started("u1"),
        started("m1", LiveKind::Text),
        delta("m1", "Let me look."),
        row(
            "m1",
            2,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "Let me look.",
            None,
        ),
        started("m2", LiveKind::Thought),
        delta("m2", "Reading the tests first."),
        row(
            "m2",
            3,
            0,
            Role::Tool,
            Some(PartKind::Thought),
            "Thought for 6 s",
            Some(&thought),
        ),
        tool_row("m3", 4, 0, &pending),
        tool_row("m3", 4, 1, &running),
        tool_row("m3", 4, 2, &completed),
        // A call's revisions written while a text is open: its start, then
        // its result.
        tool_row("m4", 5, 0, &pending),
        started("m5", LiveKind::Text),
        delta("m5", "Still "),
        tool_row("m4", 5, 1, &running),
        delta("m5", "going"),
        tool_row("m4", 5, 2, &completed),
        delta("m5", "."),
        row(
            "m5",
            6,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "Still going.",
            None,
        ),
        // Another call's start while a thought is open, then a revision of
        // it that gives only its Activity.
        tool_row("m7", 8, 0, &pending),
        started("m6", LiveKind::Thought),
        delta("m6", "Hmm, "),
        tool_row("m7", 8, 1, &running),
        delta("m6", "and "),
        tool_row("m7", 8, 2, &later),
        delta("m6", "then."),
        row(
            "m6",
            7,
            0,
            Role::Tool,
            Some(PartKind::Thought),
            "Thought for 1 s",
            Some(&thought),
        ),
    ];
    for (seq, ((kind, part), id)) in (9..).zip(parts.iter().zip(CARD_IDS)) {
        frames.push(row(
            id,
            seq,
            0,
            Role::Tool,
            Some(*kind),
            plain_line(*kind),
            Some(part),
        ));
    }
    frames.push(row("b1", 20, 0, Role::Tool, None, "Bash: ls", None));
    frames.push(tool_row("m7", 8, 3, &completed));
    frames.push(ended("u1", TurnOutcome::Completed, None));
    encode(&mut AgUi::new(THREAD, RUN), &frames)
}

fn stopped_golden() -> String {
    let frames = [
        turn_started("u1"),
        started("m1", LiveKind::Text),
        delta("m1", "Reading the"),
        ended("u1", TurnOutcome::Stopped, None),
    ];
    encode(&mut AgUi::new(THREAD, RUN), &frames)
}

fn failed_golden() -> String {
    let error = TurnError::turn_failed();
    let frames = [
        turn_started("u1"),
        // A failure line, a text that never streamed.
        row(
            "f1",
            2,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "Agent process failed: the stream ended",
            None,
        ),
        ended("u1", TurnOutcome::Failed, Some(&error)),
    ];
    encode(&mut AgUi::new(THREAD, RUN), &frames)
}

fn lagged_golden() -> String {
    let running = call("in_progress", true, "");
    let frames = [
        turn_started("u1"),
        tool_row("m1", 2, 0, &running),
        started("m2", LiveKind::Text),
        delta("m2", "Half a"),
        FrameView::Bye {
            reason: ByeReason::Lagged,
        },
    ];
    encode(&mut AgUi::new(THREAD, RUN), &frames)
}

#[test]
fn the_goldens_match_their_fixtures() {
    for (name, got) in [
        (GOLDENS[0], cards_golden()),
        (GOLDENS[1], coverage_golden()),
        (GOLDENS[2], stopped_golden()),
        (GOLDENS[3], failed_golden()),
        (GOLDENS[4], lagged_golden()),
    ] {
        check_golden(&golden_path(name), &got, false);
    }
}

#[test]
fn the_schema_is_the_frozen_one() {
    let bytes = fs::read(own_fixtures().join("ag-ui-1.0.schema.json"))
        .unwrap_or_else(|e| panic!("the schema did not read: {e}"));
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(digest, SCHEMA_SHA256);
}

#[test]
fn every_event_of_every_golden_is_valid() {
    let text = fs::read_to_string(own_fixtures().join("ag-ui-1.0.schema.json"))
        .unwrap_or_else(|e| panic!("the schema did not read: {e}"));
    let schema: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        schema["$schema"],
        json!("https://json-schema.org/draft/2020-12/schema")
    );
    let validator = jsonschema::draft202012::new(&schema).unwrap();
    for name in GOLDENS {
        for event in golden_events(name) {
            let errors: Vec<String> = validator
                .iter_errors(&event)
                .map(|e| e.to_string())
                .collect();
            assert!(errors.is_empty(), "{name}: {event}: {errors:?}");
        }
    }
    // A positive control: an event with a field beyond the schema's fails.
    let bad = json!({"type": "TEXT_MESSAGE_END", "messageId": "m1", "extra": 1});
    assert!(!validator.is_valid(&bad));
}

/// Whether `value` holds a JSON `null` anywhere.
fn holds_null(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.iter().any(holds_null),
        Value::Object(map) => map.values().any(holds_null),
        Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
    }
}

#[test]
fn no_event_holds_a_null() {
    for name in GOLDENS {
        for event in golden_events(name) {
            assert!(!holds_null(&event), "{name}: {event}");
        }
    }
}

#[test]
fn the_run_begins_and_ends_once() {
    for name in GOLDENS {
        let events = golden_events(name);
        let types = types(&events);
        assert_eq!(types[0], "RUN_STARTED", "{name}");
        let last = *types.last().unwrap();
        assert!(matches!(last, "RUN_FINISHED" | "RUN_ERROR"), "{name}");
        let ends = types
            .iter()
            .filter(|t| matches!(**t, "RUN_STARTED" | "RUN_FINISHED" | "RUN_ERROR"))
            .count();
        assert_eq!(ends, 2, "{name}");
    }
}

#[test]
fn nothing_is_left_open() {
    for name in GOLDENS {
        let events = golden_events(name);
        let last = events.len() - 1;
        let mut open: Vec<(String, String)> = Vec::new();
        let mut calls: Vec<String> = Vec::new();
        for event in &events[..last] {
            let kind = event["type"].as_str().unwrap();
            let id = event["messageId"]
                .as_str()
                .or(event["toolCallId"].as_str())
                .unwrap_or_default()
                .to_owned();
            if let Some(what) = kind.strip_suffix("_START") {
                if what != "RUN" {
                    open.push((what.to_owned(), id.clone()));
                }
            }
            if let Some(what) = kind.strip_suffix("_END") {
                let at = open.iter().rposition(|(w, i)| w == what && *i == id);
                let at = at.unwrap_or_else(|| panic!("{name}: {kind} of {id} was not open"));
                open.remove(at);
            }
            if kind == "TOOL_CALL_START" {
                calls.push(id.clone());
            }
            if kind == "TOOL_CALL_RESULT" {
                let answered = event["toolCallId"].as_str().unwrap_or_default();
                calls.retain(|call| call != answered);
            }
        }
        assert!(open.is_empty(), "{name}: left open {open:?}");
        assert!(calls.is_empty(), "{name}: unanswered {calls:?}");
    }
}

#[test]
fn a_tool_call_is_a_call_and_an_activity() {
    let events = golden_events(GOLDENS[0]);
    let of = |kind: &str| -> Vec<&Value> { events.iter().filter(|e| e["type"] == kind).collect() };
    let snapshots: Vec<u64> = of("ACTIVITY_SNAPSHOT")
        .iter()
        .filter(|e| e["activityType"] == "helmsmith.tool_call")
        .map(|e| e["content"]["rev"].as_u64().unwrap())
        .collect();
    assert_eq!(snapshots, [0, 1]);
    let starts = of("TOOL_CALL_START");
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0]["toolCallId"], "m3");
    assert_eq!(starts[0]["toolCallName"], "Bash");
    assert_eq!(starts[0]["parentMessageId"], "m3:call");
    let results = of("TOOL_CALL_RESULT");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["messageId"], "m3:result");
    assert_eq!(results[0]["content"], "test result: ok. 12 passed");
}

#[test]
fn a_call_s_input_is_its_arguments_as_json_text() {
    let events = golden_events(GOLDENS[1]);
    let args = events
        .iter()
        .find(|e| e["type"] == "TOOL_CALL_ARGS" && e["toolCallId"] == "m3")
        .expect("m3's arguments");
    assert_eq!(args["delta"], json!("{\"command\":\"cargo test\"}"));
    assert_eq!(
        args["metadata"],
        json!({"helmsmith": {"status": "in_progress", "more": false}})
    );
}

#[test]
fn a_thought_s_count_is_one_custom_event() {
    let events = golden_events(GOLDENS[0]);
    let custom: Vec<&Value> = events.iter().filter(|e| e["type"] == "CUSTOM").collect();
    assert_eq!(
        custom,
        [&json!({"type": "CUSTOM", "name": "helmsmith.thinking",
                 "value": {"estimatedTokens": 240}})]
    );
}

#[test]
fn a_call_s_result_says_its_status_in_its_metadata() {
    let events = golden_events(GOLDENS[0]);
    let result = events
        .iter()
        .find(|e| e["type"] == "TOOL_CALL_RESULT")
        .expect("the call's result");
    assert_eq!(
        result["metadata"],
        json!({"helmsmith": {"status": "completed", "more": false}})
    );
    // An unanswered call closed at a goodbye says it failed.
    let lagged = golden_events(GOLDENS[4]);
    let closed = lagged
        .iter()
        .find(|e| e["type"] == "TOOL_CALL_RESULT")
        .expect("the closed call's result");
    assert_eq!(closed["content"], "");
    assert_eq!(closed["metadata"]["helmsmith"]["status"], "failed");
}

#[test]
fn a_call_with_no_input_has_empty_arguments_and_its_own_fold() {
    // A call with no input has `{}`; `more` is its part's own fold, so a
    // call that simply has no input does not claim one.
    let arguments = |folded: bool| -> Value {
        let mut part = call("completed", false, "ok");
        part["_meta"]["more"] = json!(folded);
        let frames = [
            turn_started("u1"),
            tool_row("m1", 2, 0, &part),
            ended("u1", TurnOutcome::Completed, None),
        ];
        let got = encode(&mut AgUi::new(THREAD, RUN), &frames);
        events(&got)
            .into_iter()
            .find(|e| e["type"] == "TOOL_CALL_ARGS")
            .expect("the call's arguments")
    };
    for folded in [true, false] {
        let args = arguments(folded);
        assert_eq!(args["delta"], "{}");
        assert_eq!(args["metadata"]["helmsmith"]["more"], json!(folded));
    }
}

#[test]
fn a_delta_over_64_kib_is_sent_in_pieces() {
    let text = "€".repeat(50_000);
    let frames = [
        turn_started("u1"),
        started("m1", LiveKind::Text),
        delta("m1", &text),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AgUi::new(THREAD, RUN), &frames);
    let events = events(&got);
    let sizes: Vec<usize> = events
        .iter()
        .filter(|e| e["type"] == "TEXT_MESSAGE_CONTENT")
        .map(|e| e["delta"].as_str().unwrap().len())
        .collect();
    assert_eq!(sizes, [65_535, 65_535, 18_930]);
}

#[test]
fn a_text_that_never_streamed_is_sent_in_pieces_too() {
    // A reply given only at the end, or a failure line, of 150,000 bytes.
    let text = "€".repeat(50_000);
    let frames = [
        turn_started("u1"),
        row(
            "r1",
            2,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            &text,
            None,
        ),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AgUi::new(THREAD, RUN), &frames);
    let events = events(&got);
    let contents: Vec<&str> = events
        .iter()
        .filter(|e| e["type"] == "TEXT_MESSAGE_CONTENT")
        .map(|e| e["delta"].as_str().unwrap())
        .collect();
    let sizes: Vec<usize> = contents.iter().map(|c| c.len()).collect();
    assert_eq!(sizes, [65_535, 65_535, 18_930]);
    assert!(
        contents.concat() == text,
        "the pieces do not join to the row's text"
    );
    let starts = events
        .iter()
        .filter(|e| e["type"] == "TEXT_MESSAGE_START")
        .count();
    let ends = events
        .iter()
        .filter(|e| e["type"] == "TEXT_MESSAGE_END")
        .count();
    assert_eq!((starts, ends), (1, 1), "one message");
}

#[test]
fn the_coverage_golden_holds_every_kind() {
    let events = golden_events(GOLDENS[1]);
    let types = types(&events);
    assert!(types.contains(&"TEXT_MESSAGE_START"));
    assert!(types.contains(&"REASONING_MESSAGE_START"));
    assert!(types.contains(&"TOOL_CALL_START") && types.contains(&"TOOL_CALL_RESULT"));
    let activities: std::collections::BTreeSet<&str> = events
        .iter()
        .filter(|e| e["type"] == "ACTIVITY_SNAPSHOT")
        .map(|e| e["activityType"].as_str().unwrap())
        .collect();
    let mut want: std::collections::BTreeSet<String> = PartKind::ALL
        .iter()
        .filter(|kind| !matches!(kind, PartKind::Text | PartKind::Thought))
        .map(|kind| format!("helmsmith.{}", kind.as_str()))
        .collect();
    want.insert("helmsmith.line".to_owned());
    let want: std::collections::BTreeSet<&str> = want.iter().map(String::as_str).collect();
    assert_eq!(activities, want);
    // The line for an unknown kind and for no kind.
    let lines: Vec<&str> = events
        .iter()
        .filter(|e| e["activityType"] == "helmsmith.line")
        .map(|e| e["content"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(lines, ["A chart", "Bash: ls"]);
}

#[test]
fn the_outcomes() {
    let last = |name: &str| golden_events(name).pop().unwrap();
    let cards = last(GOLDENS[0]);
    assert_eq!(cards["type"], "RUN_FINISHED");
    assert!(cards.get("outcome").is_none(), "absent means success");
    assert_eq!(
        (cards["threadId"].clone(), cards["runId"].clone()),
        (json!(THREAD), json!(RUN))
    );
    let stopped = last(GOLDENS[2]);
    assert_eq!(stopped["outcome"], json!({"type": "cancelled"}));
    let failed = last(GOLDENS[3]);
    assert_eq!(
        (failed["type"].clone(), failed["code"].clone()),
        (json!("RUN_ERROR"), json!("turn_failed"))
    );
    assert_eq!(failed["message"], "The agent stopped unexpectedly.");
    let lagged = last(GOLDENS[4]);
    assert_eq!(
        (lagged["type"].clone(), lagged["code"].clone()),
        (json!("RUN_ERROR"), json!("lagged"))
    );
}

#[test]
fn a_failure_line_is_a_whole_message_with_its_row() {
    let events = golden_events(GOLDENS[3]);
    let types = types(&events);
    assert_eq!(
        types,
        [
            "RUN_STARTED",
            "TEXT_MESSAGE_START",
            "TEXT_MESSAGE_CONTENT",
            "TEXT_MESSAGE_END",
            "RUN_ERROR"
        ]
    );
    assert_eq!(
        events[1]["metadata"],
        json!({"helmsmith": {"rev": 0, "seq": 2}})
    );
}
