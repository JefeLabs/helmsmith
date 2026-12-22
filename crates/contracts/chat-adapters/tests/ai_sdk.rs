//! The AI SDK encoder: its goldens, written by scripts of frames and checked
//! byte for byte, and its rules for rows and deltas.

mod common;

use std::fs;

use common::{
    check_golden, daemon_fixtures, delta, encode, ended, events, example, plain_line, row, started,
    turn_started, types,
};
use helmsmith_chat_adapters::ai_sdk::{AiSdk, Chunk, DONE_SSE, STREAM_HEADER};
use helmsmith_chat_adapters::{ChatEncoder, Flow, FrameView};
use helmsmith_protocol::agent::Role;
use helmsmith_protocol::chat::{LiveKind, TurnError, TurnOutcome};
use helmsmith_protocol::parts::{Part, PartKind};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

/// The hex SHA-256 of `bytes`.
fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn the_two_original_goldens_are_unchanged() {
    for (name, digest) in [
        (
            "ui_stream_golden.sse",
            "b5150a0c5bd821f87f8e5070ec017d6f93a17fad036514946209892ed7973d06",
        ),
        (
            "ui_stream_cards_golden.sse",
            "f83f8fc7d3c76bd5d91b90bed12223ae8720a9984c95926a34ca3d1298f89356",
        ),
    ] {
        let bytes = fs::read(daemon_fixtures().join(name))
            .unwrap_or_else(|e| panic!("{name} did not read: {e}"));
        assert_eq!(sha256(&bytes), digest, "{name}");
    }
}

#[test]
fn the_golden_matches_its_fixture() {
    let frames = [
        turn_started("u1"),
        started("t1", LiveKind::Text),
        delta("t1", "Hello"),
        delta("t1", " \"world\"\nCaf\u{e9}"),
        row(
            "t1",
            2,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "Hello \"world\"\nCaf\u{e9}",
            None,
        ),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AiSdk::new("msg_golden"), &frames);
    check_golden(&daemon_fixtures().join("ui_stream_golden.sse"), &got, true);
}

#[test]
fn the_cards_golden_matches_its_fixture() {
    let thought = example(PartKind::Thought);
    let call = |status: &str, content: Value| {
        json!({
            "_meta": {"more": false, "tool": "Bash"},
            "content": content,
            "kind": "execute",
            "locations": [],
            "status": status,
            "title": "cargo test",
            "toolCallId": "toolu_01",
        })
    };
    let pending = call("pending", json!([]));
    let completed = call(
        "completed",
        json!([{
            "content": {"text": "test result: ok. 12 passed", "type": "text"},
            "type": "content",
        }]),
    );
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
        row(
            "m3",
            4,
            0,
            Role::Tool,
            Some(PartKind::ToolCall),
            "Bash: cargo test",
            Some(&pending),
        ),
        row(
            "m3",
            4,
            1,
            Role::Tool,
            Some(PartKind::ToolCall),
            "Bash: cargo test",
            Some(&completed),
        ),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AiSdk::new("msg_cards"), &frames);
    check_golden(
        &daemon_fixtures().join("ui_stream_cards_golden.sse"),
        &got,
        true,
    );
}

#[test]
fn the_stopped_golden_matches_its_fixture() {
    let frames = [
        turn_started("u1"),
        started("t1", LiveKind::Text),
        delta("t1", "Reading the"),
        ended("u1", TurnOutcome::Stopped, None),
    ];
    let got = encode(&mut AiSdk::new("msg_stopped"), &frames);
    let types = types(&events(&got)).join(" ");
    assert_eq!(
        types, "start start-step text-start text-delta text-end finish-step finish [DONE]",
        "a stop finishes with no error"
    );
    check_golden(
        &daemon_fixtures().join("ui_stream_stopped_golden.sse"),
        &got,
        false,
    );
}

