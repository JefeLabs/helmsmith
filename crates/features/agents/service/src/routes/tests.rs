//! The chat stream's tests: what `chat_stream` sends for a turn's frames on
//! the hub, and when it ends.

use std::convert::Infallible;

use axum::body::Bytes;
use serde_json::json;

use super::agents::{chat_stream, ChatStream};
use crate::ui_stream::Chunk;
use helmsmith_chat_adapters::LAGGED;
use helmsmith_kernel::events::{DeltaHub, DeltaRx, DELTA_CAPACITY};
use helmsmith_protocol::agent::{ChatMessage, TurnMode};
use helmsmith_protocol::chat::{ChatFrame, LiveKind, TurnError, TurnOutcome};
use helmsmith_protocol::ids::{AgentId, MessageId};

/// The end of the turn `turn`, `outcome`, as the daemon publishes it.
fn ended(turn: MessageId, outcome: TurnOutcome) -> ChatFrame {
    let error = (outcome == TurnOutcome::Failed).then(TurnError::turn_failed);
    ChatFrame::TurnEnded {
        turn,
        outcome,
        error,
    }
}

/// The user's message `id` to `agent`: `hi`.
fn message(agent: AgentId, id: MessageId) -> ChatMessage {
    ChatMessage {
        id,
        agent_id: agent,
        seq: 1,
        role: helmsmith_protocol::agent::Role::User,
        text: "hi".into(),
        created_at: chrono::Utc::now(),
        mode: None,
        kind: None,
        part: None,
        open: false,
        rev: 0,
        updated_at: None,
        from_cli: false,
    }
}

/// The person's row `id`, as the hub carries it before the turn starts.
fn user_row(agent: AgentId, id: MessageId) -> ChatFrame {
    ChatFrame::Part {
        message: Box::new(message(agent, id)),
    }
}

async fn collect(stream: impl futures::Stream<Item = Result<Bytes, Infallible>>) -> String {
    use futures::StreamExt;
    let parts: Vec<_> = stream.collect().await;
    parts
        .into_iter()
        .map(|p| String::from_utf8(p.unwrap().to_vec()).unwrap())
        .collect()
}

fn stream_of(
    id: AgentId,
    fence: MessageId,
    deltas: DeltaRx,
    in_flight: bool,
) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
    chat_stream(ChatStream::new(
        id,
        fence,
        deltas,
        Box::new(move || in_flight),
    ))
}

/// The live part `id` of `kind` begins, as the hub carries it.
fn started(id: MessageId, kind: LiveKind) -> ChatFrame {
    ChatFrame::PartStarted { id, kind }
}

/// More text `text` of the live part `id`, as the hub carries it.
fn delta(id: MessageId, text: &str) -> ChatFrame {
    ChatFrame::PartDelta {
        id,
        text: text.into(),
    }
}

/// The stored row of the live part `id` of `kind`, which ends it.
fn live_row(agent: AgentId, id: MessageId, kind: LiveKind) -> ChatFrame {
    let mut row = message(agent, id);
    row.role = helmsmith_protocol::agent::Role::Assistant;
    row.kind = Some(match kind {
        LiveKind::Text => helmsmith_protocol::parts::PartKind::Text,
        LiveKind::Thought => helmsmith_protocol::parts::PartKind::Thought,
    });
    if kind == LiveKind::Thought {
        row.role = helmsmith_protocol::agent::Role::Tool;
        row.part = Some(json!({"durationMs": 1, "_meta": {"more": false}}));
    }
    ChatFrame::Part {
        message: Box::new(row),
    }
}

