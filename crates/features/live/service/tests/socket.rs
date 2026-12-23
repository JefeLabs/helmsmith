//! The live socket over an in-memory transport, on a paused clock, with the
//! daemon's own timings.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{close_code, Message};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_live_service::socket::{serve, Timing, MESSAGE_BUDGET, RESET_BUDGET_BYTES};
use helmsmith_live_service::testing::{
    entries_decl, memory_transport, memory_transport_with, points_decl, rows_decl, FakeSource,
    MemoryPeer,
};
use helmsmith_live_service::{Entry, FeedState, FeedUpdate, LiveService, Point, Registry, Source};
use helmsmith_protocol::live::{
    LiveClientFrame, LiveCode, LiveData, LiveField, LiveFieldType, LiveServerFrame, LiveState,
    LiveSubscription, LiveWindow, OrderKey, SourceDecl, CLOSE_POLICY, MAX_RESET_BYTES,
};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::Instant;

/// A rows source of twelve text fields, ordered by the first.
fn wide_decl() -> SourceDecl {
    let mut decl = rows_decl("own:wide");
    decl.fields = (0..12)
        .map(|i| LiveField {
            key: format!("f{i:02}"),
            label: format!("F{i}"),
            kind: LiveFieldType::Text,
            unit: None,
            values: Vec::new(),
            sortable: true,
        })
        .collect();
    decl.order = vec![OrderKey {
        field: "f00".into(),
        descending: false,
    }];
    decl
}

struct Fixture {
    tasks: TaskScope,
    live: LiveService,
    agents: UnboundedSender<FeedUpdate>,
    activity: UnboundedSender<FeedUpdate>,
    points: Arc<FakeSource>,
}

fn fixture() -> Fixture {
    let tasks = TaskScope::new();
    let first_rows = FeedState::Rows(
        [("a1", "Mercury"), ("a2", "Venus")]
            .into_iter()
            .map(|(k, n)| (k.to_string(), vec![json!(k), json!(n), json!("idle")]))
            .collect(),
    );
    let (agents_source, agents) = FakeSource::new(rows_decl("own:agent"), first_rows);
    let (activity_source, activity) =
        FakeSource::new(entries_decl("own:activity"), FeedState::entries());
    let (points, _) = FakeSource::new(points_decl("own:runtime", 2), FeedState::points());
    let cell = "€".repeat(256);
    let wide_rows = FeedState::Rows(
        (0..200)
            .map(|i| {
                let key = format!("k{i:03}");
                let mut row = vec![json!(key), json!(format!("{i:03}"))];
                row.extend((1..12).map(|_| json!(cell)));
                (key, row)
            })
            .collect(),
    );
    let (wide, _) = FakeSource::new(wide_decl(), wide_rows);
    let sources: Vec<Arc<dyn Source>> = vec![agents_source, activity_source, points.clone(), wide];
    let live = LiveService::new(Registry::new(sources), tasks.clone());
    Fixture {
        tasks,
        live,
        agents,
        activity,
        points,
    }
}

fn start(
    live: &LiveService,
    peer: (helmsmith_live_service::testing::MemoryServerEnd, MemoryPeer),
) -> MemoryPeer {
    let (server, peer) = peer;
    let slot = live.take_socket_slot().unwrap_or_else(|| panic!("none"));
    tokio::spawn(serve(server, live.clone(), slot, Timing::DAEMON));
    peer
}

fn sub(n: u32, source: &str, fields: &[&str], window: LiveWindow) -> LiveSubscription {
    LiveSubscription {
        sub: n,
        source: source.into(),
        fields: fields.iter().map(|f| (*f).to_string()).collect(),
        sort: None,
        filter: None,
        window,
    }
}

fn agents(n: u32) -> LiveSubscription {
    sub(n, "own:agent", &["name", "state"], LiveWindow::Rows(50))
}

