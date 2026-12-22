//! The hub over a stand-in connector whose connections the tests drive, on a
//! paused clock, with no socket.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt as _;
use helmsmith_protocol::live::{
    LiveBatch, LiveClientFrame, LiveCode, LiveData, LiveReset, LiveServerFrame, LiveState,
    LiveWindow, MAX_SUB,
};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{
    HubLink, LiveChange, LiveConnection, LiveConnector, LiveHub, LiveIncoming, LiveQuery,
    LiveStatus, LiveWatch,
};
use crate::error::ClientError;

/// The daemon's end of one stand-in connection.
struct Server {
    sent: mpsc::Receiver<LiveClientFrame>,
    to_hub: mpsc::UnboundedSender<LiveIncoming>,
    opened_at: Instant,
}

impl Server {
    fn say(&self, frame: LiveServerFrame) {
        let _ = self.to_hub.send(LiveIncoming::Frame(frame));
    }

    fn close(&self) {
        let _ = self.to_hub.send(LiveIncoming::Closed);
    }

    /// The next frame the hub sent, within a second.
    async fn next_sent(&mut self) -> LiveClientFrame {
        tokio::time::timeout(Duration::from_secs(1), self.sent.recv())
            .await
            .unwrap_or_else(|_| panic!("nothing sent"))
            .unwrap_or_else(|| panic!("the connection was let go"))
    }

    /// The subs of the next subscribe.
    async fn subscribed(&mut self) -> Vec<u32> {
        match self.next_sent().await {
            LiveClientFrame::Subscribe { subs } => subs.iter().map(|s| s.sub).collect(),
            other => panic!("not a subscribe: {other:?}"),
        }
    }

    /// Whether the hub has sent nothing more.
    fn quiet(&mut self) -> bool {
        matches!(self.sent.try_recv(), Err(mpsc::error::TryRecvError::Empty))
    }
}

/// Opens stand-in connections; a refusal waiting is answered first.
struct Fake {
    opened: mpsc::UnboundedSender<Server>,
    refusals: Mutex<VecDeque<ClientError>>,
}

#[async_trait]
impl LiveConnector for Fake {
    async fn connect(&self) -> Result<LiveConnection, ClientError> {
        if let Some(refusal) = self.refusals.lock().unwrap().pop_front() {
            return Err(refusal);
        }
        let (send, sent) = mpsc::channel(64);
        let (to_hub, incoming) = mpsc::unbounded_channel();
        let _ = self.opened.send(Server {
            sent,
            to_hub,
            opened_at: Instant::now(),
        });
        let frames = futures::stream::unfold(incoming, |mut incoming| async move {
            incoming.recv().await.map(|item| (item, incoming))
        });
        Ok(LiveConnection {
            send,
            frames: frames.boxed(),
        })
    }
}

struct Fx {
    hub: LiveHub,
    opened: mpsc::UnboundedReceiver<Server>,
    fake: Arc<Fake>,
}

impl Fx {
    fn new() -> Fx {
        Fx::starting_at(1)
    }

    fn starting_at(first: u32) -> Fx {
        let (opened_tx, opened) = mpsc::unbounded_channel();
        let fake = Arc::new(Fake {
            opened: opened_tx,
            refusals: Mutex::default(),
        });
        let hub = LiveHub::starting_at(fake.clone(), first);
        Fx { hub, opened, fake }
    }

    /// The next connection opened, within `bound`.
    async fn server_within(&mut self, bound: Duration) -> Server {
        tokio::time::timeout(bound, self.opened.recv())
            .await
            .unwrap_or_else(|_| panic!("no connection within {bound:?}"))
            .unwrap_or_else(|| panic!("the hub ended"))
    }

    async fn server(&mut self) -> Server {
        self.server_within(Duration::from_secs(1)).await
    }
}

fn query(source: &str) -> LiveQuery {
    LiveQuery {
        source: source.into(),
        fields: vec!["text".into()],
        window: LiveWindow::Entries(10),
    }
}

fn reset(sub: u32, numbers: &[i64]) -> LiveServerFrame {
    LiveServerFrame::Reset(LiveReset {
        sub,
        columns: Vec::new(),
        data: LiveData::Entries(numbers.iter().map(|n| vec![json!(n), json!("x")]).collect()),
        order: None,
        thinned: false,
        cut: false,
    })
}

