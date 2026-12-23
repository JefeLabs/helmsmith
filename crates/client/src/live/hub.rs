//! The hub: one live connection at a time, owned by one loop, with a mirror
//! of each query's window and a waiting batch for each watch.
//!
//! Dropping a connection drops its frames, so no frame of an old socket is
//! read after it. A batch for a `sub` with no reset yet on this connection is
//! dropped, and so is any frame for a `sub` the hub no longer holds.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::StreamExt as _;
use helmsmith_live_window::{Pending, Take, Window};
use helmsmith_protocol::live::{
    LiveBatch, LiveClientFrame, LiveCode, LiveReset, LiveServerFrame, LiveState, LiveSubscription,
    MAX_CLIENT_MESSAGE_BYTES, MAX_LIST, MAX_SUB,
};
use tokio::sync::{mpsc, oneshot, watch, Notify};
use tokio::time::{sleep_until, Instant};

use super::{
    HubLink, LiveChange, LiveConnection, LiveConnector, LiveIncoming, LiveQuery, LiveStatus,
    BACK_OFF_FIRST, BACK_OFF_MOST, HEALTHY_AFTER, SOCKET_IDLE,
};
use crate::api::LIVE_SILENCE;
use crate::error::ClientError;

type WatchId = u64;

static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);

/// What a watch and the hub's loop share.
struct Shared {
    query: LiveQuery,
    state: Mutex<WatchState>,
    changed: Notify,
}

struct WatchState {
    status: LiveStatus,
    status_changed: bool,
    reset: Option<LiveReset>,
    pending: Pending,
    /// The query's mirror, shared by its watches.
    mirror: Arc<Mutex<Option<Window>>>,
    closed: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, WatchState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_status(&self, status: LiveStatus) {
        let mut state = self.lock();
        if state.status != status {
            state.status = status;
            state.status_changed = true;
            drop(state);
            self.changed.notify_one();
        }
    }
}

/// One query's watch. Dropping the last watch of a query unsubscribes it.
pub struct LiveWatch {
    id: WatchId,
    shared: Arc<Shared>,
    commands: mpsc::UnboundedSender<Command>,
}

impl LiveWatch {
    /// The window as the hub's mirror holds it now, as one reset; `None`
    /// before the first reset.
    pub fn snapshot(&self) -> Option<LiveReset> {
        let mirror = self.shared.lock().mirror.clone();
        let mirror = mirror.lock().unwrap_or_else(PoisonError::into_inner);
        mirror.as_ref().map(|window| window.reset(0))
    }

    pub fn status(&self) -> LiveStatus {
        self.shared.lock().status.clone()
    }

    /// In this order: a changed status first, then a reset if one came, else
    /// the merged batch; `None` once the hub is shut down. A status is never
    /// dropped for a batch.
    pub async fn next(&mut self) -> Option<LiveChange> {
        loop {
            let changed = self.shared.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut state = self.shared.lock();
                if state.status_changed {
                    state.status_changed = false;
                    return Some(LiveChange::Status(state.status.clone()));
                }
                if let Some(reset) = state.reset.take() {
                    return Some(LiveChange::Reset(reset));
                }
                // What waited could not be merged: the mirror's window instead.
                if state.pending.needs_reset() {
                    state.pending.clear();
                    let mirror = state.mirror.clone();
                    let mirror = mirror.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(window) = mirror.as_ref() {
                        return Some(LiveChange::Reset(window.reset(0)));
                    }
                }
                if let Take::Batch(batch) = state.pending.take(0) {
                    return Some(LiveChange::Batch(batch));
                }
                if state.closed {
                    return None;
                }
            }
            changed.await;
        }
    }
}

impl Drop for LiveWatch {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Unwatch(self.id));
    }
}

enum Command {
    Watch(WatchId, Arc<Shared>),
    Unwatch(WatchId),
    Shutdown(oneshot::Sender<()>),
}