async fn send(peer: &MemoryPeer, frame: &LiveClientFrame) {
    let text = serde_json::to_string(frame).unwrap_or_else(|e| panic!("{e}"));
    peer.to_server
        .send(Message::Text(text.into()))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

/// The next message from the server; `None` once it has gone.
async fn next_message(peer: &mut MemoryPeer) -> Option<Message> {
    peer.from_server.recv().await
}

/// The next live frame, past pings; panics on a close or the end.
async fn next_frame(peer: &mut MemoryPeer) -> LiveServerFrame {
    loop {
        match next_message(peer).await {
            Some(Message::Text(text)) => {
                return serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"))
            }
            Some(Message::Ping(_) | Message::Pong(_)) => {}
            other => panic!("not a live frame: {other:?}"),
        }
    }
}

/// The close code the server ends with, past any other frame.
async fn close_code_of(peer: &mut MemoryPeer) -> Option<u16> {
    loop {
        match next_message(peer).await {
            Some(Message::Close(frame)) => return frame.map(|f| f.code),
            Some(_) => {}
            None => return None,
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_subscribe_is_answered_with_a_reset_then_batches() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(1)],
        },
    )
    .await;
    let LiveServerFrame::Reset(reset) = next_frame(&mut peer).await else {
        panic!("no reset");
    };
    assert_eq!(reset.sub, 1);
    assert_eq!(reset.order, Some(vec!["a1".to_string(), "a2".to_string()]));
    f.agents
        .send(FeedUpdate::Upsert(vec![vec![
            json!("a3"),
            json!("Earth"),
            json!("working"),
        ]]))
        .unwrap();
    let LiveServerFrame::Batch(batch) = next_frame(&mut peer).await else {
        panic!("no batch");
    };
    assert_eq!(batch.sub, 1);
    assert_eq!(
        batch.rows,
        vec![vec![json!("a3"), json!("Earth"), json!("working")]]
    );
    assert_eq!(
        batch.order,
        Some(vec!["a3".to_string(), "a1".to_string(), "a2".to_string()])
    );
    assert_eq!(f.live.counts(), (1, 1));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_refused_entry_names_its_code_and_the_others_go_on() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    let mut filtered = agents(2);
    filtered.filter = Some(json!({"name": "Mercury"}));
    let mut unknown = agents(3);
    unknown.source = "own:nothing".into();
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(1), filtered, unknown],
        },
    )
    .await;
    let mut refused = Vec::new();
    let mut reset = None;
    while refused.len() < 2 || reset.is_none() {
        match next_frame(&mut peer).await {
            LiveServerFrame::State {
                sub,
                state: LiveState::Refused,
                code,
            } => refused.push((sub, code)),
            LiveServerFrame::Reset(r) => reset = Some(r.sub),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(
        refused,
        vec![
            (2, Some(LiveCode::BadFilter)),
            (3, Some(LiveCode::UnknownSource))
        ]
    );
    assert_eq!(reset, Some(1));
    assert_eq!(f.live.counts(), (1, 1));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_sub_number_must_rise() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(5)],
        },
    )
    .await;
    assert!(matches!(next_frame(&mut peer).await, LiveServerFrame::Reset(r) if r.sub == 5));
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(3), agents(6)],
        },
    )
    .await;
    let mut got = Vec::new();
    while got.len() < 2 {
        match next_frame(&mut peer).await {
            LiveServerFrame::State { sub, code, .. } => got.push(format!("{sub} {code:?}")),
            LiveServerFrame::Reset(r) => got.push(format!("{} reset", r.sub)),
            LiveServerFrame::Batch(_) => {}
        }
    }
    assert_eq!(
        got,
        vec!["3 Some(DuplicateSub)".to_string(), "6 reset".to_string()]
    );
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn an_unsubscribe_cancels_a_reset_not_yet_written() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(1)],
        },
    )
    .await;
    send(&peer, &LiveClientFrame::Unsubscribe { subs: vec![1] }).await;
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(2)],
        },
    )
    .await;
    let LiveServerFrame::Reset(reset) = next_frame(&mut peer).await else {
        panic!("no reset");
    };
    assert_eq!(reset.sub, 2);
    tokio::time::sleep(Duration::from_secs(1)).await;
    while let Ok(message) = peer.from_server.try_recv() {
        if let Message::Text(text) = message {
            let frame: LiveServerFrame = serde_json::from_str(&text).unwrap();
            assert!(!matches!(frame, LiveServerFrame::Reset(r) if r.sub == 1));
        }
    }
    assert_eq!(f.live.counts(), (1, 1));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn resets_are_written_within_their_budget() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    let fields: Vec<String> = (0..12).map(|i| format!("f{i:02}")).collect();
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    let subs = (1..=6)
        .map(|n| sub(n, "own:wide", &fields, LiveWindow::Rows(200)))
        .collect();
    let began = Instant::now();
    send(&peer, &LiveClientFrame::Subscribe { subs }).await;
    let mut resets: Vec<(Duration, usize, u32)> = Vec::new();
    let mut staled: Vec<u32> = Vec::new();
    while resets.len() < 6 {
        let Some(Message::Text(text)) = next_message(&mut peer).await else {
            continue;
        };
        match serde_json::from_str(&text).unwrap() {
            LiveServerFrame::Reset(reset) => {
                assert!(reset.cut);
                assert!(text.len() <= MAX_RESET_BYTES);
                assert!(text.len() > MAX_RESET_BYTES - 16 * 1024, "{}", text.len());
                resets.push((began.elapsed(), text.len(), reset.sub));
            }
            LiveServerFrame::State {
                sub,
                state: LiveState::Stale,
                code: Some(LiveCode::ResetBudget),
            } => {
                // Only the head waits stale: no other is waiting stale now,
                // and none is told twice.
                assert!(
                    staled.iter().all(|s| resets.iter().any(|r| r.2 == *s)),
                    "{sub} told while another waits: {staled:?}"
                );
                assert!(!staled.contains(&sub));
                staled.push(sub);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(
        resets.last().unwrap().0 <= Duration::from_secs(20),
        "{resets:?}"
    );
    assert!(!staled.is_empty());
    let span = Timing::DAEMON.reset_span;
    for (at, _, _) in &resets {
        let within: usize = resets
            .iter()
            .filter(|(t, _, _)| *t >= *at && *t < *at + span)
            .map(|(_, bytes, _)| *bytes)
            .sum();
        assert!(within <= RESET_BUDGET_BYTES, "{within} bytes from {at:?}");
    }
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_of_sixty_four_subscriptions_passes_the_message_budget() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport_with(1024));
    let entries = |from: u32| -> Vec<LiveSubscription> {
        (from..from + 64)
            .map(|n| {
                sub(
                    n,
                    "own:activity",
                    &["kind", "text"],
                    LiveWindow::Entries(100),
                )
            })
            .collect()
    };
    let mut next = 1;
    let mut frames = 0;
    let subscribe = |subs: Vec<LiveSubscription>| {
        let (a, b) = subs.split_at(32);
        vec![
            LiveClientFrame::Subscribe { subs: a.to_vec() },
            LiveClientFrame::Subscribe { subs: b.to_vec() },
        ]
    };
    for frame in subscribe(entries(next)) {
        send(&peer, &frame).await;
        frames += 1;
    }
    for _ in 0..15 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let held: Vec<u32> = (next..next + 64).collect();
        send(&peer, &LiveClientFrame::Unsubscribe { subs: held }).await;
        frames += 1;
        next += 64;
        for frame in subscribe(entries(next)) {
            send(&peer, &frame).await;
            frames += 1;
        }
    }
    assert_eq!(frames, 47);
    assert!(frames < MESSAGE_BUDGET);
    tokio::time::sleep(Duration::from_millis(200)).await;
    // Still open: an entry comes to the newest subscriptions.
    f.activity
        .send(FeedUpdate::Entries(vec![Entry {
            t: 1,
            values: vec![json!("agent"), json!("Mercury"), json!("Mercury started")],
        }]))
        .unwrap();
    let mut batched = false;
    for _ in 0..400 {
        match next_message(&mut peer).await {
            Some(Message::Text(text)) => {
                if let LiveServerFrame::Batch(b) = serde_json::from_str(&text).unwrap() {
                    assert!(b.sub >= next);
                    batched = true;
                    break;
                }
            }
            Some(Message::Close(frame)) => panic!("closed: {frame:?}"),
            Some(_) => {}
            None => panic!("the socket ended"),
        }
    }
    assert!(batched);
    assert_eq!(f.live.counts(), (1, 64));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_loop_of_messages_is_closed_with_1008() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport_with(1024));
    for _ in 0..=MESSAGE_BUDGET {
        peer.to_server
            .send(Message::Ping(Default::default()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(close_code_of(&mut peer).await, Some(CLOSE_POLICY));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_binary_frame_is_closed_with_1008() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    peer.to_server
        .send(Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    assert_eq!(close_code_of(&mut peer).await, Some(CLOSE_POLICY));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_or_too_long_message_is_closed() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    peer.to_server
        .send(Message::Text("{\"type\":\"what\"}".into()))
        .await
        .unwrap();
    assert_eq!(close_code_of(&mut peer).await, Some(CLOSE_POLICY));
    let mut peer = start(&f.live, memory_transport());
    let long = LiveClientFrame::Unsubscribe {
        subs: (1..=65).collect(),
    };
    send(&peer, &long).await;
    assert_eq!(close_code_of(&mut peer).await, Some(CLOSE_POLICY));
    let mut peer = start(&f.live, memory_transport());
    let text = format!(
        "{{\"type\":\"unsubscribe\",\"subs\":[]{}}}",
        " ".repeat(17_000)
    );
    peer.to_server
        .send(Message::Text(text.into()))
        .await
        .unwrap();
    assert_eq!(close_code_of(&mut peer).await, Some(close_code::SIZE));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_is_let_go_after_forty_five_seconds() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    let began = Instant::now();
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(1)],
        },
    )
    .await;
    let mut pings = 0;
    while let Some(message) = next_message(&mut peer).await {
        if matches!(message, Message::Ping(_)) {
            pings += 1;
        }
    }
    let gone = began.elapsed();
    assert!(
        gone >= Duration::from_secs(45) && gone < Duration::from_secs(46),
        "{gone:?}"
    );
    assert_eq!(pings, 2);
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.live.counts(), (0, 0));
    f.tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn the_daemon_stopping_ends_every_subscription() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport());
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![agents(1), agents(2)],
        },
    )
    .await;
    for _ in 0..2 {
        assert!(matches!(
            next_frame(&mut peer).await,
            LiveServerFrame::Reset(_)
        ));
    }
    f.tasks.cancel();
    let mut ended = Vec::new();
    loop {
        match next_message(&mut peer).await {
            Some(Message::Text(text)) => {
                if let LiveServerFrame::State { sub, state, code } =
                    serde_json::from_str(&text).unwrap()
                {
                    assert_eq!(
                        (state, code),
                        (LiveState::Ended, Some(LiveCode::DaemonStopping))
                    );
                    ended.push(sub);
                }
            }
            Some(Message::Close(frame)) => {
                assert_eq!(frame.map(|f| f.code), Some(close_code::NORMAL));
                break;
            }
            Some(_) => {}
            None => panic!("ended with no close"),
        }
    }
    ended.sort_unstable();
    assert_eq!(ended, vec![1, 2]);
}