#[test]
fn the_cut_thought_golden_matches_its_fixture() {
    // A thought cut at its bound: the stored text's tail past what streamed
    // (the cut's mark) comes as a delta before the row.
    let part = json!({
        "_meta": {"more": false}, "durationMs": 2000,
        "text": "Thinking it through\n[… 12 bytes cut …]"
    });
    let frames = [
        turn_started("u1"),
        started("m1", LiveKind::Thought),
        delta("m1", "Thinking it through"),
        delta("m1", "\n[… 12 bytes cut …]"),
        row(
            "m1",
            2,
            0,
            Role::Tool,
            Some(PartKind::Thought),
            "Thought for 2 s",
            Some(&part),
        ),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AiSdk::new("msg_cut_thought"), &frames);
    let events = events(&got);
    let at = |kind: &str| types(&events).iter().rposition(|t| *t == kind).unwrap();
    assert!(at("reasoning-delta") < at("reasoning-end"));
    let joined: String = events
        .iter()
        .filter(|e| e["type"] == "reasoning-delta")
        .map(|e| e["delta"].as_str().unwrap())
        .collect();
    assert_eq!(joined, part["text"].as_str().unwrap());
    check_golden(
        &daemon_fixtures().join("ui_stream_cut_thought_golden.sse"),
        &got,
        false,
    );
}

/// The ids of the coverage script's rows after its text, in order.
const ROW_IDS: [&str; 12] = [
    "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9", "m10", "m11", "m12", "m13",
];

/// A script with a text and a thought each streamed and stored, a row of
/// every other written kind, and one of a kind this build does not know.
fn coverage_script(parts: &[(PartKind, Value)]) -> Vec<FrameView<'_>> {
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
    ];
    for (seq, ((kind, part), id)) in (3..).zip(parts.iter().zip(ROW_IDS)) {
        if *kind == PartKind::Thought {
            frames.push(started(id, LiveKind::Thought));
            frames.push(delta(id, "Reading the tests first."));
        }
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
    frames.push(ended("u1", TurnOutcome::Completed, None));
    frames
}

/// Every written kind but a text, then `Unknown`, each with its example.
fn coverage_parts() -> Vec<(PartKind, Value)> {
    PartKind::ALL
        .into_iter()
        .filter(|kind| *kind != PartKind::Text)
        .chain([PartKind::Unknown])
        .map(|kind| (kind, example(kind)))
        .collect()
}

#[test]
fn the_coverage_golden_matches_its_fixture() {
    let parts = coverage_parts();
    let got = encode(&mut AiSdk::new("msg_coverage"), &coverage_script(&parts));
    let events = events(&got);
    let cards: Vec<(&str, &Value)> = events
        .iter()
        .filter(|e| e["type"] == "data-part")
        .map(|e| (e["data"]["kind"].as_str().unwrap(), &e["data"]["part"]))
        .collect();
    let mut want: Vec<&str> = PartKind::ALL
        .iter()
        .filter(|kind| !matches!(kind, PartKind::Text | PartKind::Thought))
        .map(|kind| kind.as_str())
        .collect();
    want.push("unknown");
    assert_eq!(
        cards.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        want
    );
    // A kind this build does not know carries its plain line.
    assert_eq!(cards.last().map(|(_, part)| *part), Some(&json!("A chart")));
    let streamed = types(&events);
    assert!(streamed.contains(&"text-end") && streamed.contains(&"reasoning-end"));
    check_golden(
        &daemon_fixtures().join("ui_stream_coverage_golden.sse"),
        &got,
        false,
    );
}

#[test]
fn each_example_part_reads_as_its_kind() {
    for kind in PartKind::ALL {
        if kind == PartKind::Text {
            continue;
        }
        let read = Part::from_value(kind, example(kind));
        assert!(read.is_ok(), "{}: {read:?}", kind.as_str());
    }
}

#[test]
fn rows_that_never_streamed_send_nothing() {
    let thought = example(PartKind::Thought);
    let frames = [
        row("u1", 1, 0, Role::User, Some(PartKind::Text), "hi", None),
        turn_started("u1"),
        // A failure line, a thought stored with no stream, a bare tool line.
        row(
            "f1",
            2,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "Agent process failed: x",
            None,
        ),
        row(
            "m1",
            3,
            0,
            Role::Tool,
            Some(PartKind::Thought),
            "Thought for 6 s",
            Some(&thought),
        ),
        row("b1", 4, 0, Role::Tool, None, "Bash: ls", None),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AiSdk::new("msg"), &frames);
    assert_eq!(
        types(&events(&got)).join(" "),
        "start start-step finish-step finish [DONE]"
    );
}