/// The host's live hub for one daemon. Cheap to clone.
#[derive(Clone)]
pub struct LiveHub {
    commands: mpsc::UnboundedSender<Command>,
    link: watch::Receiver<HubLink>,
}

impl LiveHub {
    /// A hub over `connector`; its loop runs on the current tokio runtime.
    pub fn new(connector: Arc<dyn LiveConnector>) -> LiveHub {
        LiveHub::starting_at(connector, 1)
    }

    /// A hub whose connections number their subscriptions from `first`.
    pub(crate) fn starting_at(connector: Arc<dyn LiveConnector>, first: u32) -> LiveHub {
        let (commands, received) = mpsc::unbounded_channel();
        let (link_tx, link) = watch::channel(HubLink::Idle);
        let hub = Hub {
            connector,
            first_sub: first.max(1),
            link: link_tx,
            queries: HashMap::new(),
            watches: HashMap::new(),
            by_sub: HashMap::new(),
            conn: None,
            attempts: 0,
            retry_at: None,
            idle_at: None,
            jitter: Jitter::new(),
        };
        tokio::spawn(hub.run(received));
        LiveHub { commands, link }
    }

    /// A watch of `query`: it shares the subscription of any other watch of
    /// the same query.
    pub fn watch(&self, query: LiveQuery) -> LiveWatch {
        let id = NEXT_WATCH.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(Shared {
            state: Mutex::new(WatchState {
                status: LiveStatus::Waiting,
                status_changed: false,
                reset: None,
                pending: Pending::new(query.window),
                mirror: Arc::default(),
                closed: false,
            }),
            query,
            changed: Notify::new(),
        });
        let _ = self.commands.send(Command::Watch(id, shared.clone()));
        LiveWatch {
            id,
            shared,
            commands: self.commands.clone(),
        }
    }

    /// The hub's connection, as it changes.
    pub fn link(&self) -> watch::Receiver<HubLink> {
        self.link.clone()
    }

    /// Closes the connection and ends every watch.
    pub async fn shutdown(&self) {
        let (done, ended) = oneshot::channel();
        if self.commands.send(Command::Shutdown(done)).is_ok() {
            let _ = ended.await;
        }
    }
}

/// A small source of jitter: no secret depends on it.
struct Jitter(u64);

impl Jitter {
    fn new() -> Jitter {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9, |d| d.subsec_nanos().into());
        Jitter(seed | 1)
    }

    /// `wait` with up to a quarter more.
    fn spread(&mut self, wait: Duration) -> Duration {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let quarter = wait / 4;
        let nanos = u64::try_from(quarter.as_nanos()).unwrap_or(u64::MAX);
        wait + Duration::from_nanos(if nanos == 0 { 0 } else { self.0 % nanos })
    }
}

/// One query the hub holds.
struct Held {
    watches: Vec<WatchId>,
    mirror: Arc<Mutex<Option<Window>>>,
    /// Its number on the current connection.
    sub: Option<u32>,
    /// Whether a reset came for it on the current connection.
    reset_seen: bool,
}

struct Conn {
    send: mpsc::Sender<LiveClientFrame>,
    frames: futures::stream::BoxStream<'static, LiveIncoming>,
    opened_at: Instant,
    heard_by: Instant,
    next_sub: u32,
}

/// Why a connection is let go.
enum Lost {
    /// It ended, fell silent or broke the rules: wait, then connect again.
    Dropped,
    /// Its numbers ran out: connect again at once.
    Renumber,
}

struct Hub {
    connector: Arc<dyn LiveConnector>,
    first_sub: u32,
    link: watch::Sender<HubLink>,
    queries: HashMap<LiveQuery, Held>,
    watches: HashMap<WatchId, Arc<Shared>>,
    by_sub: HashMap<u32, LiveQuery>,
    conn: Option<Conn>,
    /// Connections tried since the last one that stayed open long enough.
    attempts: u32,
    retry_at: Option<Instant>,
    idle_at: Option<Instant>,
    jitter: Jitter,
}

/// One step of the loop.
enum Event {
    Command(Option<Command>),
    Incoming(Option<LiveIncoming>),
    Silent,
    Retry,
    Idle,
}

