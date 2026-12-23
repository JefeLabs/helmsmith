//! One live socket: the host's subscriptions on it, their resets and
//! batches, and the bounds that keep a slow, broken or hostile host from
//! costing the daemon more than its share.
//!
//! Feed updates never wait for this loop: each view has its own task. The
//! loop reads the host's frames, judges its silence, pings it, and every
//! `batch_every` writes at most one reset, then the batches due. Nothing here
//! logs a value: codes, `sub` numbers and counts only.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{close_code, CloseFrame, Message};
use futures::{Sink, SinkExt, Stream, StreamExt};
use helmsmith_live_window::Take;
use helmsmith_protocol::live::{
    LiveClientFrame, LiveCode, LiveServerFrame, LiveState, LiveSubscription, CLOSE_POLICY,
    MAX_CLIENT_MESSAGE_BYTES, MAX_LIST, MAX_RESET_BYTES, MAX_SUB, MAX_SUBS_PER_SOCKET,
};
use tokio::sync::mpsc;
use tokio::time::{interval, interval_at, sleep_until, timeout_at, Instant, MissedTickBehavior};

use crate::query::{check, Query};
use crate::service::{LiveService, SocketSlot, SubSlot};
use crate::view::{StateSink, View};

/// How a socket keeps time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How often the host is pinged.
    pub ping: Duration,
    /// A host from which no frame of any kind has come for this long is let
    /// go.
    pub silence: Duration,
    /// A write that has not finished in this long is given up.
    pub write: Duration,
    /// How often each subscription may be sent a frame.
    pub batch_every: Duration,
    /// The span the reset budget counts over.
    pub reset_span: Duration,
    /// The span the host's message budget counts over.
    pub message_span: Duration,
}

impl Timing {
    /// The daemon's own timings.
    pub const DAEMON: Timing = Timing {
        ping: Duration::from_secs(20),
        silence: Duration::from_secs(45),
        write: Duration::from_secs(10),
        batch_every: Duration::from_millis(50),
        reset_span: Duration::from_secs(10),
        message_span: Duration::from_secs(5),
    };
}

/// The most bytes of resets a socket writes in any `reset_span`.
pub const RESET_BUDGET_BYTES: usize = 4 * 1024 * 1024;
/// The most frames, of any kind, a host sends in any `message_span`.
pub const MESSAGE_BUDGET: usize = 50;
/// How long a closing frame is given when the host may be slow.
const CLOSING_FOR: Duration = Duration::from_secs(1);
/// The most changes of a source's state that wait for the loop.
const STATES_WAITING: usize = 64;

/// Why a socket is no longer served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    /// The host closed it, broke off or fell silent.
    PeerGone,
    /// The host broke the socket's rules.
    Policy,
    /// The host sent a message over the limit.
    TooLarge,
    /// A write did not finish in time.
    Slow,
    /// The daemon is stopping.
    Stopping,
}

/// Serves one live socket over any transport of axum messages, until the
/// peer goes or the daemon stops.
pub async fn serve<T>(transport: T, live: LiveService, slot: SocketSlot, timing: Timing)
where
    T: Stream<Item = Result<Message, axum::Error>>
        + Sink<Message, Error = axum::Error>
        + Unpin
        + Send,
{
    let (states_tx, states_rx) = mpsc::channel(STATES_WAITING);
    let mut socket = Socket {
        transport,
        live,
        timing,
        heard_by: Instant::now() + timing.silence,
        heard: VecDeque::new(),
        highest: 0,
        subs: BTreeMap::new(),
        views: HashMap::new(),
        waiting_reset: VecDeque::new(),
        told_budget: None,
        resets: VecDeque::new(),
        rotate: 0,
        states_tx,
    };
    let done = socket.carry(states_rx).await;
    tracing::debug!(why = ?done, subscriptions = socket.subs.len(), "live socket ends");
    socket.finish(done).await;
    drop(slot);
}

/// A subscription on this socket.
struct Held {
    view: Arc<View>,
    _slot: SubSlot,
}

