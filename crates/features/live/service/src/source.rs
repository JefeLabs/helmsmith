//! A live source and its feed: the state it holds, its numbered updates, and
//! the sender a source writes them through.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use helmsmith_live_window::{clean_number, clean_value};
use helmsmith_protocol::live::{SourceDecl, MAX_ENTRIES, MAX_KEY_BYTES, MAX_POINTS};
use serde_json::Value;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

/// The most points a feed keeps, unless its source keeps fewer.
pub const FEED_POINTS: usize = MAX_POINTS as usize;
/// The most rows a rows feed tracks; past it, the oldest-updated key in no
/// view's window is forgotten.
pub const MAX_TRACKED_KEYS: usize = 10_000;

/// A point of a source: its time in milliseconds, and a value for each of
/// the declaration's fields, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub t: i64,
    pub values: Vec<Option<f64>>,
}

/// An entry of a source: its time in milliseconds, and a value for each of
/// the declaration's fields, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub t: i64,
    pub values: Vec<Value>,
}

/// Everything a feed holds now.
#[derive(Debug, Clone, PartialEq)]
pub enum FeedState {
    /// Every row by key: `[key, then the declaration's fields in order]`.
    Rows(BTreeMap<String, Vec<Value>>),
    /// The newest points, oldest first.
    Points(VecDeque<Point>),
    /// The newest entries, oldest first.
    Entries(VecDeque<Entry>),
}

impl FeedState {
    pub fn rows() -> FeedState {
        FeedState::Rows(BTreeMap::new())
    }

    pub fn points() -> FeedState {
        FeedState::Points(VecDeque::new())
    }

    pub fn entries() -> FeedState {
        FeedState::Entries(VecDeque::new())
    }
}

/// One change of a feed.
#[derive(Debug, Clone, PartialEq)]
pub enum FeedUpdate {
    /// Rows, each `[key, fields…]`; a key over [`MAX_KEY_BYTES`] is dropped
    /// by [`FeedSender::send`], logged by count.
    Upsert(Vec<Vec<Value>>),
    /// Keys gone.
    Remove(Vec<String>),
    Point(Point),
    Entries(Vec<Entry>),
    /// The whole state was replaced: take a new snapshot.
    Replaced,
    /// The source cannot be read for now.
    Paused,
    /// The source can be read again: take a new snapshot.
    Resumed,
}

/// An update and the number the feed gave it, rising by one each time.
#[derive(Debug, Clone, PartialEq)]
pub struct Numbered {
    pub seq: u64,
    pub update: FeedUpdate,
}

/// Which view holds keys in a rows feed.
pub type ViewId = u64;

pub(crate) struct Feed {
    inner: Mutex<FeedInner>,
    tx: broadcast::Sender<Numbered>,
    points_kept: usize,
}

struct FeedInner {
    state: FeedState,
    seq: u64,
    /// Rows: each key's last update, for forgetting the oldest.
    tick: u64,
    recency: BTreeMap<u64, String>,
    ticks: HashMap<String, u64>,
    /// Rows: the keys each view's window holds, which are never forgotten.
    held: HashMap<ViewId, HashSet<String>>,
    /// Whether its source has given it a whole state yet.
    replaced: bool,
}

impl Feed {
    pub(crate) fn new(state: FeedState, capacity: usize, points_kept: usize) -> Arc<Feed> {
        let (tx, _) = broadcast::channel(capacity);
        Arc::new(Feed {
            inner: Mutex::new(FeedInner {
                state,
                seq: 0,
                tick: 0,
                recency: BTreeMap::new(),
                ticks: HashMap::new(),
                held: HashMap::new(),
                replaced: false,
            }),
            tx,
            points_kept,
        })
    }