impl Hub {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        loop {
            let far = Instant::now() + Duration::from_secs(3600 * 24 * 365);
            let event = {
                let heard_by = self.conn.as_ref().map_or(far, |c| c.heard_by);
                let retry_at = self.retry_at.unwrap_or(far);
                let idle_at = self.idle_at.unwrap_or(far);
                let frames = async {
                    match self.conn.as_mut() {
                        Some(conn) => conn.frames.next().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    biased;
                    command = commands.recv() => Event::Command(command),
                    incoming = frames => Event::Incoming(incoming),
                    () = sleep_until(heard_by) => Event::Silent,
                    () = sleep_until(idle_at) => Event::Idle,
                    () = sleep_until(retry_at) => Event::Retry,
                }
            };
            match event {
                Event::Command(None) => return,
                Event::Command(Some(Command::Shutdown(done))) => {
                    self.shut_down();
                    let _ = done.send(());
                    return;
                }
                Event::Command(Some(command)) => self.command(command).await,
                Event::Incoming(Some(LiveIncoming::Frame(frame))) => {
                    self.heard();
                    if let Some(lost) = self.frame(frame) {
                        self.lose(lost);
                    }
                }
                Event::Incoming(Some(LiveIncoming::Alive)) => self.heard(),
                Event::Incoming(Some(LiveIncoming::Closed) | None) | Event::Silent => {
                    self.lose(Lost::Dropped);
                }
                Event::Retry => {
                    self.retry_at = None;
                    self.connect().await;
                }
                Event::Idle => {
                    self.idle_at = None;
                    if self.queries.is_empty() {
                        self.conn = None;
                        self.link.send_replace(HubLink::Idle);
                    }
                }
            }
        }
    }

