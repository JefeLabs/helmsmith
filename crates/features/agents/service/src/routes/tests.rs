//! The chat stream's tests: what `chat_stream` sends for a turn's events and
//! deltas, and when it ends.

use std::convert::Infallible;

use axum::body::Bytes;
use serde_json::json;
use tokio::sync::broadcast;

use super::agents::{chat_stream, ChatStream, LAGGED};
use crate::ui_stream::Chunk;
use helmsmith_kernel::events::{DeltaHub, DeltaItem, DeltaRx};
use helmsmith_protocol::agent::{Agent, AgentState, ChatMessage};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, MessageId, RepoId};

fn updated(agent: AgentId, state: AgentState) -> Event {
    let a = Agent {
        id: agent,
        name: "Mercury".into(),
        color: helmsmith_protocol::palette::AgentColor {
            l: 0.5,
            c: 0.25,
            h: 180.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/tmp/wt".into(),
        branch: Some("agent/x".into()),
        harness_session_id: None,
        state,
        created_at: chrono::Utc::now(),
        closed_at: None,
        intent_id: None,
        program: helmsmith_protocol::agent::AgentProgram::ClaudeCode,
        isolation: helmsmith_protocol::agent::Isolation::Worktree,
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
    };
    Event {
        seq: 1,
        at: chrono::Utc::now(),
        kind: EventKind::AgentUpdated(a),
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
    }
}

fn appended(agent: AgentId, id: MessageId) -> Event {
    Event {
        seq: 1,
        at: chrono::Utc::now(),
        kind: EventKind::MessageAppended(message(agent, id)),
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
    rx: broadcast::Receiver<Event>,
    deltas: DeltaRx,
    in_flight: bool,
) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
    chat_stream(ChatStream::new(
        id,
        fence,
        rx,
        deltas,
        Box::new(move || in_flight),
    ))
}

/// The text `text` of the reply `id`, as the hub carries it.
fn text_item(id: MessageId, text: &str) -> DeltaItem {
    DeltaItem::Text {
        id,
        text: text.into(),
    }
}

#[tokio::test]
async fn chat_stream_fences_on_its_own_message() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let prev = MessageId::new();
    let text_id = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    // The previous turn's tail, published before our message was appended.
    hub.publish(id, prev, text_item(text_id, "stale"));
    tx.send(updated(id, AgentState::Working)).unwrap();
    tx.send(updated(id, AgentState::Done)).unwrap();
    // Another message of this agent is not the fence.
    tx.send(appended(id, MessageId::new())).unwrap();
    hub.publish(id, MessageId::new(), text_item(text_id, "stale2"));
    tx.send(appended(id, fence)).unwrap();
    hub.publish(id, fence, text_item(text_id, "own"));
    tx.send(updated(id, AgentState::Done)).unwrap();
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains(r#""delta":"own""#), "{out}");
    assert!(!out.contains("stale"), "{out}");
    assert!(!out.contains("error"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test]
async fn chat_stream_dead_without_working_ends_immediately() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    tx.send(appended(id, fence)).unwrap();
    tx.send(updated(id, AgentState::Dead)).unwrap();
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains("stopped unexpectedly"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test]
async fn chat_stream_skips_other_agents_and_empty_deltas() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let text_id = MessageId::new();
    tx.send(appended(id, fence)).unwrap();
    hub.publish(AgentId::new(), fence, text_item(text_id, "other"));
    hub.publish(id, fence, text_item(text_id, ""));
    tx.send(updated(AgentId::new(), AgentState::Dead)).unwrap();
    hub.publish(id, fence, text_item(text_id, "mine"));
    tx.send(updated(id, AgentState::Done)).unwrap();
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains(r#""delta":"mine""#), "{out}");
    assert!(!out.contains("other") && !out.contains("error"), "{out}");
    assert_eq!(out.matches("text-delta").count(), 1, "{out}");
}

#[tokio::test]
async fn chat_stream_lag_ends_with_an_error_and_finish_sequence() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(2);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    for i in 0..6 {
        tx.send(appended(id, MessageId::new())).unwrap();
        let _ = i;
    }
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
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
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let mut s = Box::pin(stream_of(id, MessageId::new(), rx, deltas, true));
    let _start = s.next().await;
    let _step = s.next().await;
    let next = s.next().await.unwrap().unwrap();
    assert_eq!(&next[..], b": keep-alive\n\n");
    drop(tx);
}

#[tokio::test(start_paused = true)]
async fn chat_stream_ends_when_the_turn_vanished_without_a_terminal_event() {
    let id = AgentId::new();
    let (_tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let out = collect(stream_of(id, MessageId::new(), rx, deltas, false)).await;
    assert!(out.contains("stopped unexpectedly"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn chat_stream_streams_queued_events_even_when_the_turn_is_no_longer_in_flight() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let mut st = ChatStream::new(id, fence, rx, deltas, Box::new(|| false));
    // Queued but not yet consumed when the tick finds the turn finished.
    tx.send(appended(id, fence)).unwrap();
    hub.publish(id, fence, text_item(MessageId::new(), "ok"));
    tx.send(updated(id, AgentState::Done)).unwrap();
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

/// The chat stream of agent `id`'s turn fenced by `fence`, given `items` on
/// its hub and then the turn's end.
async fn streamed(id: AgentId, fence: MessageId, items: Vec<DeltaItem>) -> String {
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    tx.send(appended(id, fence)).unwrap();
    for item in items {
        hub.publish(id, fence, item);
    }
    tx.send(updated(id, AgentState::Done)).unwrap();
    collect(stream_of(id, fence, rx, deltas, true)).await
}

#[tokio::test]
async fn chat_stream_sends_a_thought_then_text_each_under_its_id() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let (t, r) = (MessageId::new(), MessageId::new());
    let items = vec![
        DeltaItem::ThoughtStarted { id: t },
        DeltaItem::Thought {
            id: t,
            text: "Why".into(),
        },
        DeltaItem::ThoughtTokens {
            id: t,
            estimated: 240,
        },
        DeltaItem::Ended { id: t },
        text_item(r, "Hi"),
        DeltaItem::Ended { id: r },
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
    let items = vec![text_item(r, "Hi"), DeltaItem::Part(Box::new(row.clone()))];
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
        DeltaItem::Part(Box::new(row))
    };
    let items = vec![
        text_item(r, "a"),
        change(1),
        text_item(r, "b"),
        DeltaItem::Ended { id: r },
        DeltaItem::ThoughtStarted { id: t },
        DeltaItem::Thought {
            id: t,
            text: "x".into(),
        },
        change(2),
        DeltaItem::Thought {
            id: t,
            text: "y".into(),
        },
        DeltaItem::Ended { id: t },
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
    let thought = vec![
        DeltaItem::ThoughtStarted { id: t },
        DeltaItem::Thought {
            id: t,
            text: "x".into(),
        },
        DeltaItem::Ended { id: t },
    ];
    let text = vec![text_item(r, "Hi"), DeltaItem::Ended { id: r }];
    let thought_end = Chunk::ReasoningEnd { id: t.to_string() };
    let text_end = Chunk::TextEnd { id: r.to_string() };
    for (items, end) in [(thought, thought_end), (text, text_end)] {
        let (id, fence) = (AgentId::new(), MessageId::new());
        // The turn runs on: the bus stays open and no end state comes, so
        // nothing but `Ended` ends the item before the keep-alive.
        let (tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        tx.send(appended(id, fence)).unwrap();
        for item in items {
            hub.publish(id, fence, item);
        }
        let mut s = Box::pin(stream_of(id, fence, rx, deltas, true));
        let mut fifth = None;
        for _ in 0..5 {
            fifth = s.next().await;
        }
        let fifth = String::from_utf8(fifth.unwrap().unwrap().to_vec()).unwrap();
        assert_eq!(fifth, end.to_sse());
        drop(tx);
    }
}

#[tokio::test]
async fn chat_stream_ends_what_is_open_at_its_finish() {
    let (id, fence) = (AgentId::new(), MessageId::new());
    let t = MessageId::new();
    let items = vec![
        DeltaItem::ThoughtStarted { id: t },
        DeltaItem::Thought {
            id: t,
            text: "x".into(),
        },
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
        text_item(r, &text),
        DeltaItem::Thought {
            id: t,
            text: text.clone(),
        },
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