    fn lock(&self) -> MutexGuard<'_, FeedInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Numbered> {
        self.tx.subscribe()
    }

    pub(crate) fn snapshot(&self) -> (FeedState, u64) {
        let inner = self.lock();
        (inner.state.clone(), inner.seq)
    }

    pub(crate) fn seq(&self) -> u64 {
        self.lock().seq
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.lock().replaced
    }

    pub(crate) fn with_rows<R>(
        &self,
        f: impl FnOnce(&BTreeMap<String, Vec<Value>>, u64) -> R,
    ) -> R {
        let inner = self.lock();
        match &inner.state {
            FeedState::Rows(rows) => f(rows, inner.seq),
            _ => f(&BTreeMap::new(), inner.seq),
        }
    }

    pub(crate) fn hold_keys(&self, view: ViewId, keys: HashSet<String>) {
        self.lock().held.insert(view, keys);
    }

    pub(crate) fn release_keys(&self, view: ViewId) {
        self.lock().held.remove(&view);
    }

    /// Raises the number and broadcasts `update` with it, under the lock.
    fn publish(&self, inner: &mut FeedInner, update: FeedUpdate) {
        inner.seq += 1;
        // No receiver is not an error: a feed runs on while no view reads it.
        let _ = self.tx.send(Numbered {
            seq: inner.seq,
            update,
        });
    }
}

impl FeedInner {
    fn touch(&mut self, key: &str) {
        self.tick += 1;
        if let Some(old) = self.ticks.insert(key.to_string(), self.tick) {
            self.recency.remove(&old);
        }
        self.recency.insert(self.tick, key.to_string());
    }

    fn forget(&mut self, key: &str) {
        if let Some(old) = self.ticks.remove(key) {
            self.recency.remove(&old);
        }
    }

    /// Past [`MAX_TRACKED_KEYS`], the oldest-updated keys in no view's window,
    /// removed from the state.
    fn forget_past_the_bound(&mut self) -> Vec<String> {
        let FeedState::Rows(rows) = &self.state else {
            return Vec::new();
        };
        let mut over = rows.len().saturating_sub(MAX_TRACKED_KEYS);
        if over == 0 {
            return Vec::new();
        }
        let mut gone = Vec::new();
        for key in self.recency.values() {
            if over == 0 {
                break;
            }
            if self.held.values().any(|keys| keys.contains(key)) {
                continue;
            }
            gone.push(key.clone());
            over -= 1;
        }
        for key in &gone {
            self.forget(key);
            if let FeedState::Rows(rows) = &mut self.state {
                rows.remove(key);
            }
        }
        gone
    }
}

/// How a source writes its feed. Cloning it gives another handle to the same
/// feed.
#[derive(Clone)]
pub struct FeedSender {
    feed: Arc<Feed>,
}

impl FeedSender {
    pub(crate) fn new(feed: Arc<Feed>) -> FeedSender {
        FeedSender { feed }
    }

    /// Under the feed's lock: the state replaced (its values cleaned), `seq`
    /// raised, then `Replaced` broadcast with it.
    pub fn replace(&self, state: FeedState) {
        let mut inner = self.feed.lock();
        inner.replaced = true;
        inner.recency.clear();
        inner.ticks.clear();
        inner.state = match state {
            FeedState::Rows(rows) => {
                let rows = clean_rows(rows.into_values().collect());
                let mut kept = BTreeMap::new();
                for row in rows {
                    if let Some(key) = row.first().and_then(Value::as_str).map(str::to_string) {
                        inner.touch(&key);
                        kept.insert(key, row);
                    }
                }
                FeedState::Rows(kept)
            }
            FeedState::Points(points) => {
                let skip = points.len().saturating_sub(self.feed.points_kept);
                FeedState::Points(points.into_iter().skip(skip).map(clean_point).collect())
            }
            FeedState::Entries(entries) => {
                let skip = entries.len().saturating_sub(usize::from(MAX_ENTRIES));
                FeedState::Entries(entries.into_iter().skip(skip).map(clean_entry).collect())
            }
        };
        let forgotten = inner.forget_past_the_bound();
        if !forgotten.is_empty() {
            tracing::debug!(
                keys = forgotten.len(),
                "live feed forgot keys past its bound"
            );
        }
        self.feed.publish(&mut inner, FeedUpdate::Replaced);
    }

