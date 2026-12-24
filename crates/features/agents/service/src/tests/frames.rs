//! One writer orders a turn's frames on the hub: every row, a live text's
//! and a thought's deltas before their row, and the turn's start and end, in
//! the order they happened.

use helmsmith_kernel::events::DeltaRx;
use helmsmith_protocol::chat::{ChatFrame, TurnOutcome, TURN_FAILED};
use helmsmith_protocol::parts::{NoticeSeverity, Part, PartKind, ToolStatus};

use super::*;
use crate::fixtures::parts::*;
use crate::fixtures::quiet_window::until_released;
use crate::rows::agents::refuse_agent_updates;
use crate::rows::messages::NewMessage;

/// Every frame on `drx` now, with its turn.
fn drained(drx: &mut DeltaRx) -> Vec<(Option<MessageId>, ChatFrame)> {
    std::iter::from_fn(|| drx.try_recv().ok())
        .map(|delta| (delta.turn, delta.frame))
        .collect()
}

/// `agent` sent `text`; the frames on its hub once its turn is over and its
/// slot free, with their turns, and the person's message.
async fn turn_on_the_hub(
    fx: &Fx,
    agent: AgentId,
    text: &str,
) -> (ChatMessage, Vec<(Option<MessageId>, ChatFrame)>) {
    let mut drx = fx.deltas(agent);
    let mut rx = fx.live();
    let sent = fx.svc.send_message(agent, text.into()).await;
    let Ok(sent) = sent else {
        panic!("the message was refused");
    };
    until_turn_ends(&mut rx, agent).await;
    until_released(&fx.svc, agent).await;
    (sent, drained(&mut drx))
}

/// Where the first frame `is` holds is in `frames`.
fn at(frames: &[(Option<MessageId>, ChatFrame)], is: impl Fn(&ChatFrame) -> bool) -> Option<usize> {
    frames.iter().position(|(_, frame)| is(frame))
}

fn is_row(id: MessageId) -> impl Fn(&ChatFrame) -> bool {
    move |frame| matches!(frame, ChatFrame::Part { message } if message.id == id)
}

fn is_started(id: MessageId) -> impl Fn(&ChatFrame) -> bool {
    move |frame| matches!(frame, ChatFrame::PartStarted { id: of, .. } if *of == id)
}

/// Where each delta of `id` is in `frames`.
fn deltas_of(frames: &[(Option<MessageId>, ChatFrame)], id: MessageId) -> Vec<usize> {
    frames
        .iter()
        .enumerate()
        .filter(|(_, (_, frame))| matches!(frame, ChatFrame::PartDelta { id: of, .. } if *of == id))
        .map(|(n, _)| n)
        .collect()
}

/// The rows `frames` carry, in order, first seen.
fn rows_in(frames: &[(Option<MessageId>, ChatFrame)]) -> Vec<ChatMessage> {
    let mut seen = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for (_, frame) in frames {
        if let ChatFrame::Part { message } = frame {
            if ids.insert(message.id) {
                seen.push((**message).clone());
            }
        }
    }
    seen
}

#[tokio::test]
async fn a_text_s_last_delta_comes_before_its_row() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("Let me "),
        text("look."),
        call("toolu_1", ToolStatus::Completed),
        HarnessEvent::ToolUse {
            name: "Read".into(),
            summary: "a.rs".into(),
        },
        text("Done."),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let (sent, frames) = turn_on_the_hub(&fx, agent.id, "hi").await;
    assert!(frames.iter().all(|(turn, _)| *turn == Some(sent.id)));
    let rows = rows(&fx, agent.id).await;
    let texts: Vec<MessageId> = rows
        .iter()
        .filter(|m| m.role == Role::Assistant && m.kind == Some(PartKind::Text))
        .map(|m| m.id)
        .collect();
    assert_eq!(texts.len(), 2, "two texts were stored");
    for id in &texts {
        let started = at(&frames, is_started(*id)).expect("started");
        let row = at(&frames, is_row(*id)).expect("its row");
        let deltas = deltas_of(&frames, *id);
        assert!(!deltas.is_empty());
        assert!(
            deltas.iter().all(|n| started < *n && *n < row),
            "{deltas:?}"
        );
    }
    let first_row = at(&frames, is_row(texts[0])).expect("the first text's row");
    let second_started = at(&frames, is_started(texts[1])).expect("the second text started");
    assert!(first_row < second_started);
    // The bare tool line, a row with no kind, is on the turn's stream too.
    let bare = rows
        .iter()
        .find(|m| m.kind.is_none())
        .expect("a bare tool line");
    assert!(at(&frames, is_row(bare.id)).is_some());
}