    fn heard(&mut self) {
        if let Some(conn) = &mut self.conn {
            conn.heard_by = Instant::now() + LIVE_SILENCE;
        }
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Watch(id, shared) => self.watch(id, shared).await,
            Command::Unwatch(id) => self.unwatch(id).await,
            Command::Shutdown(_) => {}
        }
    }

    async fn watch(&mut self, id: WatchId, shared: Arc<Shared>) {
        self.idle_at = None;
        let query = shared.query.clone();
        let new = !self.queries.contains_key(&query);
        let held = self.queries.entry(query.clone()).or_insert_with(|| Held {
            watches: Vec::new(),
            mirror: Arc::default(),
            sub: None,
            reset_seen: false,
        });
        held.watches.push(id);
        {
            let mut state = shared.lock();
            state.mirror = held.mirror.clone();
            // A watch joining a query that has its window gets it at once.
            let mirror = held.mirror.lock().unwrap_or_else(PoisonError::into_inner);
            if let (Some(window), true) = (mirror.as_ref(), held.reset_seen) {
                state.reset = Some(window.reset(held.sub.unwrap_or(0)));
                state.status = LiveStatus::Live;
                state.status_changed = true;
            }
        }
        shared.changed.notify_one();
        self.watches.insert(id, shared);
        if self.conn.is_none() {
            if self.retry_at.is_none() {
                self.connect().await;
            }
        } else if new {
            self.subscribe(vec![query]).await;
        }
    }

    async fn unwatch(&mut self, id: WatchId) {
        let Some(shared) = self.watches.remove(&id) else {
            return;
        };
        let query = shared.query.clone();
        let Some(held) = self.queries.get_mut(&query) else {
            return;
        };
        held.watches.retain(|w| *w != id);
        if !held.watches.is_empty() {
            return;
        }
        let sub = held.sub;
        self.queries.remove(&query);
        if let Some(sub) = sub {
            self.by_sub.remove(&sub);
            if let Some(send) = self.conn.as_ref().map(|c| c.send.clone()) {
                let _ = send
                    .send(LiveClientFrame::Unsubscribe { subs: vec![sub] })
                    .await;
            }
        }
        if self.queries.is_empty() {
            self.idle_at = Some(Instant::now() + SOCKET_IDLE);
        }
    }

    /// Opens a connection and subscribes to every query held.
    async fn connect(&mut self) {
        if self.queries.is_empty() {
            self.link.send_replace(HubLink::Idle);
            return;
        }
        self.link.send_replace(HubLink::Connecting);
        match self.connector.connect().await {
            Ok(LiveConnection { send, frames }) => {
                let now = Instant::now();
                self.conn = Some(Conn {
                    send,
                    frames,
                    opened_at: now,
                    heard_by: now + LIVE_SILENCE,
                    next_sub: self.first_sub,
                });
                // Every later connection numbers from 1.
                self.first_sub = 1;
                self.link.send_replace(HubLink::Live);
                let queries: Vec<LiveQuery> = self.queries.keys().cloned().collect();
                self.subscribe(queries).await;
            }
            Err(e) => {
                let busy = matches!(&e, ClientError::Api { status: 429, .. });
                tracing::debug!(busy, "the live connection could not be opened");
                self.wait_to_retry(busy);
            }
        }
    }

    /// Subscribes `queries` on the current connection, in messages of at
    /// most [`MAX_CLIENT_MESSAGE_BYTES`] and [`MAX_LIST`] entries.
    async fn subscribe(&mut self, queries: Vec<LiveQuery>) {
        let mut entries = Vec::new();
        for query in queries {
            let Some(conn) = self.conn.as_mut() else {
                return;
            };
            if conn.next_sub > MAX_SUB {
                self.lose(Lost::Renumber);
                return;
            }
            let sub = conn.next_sub;
            conn.next_sub = conn.next_sub.saturating_add(1);
            if let Some(held) = self.queries.get_mut(&query) {
                held.sub = Some(sub);
                held.reset_seen = false;
            }
            self.by_sub.insert(sub, query.clone());
            entries.push(LiveSubscription {
                sub,
                source: query.source.clone(),
                fields: query.fields.clone(),
                sort: None,
                filter: None,
                window: query.window,
            });
        }
        let Some(send) = self.conn.as_ref().map(|c| c.send.clone()) else {
            return;
        };
        for subs in messages(entries) {
            if send
                .send(LiveClientFrame::Subscribe { subs })
                .await
                .is_err()
            {
                return;
            }
        }
    }

    /// Handles one frame; a frame that means the connection is broken says
    /// how it is lost.
    fn frame(&mut self, frame: LiveServerFrame) -> Option<Lost> {
        match frame {
            LiveServerFrame::Reset(reset) => self.reset(reset),
            LiveServerFrame::Batch(batch) => self.batch(&batch),
            LiveServerFrame::State { sub, state, code } => {
                if state == LiveState::Refused && code == Some(LiveCode::DuplicateSub) {
                    // Numbers only rise here: a peer that says otherwise is broken.
                    return Some(Lost::Dropped);
                }
                let status = match (state, code) {
                    (LiveState::Live, _) => LiveStatus::Live,
                    (LiveState::Stale, code) => LiveStatus::Stale(code),
                    (LiveState::Ended, code) => LiveStatus::Ended(code),
                    (LiveState::Refused, code) => {
                        LiveStatus::Refused(code.unwrap_or(LiveCode::UnknownSource))
                    }
                };
                for shared in self.watches_of(sub) {
                    shared.set_status(status.clone());
                }
            }
        }
        None
    }

    /// The watches of the query `sub` names on this connection.
    fn watches_of(&self, sub: u32) -> Vec<Arc<Shared>> {
        self.by_sub
            .get(&sub)
            .and_then(|query| self.queries.get(query))
            .map(|held| {
                held.watches
                    .iter()
                    .filter_map(|id| self.watches.get(id).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn reset(&mut self, reset: LiveReset) {
        let Some(held) = self
            .by_sub
            .get(&reset.sub)
            .and_then(|query| self.queries.get_mut(query))
        else {
            return;
        };
        held.reset_seen = true;
        let query = self.by_sub[&reset.sub].clone();
        {
            let mut mirror = held.mirror.lock().unwrap_or_else(PoisonError::into_inner);
            let mut window = Window::new(reset.columns.clone(), query.window);
            window.apply_reset(&reset);
            *mirror = Some(window);
        }
        for shared in self.watches_of(reset.sub) {
            let mut state = shared.lock();
            state.pending.clear();
            state.reset = Some(reset.clone());
            if state.status != LiveStatus::Live {
                state.status = LiveStatus::Live;
                state.status_changed = true;
            }
            drop(state);
            shared.changed.notify_one();
        }
    }

    fn batch(&mut self, batch: &LiveBatch) {
        let Some(held) = self
            .by_sub
            .get(&batch.sub)
            .and_then(|query| self.queries.get(query))
        else {
            return;
        };
        if !held.reset_seen {
            return;
        }
        {
            let mut mirror = held.mirror.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(window) = mirror.as_mut() {
                window.apply_batch(batch);
            }
        }
        for shared in self.watches_of(batch.sub) {
            Pending::merge(&mut shared.lock().pending, batch.clone());
            shared.changed.notify_one();
        }
    }

    /// Lets the connection go: its frames are dropped with it, every watch is
    /// stale, and a new one is opened after the back-off (at once to
    /// renumber).
    fn lose(&mut self, lost: Lost) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        self.by_sub.clear();
        for held in self.queries.values_mut() {
            held.sub = None;
            held.reset_seen = false;
        }
        for shared in self.watches.values() {
            shared.set_status(LiveStatus::Stale(None));
        }
        match lost {
            Lost::Renumber => {
                self.retry_at = Some(Instant::now());
                self.link.send_replace(HubLink::Reconnecting {
                    after: Duration::ZERO,
                });
            }
            Lost::Dropped => {
                if conn.opened_at.elapsed() >= HEALTHY_AFTER {
                    self.attempts = 0;
                }
                self.wait_to_retry(false);
            }
        }
    }

    /// Sets the next try: the back-off, doubling from [`BACK_OFF_FIRST`] to
    /// [`BACK_OFF_MOST`] with jitter, or the longest wait after a 429.
    fn wait_to_retry(&mut self, busy: bool) {
        let wait = if busy {
            BACK_OFF_MOST
        } else {
            let doubled = BACK_OFF_FIRST.saturating_mul(1 << self.attempts.min(16));
            self.jitter.spread(doubled.min(BACK_OFF_MOST))
        };
        self.attempts = self.attempts.saturating_add(1);
        self.retry_at = Some(Instant::now() + wait);
        self.link
            .send_replace(HubLink::Reconnecting { after: wait });
    }

    fn shut_down(&mut self) {
        self.conn = None;
        self.link.send_replace(HubLink::Idle);
        for shared in self.watches.values() {
            shared.lock().closed = true;
            shared.changed.notify_one();
        }
    }
}

/// `entries` in messages of at most [`MAX_LIST`] entries and
/// [`MAX_CLIENT_MESSAGE_BYTES`] bytes each.
pub(crate) fn messages(entries: Vec<LiveSubscription>) -> Vec<Vec<LiveSubscription>> {
    let mut out: Vec<Vec<LiveSubscription>> = Vec::new();
    let mut current: VecDeque<LiveSubscription> = VecDeque::new();
    let room = |subs: &VecDeque<LiveSubscription>| {
        let subs: Vec<&LiveSubscription> = subs.iter().collect();
        serde_json::to_vec(&serde_json::json!({"type": "subscribe", "subs": subs}))
            .map_or(usize::MAX, |bytes| bytes.len())
    };
    for entry in entries {
        current.push_back(entry);
        if current.len() > MAX_LIST || room(&current) > MAX_CLIENT_MESSAGE_BYTES {
            let last = current.pop_back();
            if !current.is_empty() {
                out.push(current.drain(..).collect());
            }
            current.extend(last);
        }
    }
    if !current.is_empty() {
        out.push(current.into_iter().collect());
    }
    out
}