    /// Under the feed's lock: cleaned (`clean_value`, `clean_number`),
    /// applied, `seq` raised, broadcast. A rows state past
    /// [`MAX_TRACKED_KEYS`] forgets the oldest-updated key in no view's
    /// window, and broadcasts that as a `Remove`.
    pub fn send(&self, update: FeedUpdate) {
        let mut inner = self.feed.lock();
        let update = match update {
            FeedUpdate::Upsert(rows) => {
                let rows = clean_rows(rows);
                if let FeedState::Rows(state) = &mut inner.state {
                    for row in &rows {
                        if let Some(key) = row.first().and_then(Value::as_str) {
                            state.insert(key.to_string(), row.clone());
                        }
                    }
                }
                for row in &rows {
                    if let Some(key) = row.first().and_then(Value::as_str) {
                        inner.touch(key);
                    }
                }
                FeedUpdate::Upsert(rows)
            }
            FeedUpdate::Remove(keys) => {
                for key in &keys {
                    inner.forget(key);
                    if let FeedState::Rows(state) = &mut inner.state {
                        state.remove(key);
                    }
                }
                FeedUpdate::Remove(keys)
            }
            FeedUpdate::Point(point) => {
                let point = clean_point(point);
                let kept = self.feed.points_kept;
                if let FeedState::Points(points) = &mut inner.state {
                    points.push_back(point.clone());
                    while points.len() > kept {
                        points.pop_front();
                    }
                }
                FeedUpdate::Point(point)
            }
            FeedUpdate::Entries(entries) => {
                let entries: Vec<Entry> = entries.into_iter().map(clean_entry).collect();
                if let FeedState::Entries(state) = &mut inner.state {
                    state.extend(entries.iter().cloned());
                    while state.len() > usize::from(MAX_ENTRIES) {
                        state.pop_front();
                    }
                }
                FeedUpdate::Entries(entries)
            }
            other => other,
        };
        self.feed.publish(&mut inner, update);
        let forgotten = inner.forget_past_the_bound();
        if !forgotten.is_empty() {
            self.feed.publish(&mut inner, FeedUpdate::Remove(forgotten));
        }
    }
}

/// Rows with their values cleaned; a row whose key is not text of at most
/// [`MAX_KEY_BYTES`] is dropped, and logged by count.
fn clean_rows(rows: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
    let before = rows.len();
    let kept: Vec<Vec<Value>> = rows
        .into_iter()
        .filter(|row| {
            row.first()
                .and_then(Value::as_str)
                .is_some_and(|key| key.len() <= MAX_KEY_BYTES)
        })
        .map(|row| row.into_iter().map(clean_value).collect())
        .collect();
    let dropped = before - kept.len();
    if dropped > 0 {
        tracing::warn!(
            rows = dropped,
            "live feed dropped rows whose key is not allowed"
        );
    }
    kept
}

fn clean_point(point: Point) -> Point {
    Point {
        t: point.t,
        values: point
            .values
            .into_iter()
            .map(|v| v.and_then(clean_number))
            .collect(),
    }
}

fn clean_entry(entry: Entry) -> Entry {
    Entry {
        t: entry.t,
        values: entry.values.into_iter().map(clean_value).collect(),
    }
}

/// A live source: what it declares, and how it runs its feed.
#[async_trait]
pub trait Source: Send + Sync + 'static {
    fn declaration(&self) -> SourceDecl;

    /// The most points its feed keeps (points sources only).
    fn points_kept(&self) -> usize {
        FEED_POINTS
    }

    /// Runs the feed until `stop` is cancelled: `out.replace` first, then
    /// updates.
    async fn run(&self, out: FeedSender, stop: CancellationToken);
}