#[test]
fn a_delta_after_a_card_reopens_its_text() {
    let part = example(PartKind::Plan);
    let frames = [
        turn_started("u1"),
        started("t1", LiveKind::Text),
        delta("t1", "a"),
        row(
            "p1",
            2,
            0,
            Role::Tool,
            Some(PartKind::Plan),
            "Plan",
            Some(&part),
        ),
        delta("t1", "b"),
        row(
            "t1",
            3,
            0,
            Role::Assistant,
            Some(PartKind::Text),
            "ab",
            None,
        ),
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AiSdk::new("msg"), &frames);
    assert_eq!(
        types(&events(&got))[2..9].join(" "),
        "text-start text-delta text-end data-part text-start text-delta text-end"
    );
}

#[test]
fn a_delta_for_an_id_never_started_is_dropped() {
    let frames = [
        turn_started("u1"),
        delta("t9", "lost"),
        FrameView::PartTokens {
            id: common::id("t9"),
            estimated_tokens: 3,
        },
        ended("u1", TurnOutcome::Completed, None),
    ];
    let got = encode(&mut AiSdk::new("msg"), &frames);
    assert!(
        !got.contains("lost") && !got.contains("data-thinking"),
        "{got}"
    );
}

#[test]
fn a_failed_turn_and_a_goodbye_end_with_their_sentence() {
    let failed = TurnError::turn_failed();
    let got = encode(
        &mut AiSdk::new("msg"),
        &[ended("u1", TurnOutcome::Failed, Some(&failed))],
    );
    assert!(
        got.contains("\"errorText\":\"The agent stopped unexpectedly.\""),
        "{got}"
    );
    let got = encode(
        &mut AiSdk::new("msg"),
        &[FrameView::Bye {
            reason: helmsmith_protocol::chat::ByeReason::Lagged,
        }],
    );
    assert!(got.contains(helmsmith_chat_adapters::LAGGED), "{got}");
    assert!(got.ends_with(DONE_SSE));
}

#[test]
fn nothing_follows_the_end() {
    let mut encoder = AiSdk::new("msg");
    let mut out = Vec::new();
    encoder.open(&mut out);
    let flow = encoder.frame(&ended("u1", TurnOutcome::Completed, None), &mut out);
    assert_eq!(flow, Flow::Done);
    assert_eq!(out.last().map(String::as_str), Some(DONE_SSE));
}

#[test]
fn chunks_serialize_to_exact_lines() {
    let cases = [
        (
            Chunk::Start {
                message_id: "m1".into(),
            },
            "data: {\"type\":\"start\",\"messageId\":\"m1\"}\n\n",
        ),
        (Chunk::StartStep, "data: {\"type\":\"start-step\"}\n\n"),
        (
            Chunk::TextStart { id: "t1".into() },
            "data: {\"type\":\"text-start\",\"id\":\"t1\"}\n\n",
        ),
        (
            Chunk::TextDelta {
                id: "t1".into(),
                delta: "Hello".into(),
            },
            "data: {\"type\":\"text-delta\",\"id\":\"t1\",\"delta\":\"Hello\"}\n\n",
        ),
        (
            Chunk::TextEnd { id: "t1".into() },
            "data: {\"type\":\"text-end\",\"id\":\"t1\"}\n\n",
        ),
        (Chunk::FinishStep, "data: {\"type\":\"finish-step\"}\n\n"),
        (Chunk::Finish, "data: {\"type\":\"finish\"}\n\n"),
        (
            Chunk::Error {
                error_text: "boom".into(),
            },
            "data: {\"type\":\"error\",\"errorText\":\"boom\"}\n\n",
        ),
    ];
    for (chunk, want) in cases {
        assert_eq!(chunk.to_sse(), want);
    }
}

#[test]
fn constants_match_protocol() {
    assert_eq!(DONE_SSE, "data: [DONE]\n\n");
    assert_eq!(STREAM_HEADER, ("x-vercel-ai-ui-message-stream", "v1"));
}

#[test]
fn tricky_text_round_trips_on_one_line() {
    let text = "a\"b\nc\\d é😀";
    let sse = Chunk::TextDelta {
        id: "t".into(),
        delta: text.into(),
    }
    .to_sse();
    let body = sse
        .strip_prefix("data: ")
        .unwrap()
        .strip_suffix("\n\n")
        .unwrap();
    assert!(!body.contains('\n'));
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(v["delta"], text);
    assert_eq!(v["type"], "text-delta");
}