#[tokio::test]
async fn chat_stream_fences_on_its_own_message() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let prev = MessageId::new();
    let text_id = MessageId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    // The previous turn's tail and end, published before our message.
    hub.publish(id, Some(prev), started(text_id, LiveKind::Text));
    hub.publish(id, Some(prev), delta(text_id, "stale"));
    hub.publish(id, Some(prev), ended(prev, TurnOutcome::Completed));
    // A row written outside any turn, and another turn's frames.
    hub.publish(id, None, user_row(id, MessageId::new()));
    let other = MessageId::new();
    hub.publish(id, Some(other), started(text_id, LiveKind::Text));
    hub.publish(id, Some(other), delta(text_id, "stale2"));
    hub.publish(id, Some(fence), user_row(id, fence));
    hub.publish(id, Some(fence), started(text_id, LiveKind::Text));
    hub.publish(id, Some(fence), delta(text_id, "own"));
    hub.publish(id, Some(fence), ended(fence, TurnOutcome::Completed));
    let out = collect(stream_of(id, fence, deltas, true)).await;
    assert!(out.contains(r#""delta":"own""#), "{out}");
    assert!(!out.contains("stale"), "{out}");
    assert!(!out.contains("error"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test]
async fn chat_stream_dead_without_working_ends_immediately() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    hub.publish(id, Some(fence), user_row(id, fence));
    hub.publish(id, Some(fence), ended(fence, TurnOutcome::Failed));
    let out = collect(stream_of(id, fence, deltas, true)).await;
    assert!(out.contains("stopped unexpectedly"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test]
async fn chat_stream_skips_other_agents_and_empty_deltas() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let other_agent = AgentId::new();
    let _other = hub.subscribe(other_agent);
    let text_id = MessageId::new();
    hub.publish(id, Some(fence), user_row(id, fence));
    hub.publish(other_agent, Some(fence), started(text_id, LiveKind::Text));
    hub.publish(other_agent, Some(fence), delta(text_id, "other"));
    hub.publish(id, Some(fence), started(text_id, LiveKind::Text));
    hub.publish(id, Some(fence), delta(text_id, ""));
    hub.publish(other_agent, Some(fence), ended(fence, TurnOutcome::Failed));
    hub.publish(id, Some(fence), delta(text_id, "mine"));
    hub.publish(id, Some(fence), ended(fence, TurnOutcome::Completed));
    let out = collect(stream_of(id, fence, deltas, true)).await;
    assert!(out.contains(r#""delta":"mine""#), "{out}");
    assert!(!out.contains("other") && !out.contains("error"), "{out}");
    assert_eq!(out.matches("text-delta").count(), 1, "{out}");
}

#[tokio::test]
async fn chat_stream_lag_ends_with_an_error_and_finish_sequence() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    // More frames than the hub keeps for a reader that has read none.
    for _ in 0..=DELTA_CAPACITY {
        hub.publish(id, Some(fence), user_row(id, MessageId::new()));
    }
    let out = collect(stream_of(id, fence, deltas, true)).await;
    assert!(out.contains(LAGGED), "{out}");
    assert!(
        out.contains("finish-step") && out.contains(r#""type":"finish""#),
        "{out}"
    );
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn chat_stream_emits_keep_alive_comments_while_idle() {
    use futures::StreamExt;
    let id = AgentId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let mut s = Box::pin(stream_of(id, MessageId::new(), deltas, true));
    let _start = s.next().await;
    let _step = s.next().await;
    let next = s.next().await.unwrap().unwrap();
    assert_eq!(&next[..], b": keep-alive\n\n");
    drop(hub);
}

#[tokio::test(start_paused = true)]
async fn chat_stream_ends_when_the_turn_vanished_without_a_terminal_event() {
    let id = AgentId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let out = collect(stream_of(id, MessageId::new(), deltas, false)).await;
    assert!(out.contains("stopped unexpectedly"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn chat_stream_streams_queued_events_even_when_the_turn_is_no_longer_in_flight() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let mut st = ChatStream::new(id, fence, deltas, Box::new(|| false));
    // Queued but not yet consumed when the tick finds the turn finished.
    let text_id = MessageId::new();
    hub.publish(id, Some(fence), user_row(id, fence));
    hub.publish(id, Some(fence), started(text_id, LiveKind::Text));
    hub.publish(id, Some(fence), delta(text_id, "ok"));
    hub.publish(id, Some(fence), ended(fence, TurnOutcome::Completed));
    st.pending.clear();
    let out = collect(chat_stream(st)).await;
    assert!(out.contains(r#""delta":"ok""#), "{out}");
    assert!(!out.contains("stopped unexpectedly"), "{out}");
}

/// The JSON of each `data:` line of `out`, `[DONE]` as a string.
fn sse_json(out: &str) -> Vec<serde_json::Value> {
    out.split("\n\n")
        .filter_map(|event| event.strip_prefix("data: "))
        .map(|data| match data {
            "[DONE]" => serde_json::Value::String(data.into()),
            data => serde_json::from_str(data).unwrap(),
        })
        .collect()
}

/// Each event's type, `[DONE]` as itself.
fn types(events: &[serde_json::Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| event.as_str().or(event["type"].as_str()).unwrap())
        .collect()
}

/// The chat stream of agent `id`'s turn fenced by `fence`, given the
/// person's row, the turn's start, `frames` on its hub and then the turn's
/// end.
async fn streamed(id: AgentId, fence: MessageId, frames: Vec<ChatFrame>) -> String {
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    hub.publish(id, Some(fence), user_row(id, fence));
    let start = ChatFrame::TurnStarted {
        turn: fence,
        mode: TurnMode::Agent,
    };
    hub.publish(id, Some(fence), start);
    for frame in frames {
        hub.publish(id, Some(fence), frame);
    }
    hub.publish(id, Some(fence), ended(fence, TurnOutcome::Completed));
    collect(stream_of(id, fence, deltas, true)).await
}

#[tokio::test]
async fn chat_stream_sends_a_thought_then_text_each_under_its_id() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let (t, r) = (MessageId::new(), MessageId::new());
    let items = vec![
        started(t, LiveKind::Thought),
        delta(t, "Why"),
        ChatFrame::PartTokens {
            id: t,
            estimated_tokens: 240,
        },
        live_row(id, t, LiveKind::Thought),
        started(r, LiveKind::Text),
        delta(r, "Hi"),
        live_row(id, r, LiveKind::Text),
    ];
    let out = streamed(id, fence, items).await;
    let events = sse_json(&out);
    assert_eq!(
        types(&events),
        [
            "start",
            "start-step",
            "reasoning-start",
            "reasoning-delta",
            "data-thinking",
            "reasoning-end",
            "text-start",
            "text-delta",
            "text-end",
            "finish-step",
            "finish",
            "[DONE]"
        ]
    );
    assert_eq!(events[2]["id"], json!(t.to_string()));
    assert_eq!(events[3]["delta"], json!("Why"));
    assert_eq!(
        events[4],
        json!({"type": "data-thinking", "id": t.to_string(), "data": {"estimatedTokens": 240}, "transient": true})
    );
    assert_eq!(events[5]["id"], json!(t.to_string()));
    for event in &events[6..9] {
        assert_eq!(event["id"], json!(r.to_string()), "{out}");
    }
}

#[tokio::test]
async fn chat_stream_sends_a_part_as_one_data_chunk_with_its_seq_rev_and_kind() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let r = MessageId::new();
    // A new card: it ends the open text.
    let row = call_row(id, 0);
    let items = vec![
        started(r, LiveKind::Text),
        delta(r, "Hi"),
        ChatFrame::Part {
            message: Box::new(row.clone()),
        },
    ];
    let out = streamed(id, fence, items).await;
    let events = sse_json(&out);
    assert_eq!(
        types(&events)[2..6],
        ["text-start", "text-delta", "text-end", "data-part"]
    );
    assert_eq!(
        events[5],
        json!({"type": "data-part", "id": row.id.to_string(),
            "data": {"seq": 7, "rev": 0, "kind": "tool_call", "part": row.part}})
    );
}

/// A `Bash` call's row of agent `agent`, seq 7, at `rev`.
fn call_row(agent: AgentId, rev: u64) -> ChatMessage {
    let mut row = message(agent, MessageId::new());
    row.seq = 7;
    row.rev = rev;
    row.role = helmsmith_protocol::agent::Role::Tool;
    row.text = "Bash: cargo test".into();
    row.kind = Some(helmsmith_protocol::parts::PartKind::ToolCall);
    row.part = Some(json!({"toolCallId": "toolu_01", "status": "completed"}));
    row
}

#[tokio::test]
async fn a_change_written_during_a_text_or_a_thought_starts_neither_again() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let (r, t) = (MessageId::new(), MessageId::new());
    let call = call_row(id, 1);
    let change = |rev: u64| {
        let mut row = call.clone();
        row.rev = rev;
        ChatFrame::Part {
            message: Box::new(row),
        }
    };
    let items = vec![
        started(r, LiveKind::Text),
        delta(r, "a"),
        change(1),
        delta(r, "b"),
        live_row(id, r, LiveKind::Text),
        started(t, LiveKind::Thought),
        delta(t, "x"),
        change(2),
        delta(t, "y"),
        live_row(id, t, LiveKind::Thought),
    ];
    let out = streamed(id, fence, items).await;
    let events = sse_json(&out);
    let count = |kind: &str, of: MessageId| {
        events
            .iter()
            .filter(|e| e["type"] == kind && e["id"] == json!(of.to_string()))
            .count()
    };
    for (kind, of) in [
        ("text-start", r),
        ("text-end", r),
        ("reasoning-start", t),
        ("reasoning-end", t),
    ] {
        assert_eq!(count(kind, of), 1, "{kind}: {out}");
    }
    assert_eq!(
        types(&events)[2..12],
        [
            "text-start",
            "text-delta",
            "data-part",
            "text-delta",
            "text-end",
            "reasoning-start",
            "reasoning-delta",
            "data-part",
            "reasoning-delta",
            "reasoning-end"
        ]
    );
    let joined = |kind: &str| -> String {
        events
            .iter()
            .filter(|e| e["type"] == kind)
            .map(|e| e["delta"].as_str().unwrap())
            .collect()
    };
    assert_eq!(
        (joined("text-delta"), joined("reasoning-delta")),
        ("ab".to_owned(), "xy".to_owned())
    );
}

#[tokio::test(start_paused = true)]
async fn an_item_ends_on_the_stream_as_soon_as_it_is_stored() {
    use futures::StreamExt;
    let (t, r) = (MessageId::new(), MessageId::new());
    let id = AgentId::new();
    let thought = vec![
        started(t, LiveKind::Thought),
        delta(t, "x"),
        live_row(id, t, LiveKind::Thought),
    ];
    let text = vec![
        started(r, LiveKind::Text),
        delta(r, "Hi"),
        live_row(id, r, LiveKind::Text),
    ];
    let thought_end = Chunk::ReasoningEnd { id: t.to_string() };
    let text_end = Chunk::TextEnd { id: r.to_string() };
    for (items, end) in [(thought, thought_end), (text, text_end)] {
        let fence = MessageId::new();
        // The turn runs on: the hub stays open and no end comes, so nothing
        // but the stored row ends the item before the keep-alive.
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        hub.publish(id, Some(fence), user_row(id, fence));
        for item in items {
            hub.publish(id, Some(fence), item);
        }
        let mut s = Box::pin(stream_of(id, fence, deltas, true));
        let mut fifth = None;
        for _ in 0..5 {
            fifth = s.next().await;
        }
        let fifth = String::from_utf8(fifth.unwrap().unwrap().to_vec()).unwrap();
        assert_eq!(fifth, end.to_sse());
        drop(hub);
    }
}

#[tokio::test]
async fn chat_stream_ends_what_is_open_at_its_finish() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let t = MessageId::new();
    let items = vec![started(t, LiveKind::Thought), delta(t, "x")];
    let out = streamed(id, fence, items).await;
    let events = sse_json(&out);
    assert_eq!(
        types(&events),
        [
            "start",
            "start-step",
            "reasoning-start",
            "reasoning-delta",
            "reasoning-end",
            "finish-step",
            "finish",
            "[DONE]"
        ]
    );
    assert_eq!(events[4]["id"], json!(t.to_string()));
}

#[tokio::test]
async fn a_delta_over_64_kib_is_sent_in_pieces_of_one_id() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let (r, t) = (MessageId::new(), MessageId::new());
    // 150,000 bytes of a 3-byte character: a cut at 65,536 bytes would fall inside one.
    let text = "€".repeat(50_000);
    let items = vec![
        started(r, LiveKind::Text),
        delta(r, &text),
        started(t, LiveKind::Thought),
        delta(t, &text),
    ];
    let out = streamed(id, fence, items).await;
    let events = sse_json(&out);
    for (kind, of) in [("text-delta", r), ("reasoning-delta", t)] {
        let deltas: Vec<&serde_json::Value> = events.iter().filter(|e| e["type"] == kind).collect();
        let sizes: Vec<usize> = deltas
            .iter()
            .map(|d| d["delta"].as_str().unwrap().len())
            .collect();
        assert_eq!(
            sizes,
            [65_535, 65_535, 18_930],
            "{kind}: 21,845 characters, twice, then the rest"
        );
        assert!(deltas.iter().all(|d| d["id"] == json!(of.to_string())));
        let joined: String = deltas
            .iter()
            .map(|d| d["delta"].as_str().unwrap())
            .collect();
        assert!(joined == text, "{kind}: the pieces do not join to the text");
    }
}