/// A change of a source's state, for the subscriptions of one view.
type SourceState = (Query, LiveState, Option<LiveCode>);

struct Socket<T> {
    transport: T,
    live: LiveService,
    timing: Timing,
    /// When the host counts as gone, unless a frame of its comes first.
    heard_by: Instant,
    /// When each of the host's frames within the message span came.
    heard: VecDeque<Instant>,
    /// The highest `sub` yet seen on this socket.
    highest: u32,
    subs: BTreeMap<u32, Held>,
    /// The views of this socket, one per query.
    views: HashMap<Query, Arc<View>>,
    /// The subscriptions waiting for a reset, oldest first.
    waiting_reset: VecDeque<u32>,
    /// The head of `waiting_reset`, when it was told it waits for the budget.
    told_budget: Option<u32>,
    /// When each reset within the reset span was written, and its bytes.
    resets: VecDeque<(Instant, usize)>,
    /// Where the next turn of batches starts.
    rotate: usize,
    states_tx: mpsc::Sender<SourceState>,
}

impl<T> Socket<T>
where
    T: Stream<Item = Result<Message, axum::Error>>
        + Sink<Message, Error = axum::Error>
        + Unpin
        + Send,
{
    /// Serves the socket until something ends it.
    async fn carry(&mut self, mut states: mpsc::Receiver<SourceState>) -> Done {
        let stop = self.live.tasks().token().clone();
        let mut pings = interval_at(Instant::now() + self.timing.ping, self.timing.ping);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut turns = interval(self.timing.batch_every);
        turns.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let step = tokio::select! {
                // In this order: the daemon's stop, then a frame that has
                // come counts before the silence is judged, then a ping, then
                // the writing.
                biased;
                () = stop.cancelled() => Err(Done::Stopping),
                frame = self.transport.next() => self.take(frame).await,
                () = sleep_until(self.heard_by) => Err(Done::PeerGone),
                _ = pings.tick() => self.send(Message::Ping(Default::default())).await,
                Some(state) = states.recv() => self.source_state(state).await,
                _ = turns.tick() => self.turn().await,
            };
            if let Err(done) = step {
                return done;
            }
        }
    }

    /// One frame from the host.
    async fn take(&mut self, frame: Option<Result<Message, axum::Error>>) -> Result<(), Done> {
        let Some(Ok(frame)) = frame else {
            return Err(Done::PeerGone);
        };
        let now = Instant::now();
        self.heard_by = now + self.timing.silence;
        self.heard.push_back(now);
        while self
            .heard
            .front()
            .is_some_and(|at| *at + self.timing.message_span <= now)
        {
            self.heard.pop_front();
        }
        if self.heard.len() > MESSAGE_BUDGET {
            return Err(Done::Policy);
        }
        match frame {
            Message::Text(text) => {
                if text.len() > MAX_CLIENT_MESSAGE_BYTES {
                    return Err(Done::TooLarge);
                }
                match serde_json::from_str(&text).map_err(|_| Done::Policy)? {
                    LiveClientFrame::Subscribe { subs } if subs.len() <= MAX_LIST => {
                        for entry in subs {
                            self.subscribe(entry).await?;
                        }
                        Ok(())
                    }
                    LiveClientFrame::Unsubscribe { subs } if subs.len() <= MAX_LIST => {
                        for sub in subs {
                            self.unsubscribe(sub);
                        }
                        Ok(())
                    }
                    _ => Err(Done::Policy),
                }
            }
            Message::Binary(_) => Err(Done::Policy),
            Message::Ping(_) | Message::Pong(_) => Ok(()),
            Message::Close(_) => Err(Done::PeerGone),
        }
    }

    /// One entry of a `subscribe`: checked, then its number, then the
    /// counts; refused with a `state` frame, or held and waiting for its
    /// reset.
    async fn subscribe(&mut self, entry: LiveSubscription) -> Result<(), Done> {
        let sub = entry.sub;
        let rising = sub != 0 && sub <= MAX_SUB && sub > self.highest;
        if rising {
            self.highest = sub;
        }
        let checked = self
            .live
            .registry()
            .declaration(&entry.source)
            .ok_or(LiveCode::UnknownSource)
            .and_then(|decl| check(&decl, &entry));
        let query = match checked {
            Ok(query) => query,
            Err(code) => return self.refuse(sub, code).await,
        };
        if !rising {
            return self.refuse(sub, LiveCode::DuplicateSub).await;
        }
        if self.subs.len() >= MAX_SUBS_PER_SOCKET {
            return self.refuse(sub, LiveCode::TooManySubscriptions).await;
        }
        let Some(slot) = self.live.take_sub_slot() else {
            return self.refuse(sub, LiveCode::TooManySubscriptions).await;
        };
        let view = match self.view_of(query) {
            Ok(view) => view,
            Err(code) => return self.refuse(sub, code).await,
        };
        view.add(sub);
        self.subs.insert(sub, Held { view, _slot: slot });
        self.waiting_reset.push_back(sub);
        Ok(())
    }

    /// This socket's view of `query`, started if it has none.
    fn view_of(&mut self, query: Query) -> Result<Arc<View>, LiveCode> {
        if let Some(view) = self.views.get(&query) {
            return Ok(view.clone());
        }
        let feed = self
            .live
            .registry()
            .acquire(query.source(), self.live.tasks())?;
        let sink: StateSink = {
            let states = self.states_tx.clone();
            let query = query.clone();
            // A full queue drops the change: a resume needs a reset anyway.
            Arc::new(move |state, code| {
                let _ = states.try_send((query.clone(), state, code));
            })
        };
        let view = View::start(query.clone(), feed, self.live.tasks(), sink);
        self.live.started(&view);
        self.views.insert(query, view.clone());
        Ok(view)
    }

    fn unsubscribe(&mut self, sub: u32) {
        if let Some(held) = self.subs.remove(&sub) {
            if held.view.remove(sub) {
                self.views.retain(|_, v| !Arc::ptr_eq(v, &held.view));
            }
        }
        self.waiting_reset.retain(|s| *s != sub);
        if self.told_budget == Some(sub) {
            self.told_budget = None;
        }
    }

    async fn refuse(&mut self, sub: u32, code: LiveCode) -> Result<(), Done> {
        self.send_state(sub, LiveState::Refused, Some(code)).await
    }

    /// A source paused: each of its view's subscriptions is told it is
    /// stale. A resume is shown by the reset that follows it.
    async fn source_state(&mut self, (query, state, code): SourceState) -> Result<(), Done> {
        if state != LiveState::Stale {
            return Ok(());
        }
        let Some(view) = self.views.get(&query).cloned() else {
            return Ok(());
        };
        let subs: Vec<u32> = self
            .subs
            .iter()
            .filter(|(_, held)| Arc::ptr_eq(&held.view, &view))
            .map(|(sub, _)| *sub)
            .collect();
        for sub in subs {
            self.send_state(sub, state, code).await?;
        }
        Ok(())
    }

    /// One turn: at most one reset, within the budget, then each due batch
    /// from a rotating start.
    async fn turn(&mut self) -> Result<(), Done> {
        self.reset_turn().await?;
        let subs: Vec<u32> = self.subs.keys().copied().collect();
        if subs.is_empty() {
            return Ok(());
        }
        let start = self.rotate % subs.len();
        self.rotate = self.rotate.wrapping_add(1);
        for at in 0..subs.len() {
            let sub = subs[(start + at) % subs.len()];
            if self.waiting_reset.contains(&sub) {
                continue;
            }
            let Some(held) = self.subs.get(&sub) else {
                continue;
            };
            match held.view.take(sub) {
                Take::Batch(batch) => self.send_frame(&LiveServerFrame::Batch(batch)).await?,
                Take::NeedsReset => self.waiting_reset.push_back(sub),
                Take::Nothing => {}
            }
        }
        Ok(())
    }

    /// The head of the resets waiting, when the budget has room for a whole
    /// one; otherwise the head is told, once, that it waits. The head is the
    /// oldest whose feed has had its first state.
    async fn reset_turn(&mut self) -> Result<(), Done> {
        let Some(at) = self
            .waiting_reset
            .iter()
            .position(|sub| self.subs.get(sub).is_some_and(|held| held.view.is_ready()))
        else {
            return Ok(());
        };
        let head = self.waiting_reset[at];
        let now = Instant::now();
        while self
            .resets
            .front()
            .is_some_and(|(at, _)| *at + self.timing.reset_span <= now)
        {
            self.resets.pop_front();
        }
        let used: usize = self.resets.iter().map(|(_, bytes)| bytes).sum();
        if RESET_BUDGET_BYTES.saturating_sub(used) < MAX_RESET_BYTES {
            if self.told_budget != Some(head) {
                self.told_budget = Some(head);
                self.send_state(head, LiveState::Stale, Some(LiveCode::ResetBudget))
                    .await?;
            }
            return Ok(());
        }
        self.waiting_reset.remove(at);
        if self.told_budget == Some(head) {
            self.told_budget = None;
        }
        let Some(held) = self.subs.get(&head) else {
            return Ok(());
        };
        let reset = held.view.reset_for(head);
        let text = frame_text(&LiveServerFrame::Reset(reset))?;
        self.resets.push_back((now, text.len()));
        self.send(Message::Text(text.into())).await
    }

    async fn send_state(
        &mut self,
        sub: u32,
        state: LiveState,
        code: Option<LiveCode>,
    ) -> Result<(), Done> {
        self.send_frame(&LiveServerFrame::State { sub, state, code })
            .await
    }

    async fn send_frame(&mut self, frame: &LiveServerFrame) -> Result<(), Done> {
        let text = frame_text(frame)?;
        self.send(Message::Text(text.into())).await
    }

    /// Sends `message`, given up at the write limit or the silence
    /// deadline, whichever comes first: a host that stopped reading holds
    /// nothing up.
    async fn send(&mut self, message: Message) -> Result<(), Done> {
        let by = (Instant::now() + self.timing.write).min(self.heard_by);
        match timeout_at(by, self.transport.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(Done::PeerGone),
            Err(_) => Err(Done::Slow),
        }
    }

    /// Ends the socket as `done` says, then lets go of every subscription.
    async fn finish(&mut self, done: Done) {
        let close = match done {
            Done::PeerGone => None,
            Done::Policy => Some((CLOSE_POLICY, "the live socket's rules were broken")),
            Done::TooLarge => Some((close_code::SIZE, "a message is over the limit")),
            Done::Slow => Some((close_code::AGAIN, "slow")),
            Done::Stopping => {
                let subs: Vec<u32> = self.subs.keys().copied().collect();
                for sub in subs {
                    let ended = LiveServerFrame::State {
                        sub,
                        state: LiveState::Ended,
                        code: Some(LiveCode::DaemonStopping),
                    };
                    if self.closing_send(&ended).await.is_err() {
                        break;
                    }
                }
                Some((close_code::NORMAL, "the daemon is stopping"))
            }
        };
        if let Some((code, reason)) = close {
            let frame = Message::Close(Some(CloseFrame {
                code,
                reason: reason.into(),
            }));
            let _ = tokio::time::timeout(CLOSING_FOR, self.transport.send(frame)).await;
        }
        let subs: Vec<u32> = self.subs.keys().copied().collect();
        for sub in subs {
            self.unsubscribe(sub);
        }
    }

    async fn closing_send(&mut self, frame: &LiveServerFrame) -> Result<(), Done> {
        let text = frame_text(frame)?;
        match tokio::time::timeout(CLOSING_FOR, self.transport.send(Message::Text(text.into())))
            .await
        {
            Ok(Ok(())) => Ok(()),
            _ => Err(Done::Slow),
        }
    }
}

fn frame_text(frame: &LiveServerFrame) -> Result<String, Done> {
    // A frame of the daemon's own types always encodes; one that did not
    // would be the daemon's fault, and the socket ends.
    serde_json::to_string(frame).map_err(|_| Done::Policy)
}