fn batch(sub: u32, numbers: &[i64]) -> LiveServerFrame {
    let mut batch = LiveBatch::empty(sub);
    batch.entries = numbers.iter().map(|n| vec![json!(n), json!("x")]).collect();
    LiveServerFrame::Batch(batch)
}

/// Lets the hub's loop run.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(10)).await;
}

/// The next change of `watch`, within `secs`.
async fn next_within(watch: &mut LiveWatch, secs: u64) -> LiveChange {
    tokio::time::timeout(Duration::from_secs(secs), watch.next())
        .await
        .unwrap_or_else(|_| panic!("no change"))
        .unwrap_or_else(|| panic!("the hub was shut down"))
}

async fn next(watch: &mut LiveWatch) -> LiveChange {
    next_within(watch, 1).await
}

/// Whether `watch` has no change waiting.
async fn nothing_for(watch: &mut LiveWatch) -> bool {
    tokio::time::timeout(Duration::from_millis(100), watch.next())
        .await
        .is_err()
}

fn numbers_of(change: &LiveChange) -> Vec<i64> {
    let rows = match change {
        LiveChange::Reset(reset) => match &reset.data {
            LiveData::Entries(entries) => entries.clone(),
            other => panic!("not entries: {other:?}"),
        },
        LiveChange::Batch(batch) => batch.entries.clone(),
        LiveChange::Status(status) => panic!("a status: {status:?}"),
    };
    rows.iter()
        .map(|r| r[0].as_i64().unwrap_or_else(|| panic!("a number: {r:?}")))
        .collect()
}

/// Watches `q`, takes its connection and subscription, and gives it a reset.
async fn live_watch(fx: &mut Fx, q: LiveQuery) -> (LiveWatch, Server) {
    let mut watch = fx.hub.watch(q);
    let mut server = fx.server().await;
    assert_eq!(server.subscribed().await, vec![1]);
    server.say(reset(1, &[1]));
    assert_eq!(next(&mut watch).await, LiveChange::Status(LiveStatus::Live));
    assert_eq!(numbers_of(&next(&mut watch).await), vec![1]);
    (watch, server)
}

#[tokio::test(start_paused = true)]
async fn two_watches_of_one_query_share_one_subscription() {
    let mut fx = Fx::new();
    let first = fx.hub.watch(query("own:activity"));
    let mut server = fx.server().await;
    assert_eq!(server.subscribed().await, vec![1]);
    let second = fx.hub.watch(query("own:activity"));
    settle().await;
    assert!(server.quiet());
    drop(first);
    settle().await;
    assert!(server.quiet());
    drop(second);
    assert_eq!(
        server.next_sent().await,
        LiveClientFrame::Unsubscribe { subs: vec![1] }
    );
}

#[tokio::test(start_paused = true)]
async fn a_frame_for_a_sub_no_longer_held_is_dropped() {
    let mut fx = Fx::new();
    let (watch, mut server) = live_watch(&mut fx, query("own:activity")).await;
    drop(watch);
    assert_eq!(
        server.next_sent().await,
        LiveClientFrame::Unsubscribe { subs: vec![1] }
    );
    let mut other = fx.hub.watch(query("own:agent"));
    assert_eq!(server.subscribed().await, vec![2]);
    server.say(batch(1, &[7]));
    server.say(reset(2, &[2]));
    server.say(batch(1, &[8]));
    assert_eq!(next(&mut other).await, LiveChange::Status(LiveStatus::Live));
    assert_eq!(numbers_of(&next(&mut other).await), vec![2]);
    assert!(nothing_for(&mut other).await);
}

#[tokio::test(start_paused = true)]
async fn a_batch_before_its_reset_on_a_new_connection_is_dropped() {
    let mut fx = Fx::new();
    let (mut watch, old) = live_watch(&mut fx, query("own:activity")).await;
    old.close();
    assert_eq!(
        next(&mut watch).await,
        LiveChange::Status(LiveStatus::Stale(None))
    );
    let mut server = fx.server_within(Duration::from_secs(2)).await;
    assert_eq!(server.subscribed().await, vec![1]);
    server.say(batch(1, &[5]));
    // Nothing comes of it: the window held is the old connection's.
    assert!(nothing_for(&mut watch).await);
    let snapshot = watch.snapshot().unwrap_or_else(|| panic!("no snapshot"));
    assert_eq!(numbers_of(&LiveChange::Reset(snapshot)), vec![1]);
    server.say(reset(1, &[2]));
    assert_eq!(next(&mut watch).await, LiveChange::Status(LiveStatus::Live));
    assert_eq!(numbers_of(&next(&mut watch).await), vec![2]);
    assert!(nothing_for(&mut watch).await);
}