#[tokio::test(start_paused = true)]
async fn a_fast_source_and_a_steady_slow_reader_get_one_reset_only() {
    let f = fixture();
    let mut peer = start(&f.live, memory_transport_with(2));
    let window = LiveWindow::Seconds(600);
    send(
        &peer,
        &LiveClientFrame::Subscribe {
            subs: vec![sub(1, "own:runtime", &["s0", "s1"], window)],
        },
    )
    .await;
    let LiveServerFrame::Reset(_) = next_frame(&mut peer).await else {
        panic!("no reset");
    };
    let out = loop {
        if let Some(out) = f.points.sender() {
            break out;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    };
    let began = Instant::now();
    let sending = tokio::spawn(async move {
        let mut t = 1_700_000_000_000_i64;
        while began.elapsed() < Duration::from_secs(30) {
            for i in 0..1000 {
                t += 1;
                out.send(FeedUpdate::Point(Point {
                    t,
                    values: vec![Some(f64::from(i)), Some(1.0 / f64::from(i + 1))],
                }));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let mut resets = 1;
    let mut batches = 0;
    let mut largest = 0;
    while began.elapsed() < Duration::from_secs(30) {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut read = 0;
        while read < 64 * 1024 {
            let Ok(message) = peer.from_server.try_recv() else {
                break;
            };
            if let Message::Text(text) = message {
                read += text.len();
                match serde_json::from_str(&text).unwrap() {
                    LiveServerFrame::Reset(_) => resets += 1,
                    LiveServerFrame::Batch(_) => batches += 1,
                    LiveServerFrame::State { state, code, .. } => panic!("{state:?} {code:?}"),
                }
            }
        }
        largest = largest.max(f.live.largest_waiting_bytes());
    }
    sending.await.unwrap();
    assert_eq!(resets, 1);
    assert!(batches > 20, "{batches}");
    assert!(
        largest <= helmsmith_protocol::live::MAX_BATCH_BYTES,
        "{largest}"
    );
    f.tasks.cancel();
}

#[test]
fn the_daemon_s_timings_are_the_design_s() {
    let t = Timing::DAEMON;
    assert_eq!(t.ping, Duration::from_secs(20));
    assert_eq!(t.silence, Duration::from_secs(45));
    assert_eq!(t.write, Duration::from_secs(10));
    assert_eq!(t.batch_every, Duration::from_millis(50));
    assert_eq!(t.reset_span, Duration::from_secs(10));
    assert_eq!(t.message_span, Duration::from_secs(5));
    assert_eq!(RESET_BUDGET_BYTES, 4 * 1024 * 1024);
    assert_eq!(MESSAGE_BUDGET, 50);
    let _: Vec<Value> = Vec::new();
    let _ = LiveData::Rows(Vec::new());
}