#[tokio::test]
async fn a_cut_thought_s_tail_comes_before_its_row() {
    // Two pieces of 40,002 bytes of a 3-byte character: the second crosses
    // the 64 KiB a stored thought keeps.
    let piece = "€".repeat(13_334);
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text(&piece),
        thought_text(&piece),
        thought_end(Some(2_000)),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let (_, frames) = turn_on_the_hub(&fx, agent.id, "hi").await;
    let rows = rows(&fx, agent.id).await;
    let thought = rows
        .iter()
        .find(|m| m.kind == Some(PartKind::Thought))
        .expect("a thought row");
    let row = at(&frames, is_row(thought.id)).expect("its row");
    let deltas = deltas_of(&frames, thought.id);
    assert!(
        deltas.iter().all(|n| *n < row),
        "{deltas:?} and the row at {row}"
    );
    let streamed: String = deltas
        .iter()
        .map(|n| match &frames[*n].1 {
            ChatFrame::PartDelta { text, .. } => text.as_str(),
            _ => "",
        })
        .collect();
    // The hub's row is folded: the stored text is read whole.
    let whole = fx.store.get_message(agent.id, thought.seq).await.unwrap();
    let part = whole.and_then(|m| m.part).unwrap_or_default();
    let stored = part["text"].as_str().unwrap_or_default();
    assert!(stored.ends_with(" cut …]"), "the stored thought is not cut");
    assert!(
        streamed == stored,
        "the deltas do not join to the stored thought"
    );
}