#[tokio::test(start_paused = true)]
async fn a_frame_from_the_old_socket_never_reaches_a_new_sub() {
    let mut fx = Fx::new();
    let (a, old) = live_watch(&mut fx, query("own:activity")).await;
    old.close();
    settle().await;
    drop(a);
    let mut b = fx.hub.watch(query("own:agent"));
    let mut new = fx.server_within(Duration::from_secs(2)).await;
    assert_eq!(new.subscribed().await, vec![1]);
    // The old connection's frames were dropped with it.
    old.say(batch(1, &[99]));
    new.say(reset(1, &[3]));
    assert_eq!(next(&mut b).await, LiveChange::Status(LiveStatus::Live));
    assert_eq!(numbers_of(&next(&mut b).await), vec![3]);
    old.say(batch(1, &[100]));
    assert!(nothing_for(&mut b).await);
    let snapshot = b.snapshot().unwrap_or_else(|| panic!("no snapshot"));
    assert_eq!(numbers_of(&LiveChange::Reset(snapshot)), vec![3]);
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_resubscribes_everything_and_starts_from_resets() {
    let mut fx = Fx::new();
    let mut watches: Vec<LiveWatch> = ["own:a", "own:b", "own:c"]
        .into_iter()
        .map(|s| fx.hub.watch(query(s)))
        .collect();
    let mut server = fx.server().await;
    let mut subs = Vec::new();
    while subs.len() < 3 {
        subs.extend(server.subscribed().await);
    }
    for sub in &subs {
        server.say(reset(*sub, &[i64::from(*sub)]));
    }
    for watch in &mut watches {
        assert_eq!(next(watch).await, LiveChange::Status(LiveStatus::Live));
        assert!(matches!(next(watch).await, LiveChange::Reset(_)));
    }
    server.close();
    for watch in &mut watches {
        assert_eq!(
            next(watch).await,
            LiveChange::Status(LiveStatus::Stale(None))
        );
    }
    let mut again = fx.server_within(Duration::from_secs(2)).await;
    let mut subs = Vec::new();
    while subs.len() < 3 {
        subs.extend(again.subscribed().await);
    }
    subs.sort_unstable();
    assert_eq!(subs, vec![1, 2, 3]);
    for sub in &subs {
        again.say(reset(*sub, &[10]));
    }
    for watch in &mut watches {
        assert_eq!(next(watch).await, LiveChange::Status(LiveStatus::Live));
        assert_eq!(numbers_of(&next(watch).await), vec![10]);
    }
}

#[tokio::test(start_paused = true)]
async fn the_back_off_starts_again_only_after_a_minute_open() {
    let mut fx = Fx::new();
    let _watch = fx.hub.watch(query("own:activity"));
    let mut server = fx.server().await;
    for expected in [500, 1000, 2000] {
        server.close();
        let closed_at = Instant::now();
        server = fx.server_within(Duration::from_secs(5)).await;
        let waited = server.opened_at - closed_at;
        let least = Duration::from_millis(expected);
        assert!(
            waited >= least && waited <= least + least / 4,
            "{waited:?} for {expected}"
        );
    }
    // Held open past a minute, the hub hearing it all the while.
    for _ in 0..61 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let _ = server.to_hub.send(LiveIncoming::Alive);
    }
    server.close();
    let closed_at = Instant::now();
    let server = fx.server_within(Duration::from_secs(5)).await;
    let waited = server.opened_at - closed_at;
    assert!(
        waited >= Duration::from_millis(500) && waited <= Duration::from_millis(625),
        "{waited:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_429_waits_thirty_seconds() {
    let mut fx = Fx::new();
    fx.fake
        .refusals
        .lock()
        .unwrap()
        .push_back(ClientError::Api {
            status: 429,
            code: "too_many_live_connections".into(),
            message: "busy".into(),
        });
    let began = Instant::now();
    let _watch = fx.hub.watch(query("own:activity"));
    settle().await;
    assert_eq!(
        *fx.hub.link().borrow(),
        HubLink::Reconnecting {
            after: Duration::from_secs(30)
        }
    );
    let server = fx.server_within(Duration::from_secs(40)).await;
    let waited = server.opened_at - began;
    assert!(
        waited >= Duration::from_secs(30) && waited < Duration::from_secs(31),
        "{waited:?}"
    );
    settle().await;
    assert_eq!(*fx.hub.link().borrow(), HubLink::Live);
}

#[tokio::test(start_paused = true)]
async fn a_silent_connection_is_given_up_after_forty_five_seconds() {
    let mut fx = Fx::new();
    let (mut watch, server) = live_watch(&mut fx, query("own:activity")).await;
    let began = server.opened_at;
    assert_eq!(
        next_within(&mut watch, 60).await,
        LiveChange::Status(LiveStatus::Stale(None))
    );
    let gone = Instant::now() - began;
    assert!(
        gone >= Duration::from_secs(45) && gone < Duration::from_secs(46),
        "{gone:?}"
    );
    let again = fx.server_within(Duration::from_secs(2)).await;
    assert!(again.opened_at - began >= Duration::from_secs(45));
}

#[tokio::test(start_paused = true)]
async fn the_connection_closes_thirty_seconds_after_the_last_watch() {
    let mut fx = Fx::new();
    let (watch, mut server) = live_watch(&mut fx, query("own:activity")).await;
    drop(watch);
    assert_eq!(
        server.next_sent().await,
        LiveClientFrame::Unsubscribe { subs: vec![1] }
    );
    let dropped_at = Instant::now();
    let ended = tokio::time::timeout(Duration::from_secs(40), server.sent.recv()).await;
    assert!(matches!(ended, Ok(None)), "{ended:?}");
    let after = Instant::now() - dropped_at;
    assert!(
        after >= Duration::from_secs(30) && after < Duration::from_secs(31),
        "{after:?}"
    );
    assert_eq!(*fx.hub.link().borrow(), HubLink::Idle);
}

#[tokio::test(start_paused = true)]
async fn a_duplicate_sub_refusal_reconnects() {
    let mut fx = Fx::new();
    let (mut watch, server) = live_watch(&mut fx, query("own:activity")).await;
    server.say(LiveServerFrame::State {
        sub: 1,
        state: LiveState::Refused,
        code: Some(LiveCode::DuplicateSub),
    });
    assert_eq!(
        next(&mut watch).await,
        LiveChange::Status(LiveStatus::Stale(None))
    );
    let mut again = fx.server_within(Duration::from_secs(2)).await;
    assert_eq!(again.subscribed().await, vec![1]);
}

#[tokio::test(start_paused = true)]
async fn the_counter_past_its_limit_opens_a_new_connection() {
    let mut fx = Fx::starting_at(MAX_SUB);
    let _first = fx.hub.watch(query("own:a"));
    let mut server = fx.server().await;
    assert_eq!(server.subscribed().await, vec![MAX_SUB]);
    let _second = fx.hub.watch(query("own:b"));
    let mut again = fx.server().await;
    let mut subs = Vec::new();
    while subs.len() < 2 {
        subs.extend(again.subscribed().await);
    }
    subs.sort_unstable();
    assert_eq!(subs, vec![1, 2]);
    // The old connection was let go.
    let ended = tokio::time::timeout(Duration::from_secs(1), server.sent.recv()).await;
    assert!(matches!(ended, Ok(None)), "{ended:?}");
}

#[tokio::test(start_paused = true)]
async fn a_status_is_never_dropped_for_a_batch() {
    let mut fx = Fx::new();
    let (mut watch, server) = live_watch(&mut fx, query("own:activity")).await;
    server.say(LiveServerFrame::State {
        sub: 1,
        state: LiveState::Stale,
        code: Some(LiveCode::SourcePaused),
    });
    server.say(batch(1, &[2, 3]));
    settle().await;
    assert_eq!(
        next(&mut watch).await,
        LiveChange::Status(LiveStatus::Stale(Some(LiveCode::SourcePaused)))
    );
    assert_eq!(numbers_of(&next(&mut watch).await), vec![2, 3]);
    assert_eq!(
        watch.status(),
        LiveStatus::Stale(Some(LiveCode::SourcePaused))
    );
}

#[tokio::test(start_paused = true)]
async fn a_shut_down_hub_ends_its_watches() {
    let mut fx = Fx::new();
    let (mut watch, _server) = live_watch(&mut fx, query("own:activity")).await;
    fx.hub.shutdown().await;
    assert_eq!(watch.next().await, None);
    assert_eq!(*fx.hub.link().borrow(), HubLink::Idle);
}