#[tokio::test]
async fn every_row_of_the_turn_is_on_the_hub_in_seq_order() {
    let mut script = a_turn_of_every_part();
    let last = script.pop().expect("the turn's end");
    script.push(HarnessEvent::ToolUse {
        name: "Read".into(),
        summary: "a.rs".into(),
    });
    script.push(last);
    let fx = fixture(vec![script]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let (_, frames) = turn_on_the_hub(&fx, agent.id, "hi").await;
    let on_the_hub = rows_in(&frames);
    let seqs: Vec<u64> = on_the_hub.iter().map(|m| m.seq).collect();
    let mut sorted = seqs.clone();
    sorted.sort_unstable();
    assert_eq!(seqs, sorted, "each row comes first in seq order");
    let stored = rows(&fx, agent.id).await;
    let ids = |rows: &[ChatMessage]| rows.iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(
        ids(&on_the_hub),
        ids(&stored),
        "every stored row is on the hub"
    );
    let kinds: std::collections::HashSet<Option<PartKind>> =
        stored.iter().map(|m| m.kind).collect();
    for kind in [
        Some(PartKind::Text),
        Some(PartKind::Thought),
        Some(PartKind::ToolCall),
        Some(PartKind::Todo),
        Some(PartKind::Plan),
        Some(PartKind::Artifact),
        None,
    ] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
    assert_eq!(stored[0].role, Role::User, "the person's row is first");
}

#[tokio::test]
async fn the_end_comes_last_and_before_the_next_turn() {
    let fx = fixture(vec![
        vec![started("s1"), text("One."), completed("s1", None)],
        vec![started("s1"), text("Two."), completed("s1", None)],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut drx = fx.deltas(agent.id);
    let mut rx = fx.live();
    let first = fx.svc.send_message(agent.id, "one".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    until_released(&fx.svc, agent.id).await;
    let second = fx.svc.send_message(agent.id, "two".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    until_released(&fx.svc, agent.id).await;
    let frames = drained(&mut drx);
    let of = |turn: MessageId| -> Vec<usize> {
        frames
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| *t == Some(turn))
            .map(|(n, _)| n)
            .collect()
    };
    for turn in [first.id, second.id] {
        let positions = of(turn);
        let last = *positions.last().expect("frames of the turn");
        assert!(
            matches!(&frames[last].1, ChatFrame::TurnEnded { turn: t, outcome: TurnOutcome::Completed, .. } if *t == turn),
            "the turn's last frame is its end"
        );
        let user_row = at(&frames, is_row(turn)).expect("the person's row");
        let start = at(
            &frames,
            |f| matches!(f, ChatFrame::TurnStarted { turn: t, .. } if *t == turn),
        )
        .expect("the turn's start");
        assert_eq!(positions[0], user_row, "the person's row comes first");
        assert!(user_row < start);
    }
    let first_end = *of(first.id).last().unwrap();
    assert!(of(second.id).iter().all(|n| *n > first_end));
}

#[tokio::test]
async fn close_open_rows_publishes_each_row_under_one_lock() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut planted = Vec::new();
    for id in ["toolu_1", "toolu_2"] {
        let row = MessageId::new();
        let part = Part::ToolCall(bash(id, ToolStatus::Pending))
            .to_value()
            .unwrap();
        let new = NewMessage {
            id: row,
            role: Role::Tool,
            text: "Bash: cargo test".into(),
            kind: PartKind::ToolCall,
            part: Some(part.to_string()),
            open: true,
            from_cli: false,
        };
        fx.store.insert_message(agent.id, new).await.unwrap();
        planted.push(row);
    }
    let mut drx = fx.deltas(agent.id);
    let fence = MessageId::new();
    let other = MessageId::new();
    let done = tokio::time::timeout(Duration::from_secs(5), async {
        let closing = fx.svc.close_open_rows(agent.id, fence);
        let writing = fx.svc.append_notice(
            agent.id,
            Some(other),
            "Meanwhile.",
            NoticeSeverity::Info,
            "sandbox",
        );
        tokio::join!(closing, writing)
    })
    .await;
    let Ok((closed, written)) = done else {
        panic!("the close and the write did not both end within 5 s");
    };
    assert!(matches!(closed, Ok(2)), "{closed:?}");
    let notice = written.unwrap();
    let order: Vec<MessageId> = drained(&mut drx)
        .into_iter()
        .filter_map(|(_, frame)| match frame {
            ChatFrame::Part { message } => Some(message.id),
            _ => None,
        })
        .collect();
    let closed_at: Vec<usize> = planted
        .iter()
        .map(|id| {
            order
                .iter()
                .position(|o| o == id)
                .expect("closed row on the hub")
        })
        .collect();
    assert_eq!(
        closed_at[1],
        closed_at[0] + 1,
        "the two closed rows come together, in order: {order:?}"
    );
    // The close took the lock first and held it across its writes: the
    // notice, written meanwhile, waited until both rows were out.
    let notice_at = order
        .iter()
        .position(|o| *o == notice.id)
        .expect("the notice");
    assert!(
        notice_at > closed_at[1],
        "the notice came before the close ended: {order:?}"
    );
}

#[tokio::test]
async fn the_outcomes_follow_the_turn_s_end() {
    let fx = fixture(vec![
        vec![started("s1"), text("Fine."), completed("s1", None)],
        vec![
            started("s1"),
            HarnessEvent::Failed {
                message: "it broke".into(),
            },
        ],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let ends = |frames: &[(Option<MessageId>, ChatFrame)]| -> Vec<(TurnOutcome, Option<String>)> {
        frames
            .iter()
            .filter_map(|(_, frame)| match frame {
                ChatFrame::TurnEnded { outcome, error, .. } => {
                    Some((*outcome, error.as_ref().map(|e| e.code.clone())))
                }
                _ => None,
            })
            .collect()
    };
    let (_, done) = turn_on_the_hub(&fx, agent.id, "one").await;
    assert_eq!(ends(&done), [(TurnOutcome::Completed, None)]);
    let (_, failed) = turn_on_the_hub(&fx, agent.id, "two").await;
    assert_eq!(
        ends(&failed),
        [(TurnOutcome::Failed, Some(TURN_FAILED.to_owned()))]
    );
    // The failure line is a row of the turn, before its end.
    let rows = rows(&fx, agent.id).await;
    let line = rows.last().expect("the failure line");
    assert!(line.text.starts_with(FAILURE_PREFIX));
    let line_at = at(&failed, is_row(line.id)).expect("the failure line on the hub");
    assert!(line_at < failed.len() - 1);

    // A turn the flow stops ends `stopped`.
    fx.harness.pending_turn();
    let mut drx = fx.deltas(agent.id);
    let mut rx = fx.live();
    fx.svc.send_message(agent.id, "three".into()).await.unwrap();
    tokio::time::timeout(TURN_TIMEOUT, async {
        while fx.harness.pending_turns() != 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the turn began");
    assert!(fx.svc.stop_turn(agent.id).await.unwrap());
    until_turn_ends(&mut rx, agent.id).await;
    until_released(&fx.svc, agent.id).await;
    assert_eq!(ends(&drained(&mut drx)), [(TurnOutcome::Stopped, None)]);
}

#[tokio::test]
async fn a_turn_whose_end_cannot_be_stored_still_ends_its_stream() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("Fine."),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut drx = fx.deltas(agent.id);
    // The turn's own state changes are refused: its end state is never stored.
    refuse_agent_updates(&fx.store, true).await;
    let sent = fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
    until_released(&fx.svc, agent.id).await;
    refuse_agent_updates(&fx.store, false).await;
    let frames = drained(&mut drx);
    let last = frames.last().map(|(_, frame)| frame.clone());
    assert!(
        matches!(
            last,
            Some(ChatFrame::TurnEnded {
                turn,
                outcome: TurnOutcome::Failed,
                error: Some(_),
            }) if turn == sent.id
        ),
        "{last:?}"
    );
}

#[tokio::test]
async fn a_notice_outside_a_turn_has_no_turn() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut drx = fx.deltas(agent.id);
    // As closing a merged flow agent writes its line: after the agent is
    // let go, outside any turn.
    let row = fx
        .svc
        .append_notice(agent.id, None, "Merged.", NoticeSeverity::Info, "flow")
        .await
        .unwrap();
    let frames = drained(&mut drx);
    let [(turn, ChatFrame::Part { message })] = frames.as_slice() else {
        panic!("{} frames, not one row", frames.len());
    };
    assert_eq!((*turn, message.id), (None, row.id));
}
