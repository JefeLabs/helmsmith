//! A view: one query's window over a feed, kept by a task of its own, with a
//! waiting batch for each subscription that reads it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use helmsmith_kernel::tasks::TaskScope;
use helmsmith_live_window::{compare, Pending, Take, Window};
use helmsmith_protocol::live::{
    LiveBatch, LiveCode, LiveData, LivePoints, LiveReset, LiveSeries, LiveState, LiveWindow,
};
use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::feeds::FeedHandle;
use crate::query::Query;
use crate::source::{Entry, FeedState, FeedUpdate, Numbered, Point, ViewId};

/// Where a view's source's pauses and resumes go: `stale` with
/// `source_paused`, then `live`.
pub type StateSink = Arc<dyn Fn(LiveState, Option<LiveCode>) + Send + Sync>;

static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);

/// One query's window over a feed.
pub struct View {
    id: ViewId,
    query: Query,
    feed: FeedHandle,
    state: Mutex<ViewState>,
    stop: CancellationToken,
    /// The test hook that holds the task back; kept even when unused, so the
    /// task's end of it stays open.
    #[cfg_attr(not(feature = "test-util"), allow(dead_code))]
    held_back: watch::Sender<bool>,
}

struct ViewState {
    /// Updates numbered at or below this are already in the window.
    base_seq: u64,
    /// The number of the last update handled.
    seen: u64,
    window: Window,
    /// The subscriptions whose last reset was cut, with the keys it sent.
    cut: HashMap<u32, HashSet<String>>,
    waiting: BTreeMap<u32, Pending>,
}

impl View {
    /// Subscribes to the feed, then snapshots it, then spawns the view's own
    /// task on `tasks`, which drains the feed's updates into the view under
    /// its lock: it drops those numbered at or below its base; on a lag or a
    /// `Replaced` it snapshots again and marks every subscription "needs
    /// reset"; `Paused` and `Resumed` go to `on_state`, and a resume needs a
    /// reset too.
    pub fn start(
        query: Query,
        feed: FeedHandle,
        tasks: &TaskScope,
        on_state: StateSink,
    ) -> Arc<View> {
        let updates = feed.subscribe();
        let window = Window::new(query.columns(feed.declaration()), query.window());
        let (held_back, held) = watch::channel(false);
        let view = Arc::new(View {
            id: NEXT_VIEW.fetch_add(1, Ordering::Relaxed),
            query,
            feed,
            state: Mutex::new(ViewState {
                base_seq: 0,
                seen: 0,
                window,
                cut: HashMap::new(),
                waiting: BTreeMap::new(),
            }),
            stop: tasks.child_token(),
            held_back,
        });
        {
            let mut state = view.lock();
            view.snapshot_into(&mut state);
        }
        tasks.spawn(run(
            Arc::downgrade(&view),
            view.stop.clone(),
            updates,
            held,
            on_state,
        ));
        view
    }

    fn lock(&self) -> MutexGuard<'_, ViewState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn query(&self) -> &Query {
        &self.query
    }

    /// Whether its feed has had a whole state from its source yet.
    pub fn is_ready(&self) -> bool {
        self.feed.is_ready()
    }

    /// Adds `sub`, which starts marked "needs reset".
    pub fn add(&self, sub: u32) {
        let mut pending = Pending::new(self.query.window());
        pending.mark_needs_reset();
        self.lock().waiting.insert(sub, pending);
    }

    /// Removes `sub`; true when none is left, and the view's task then ends.
    pub fn remove(&self, sub: u32) -> bool {
        let mut state = self.lock();
        state.waiting.remove(&sub);
        state.cut.remove(&sub);
        let empty = state.waiting.is_empty();
        if empty {
            self.stop.cancel();
        }
        empty
    }

    /// The snapshot rule: under the lock, the reset is taken and `sub`'s
    /// waiting batch is cleared and starts collecting. A cut reset marks
    /// `sub`, so that any later change of membership or order makes it
    /// "needs reset" again.
    pub fn reset_for(&self, sub: u32) -> LiveReset {
        let mut state = self.lock();
        let reset = state.window.reset(sub);
        if let Some(pending) = state.waiting.get_mut(&sub) {
            pending.clear();
        }
        match (&reset.data, reset.cut, &reset.order) {
            (LiveData::Rows(_), true, Some(order)) => {
                state.cut.insert(sub, order.iter().cloned().collect());
            }
            _ => {
                state.cut.remove(&sub);
            }
        }
        reset
    }

    /// What `sub`'s turn takes from its waiting batch.
    pub fn take(&self, sub: u32) -> Take {
        self.lock()
            .waiting
            .get_mut(&sub)
            .map_or(Take::Nothing, |pending| pending.take(sub))
    }

    /// The subscriptions marked "needs reset", in order.
    pub fn needs_reset(&self) -> Vec<u32> {
        self.lock()
            .waiting
            .iter()
            .filter(|(_, p)| p.needs_reset())
            .map(|(sub, _)| *sub)
            .collect()
    }

    /// The most bytes any of its subscriptions has waiting.
    #[cfg(feature = "test-util")]
    pub fn largest_waiting_bytes(&self) -> usize {
        self.lock()
            .waiting
            .values()
            .map(Pending::waiting_bytes)
            .max()
            .unwrap_or(0)
    }

    /// Holds the view's task back from reading the feed, or lets it go on.
    #[cfg(feature = "test-util")]
    pub fn hold_back(&self, held: bool) {
        self.held_back.send_replace(held);
    }

    /// Waits until the view has handled every update its feed has sent.
    #[cfg(feature = "test-util")]
    pub async fn caught_up_with_feed(&self) {
        loop {
            let seq = self.feed.seq();
            if self.lock().seen >= seq {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    }

    /// Takes the feed's state as the window, and marks every subscription
    /// "needs reset".
    fn snapshot_into(&self, state: &mut ViewState) {
        let columns = state.window.columns().to_vec();
        let mut window = Window::new(columns, self.query.window());
        let seq = if matches!(window, Window::Rows(_)) {
            let (rows, keys, seq) = self.rows_now();
            window.apply_reset(&rows_reset(rows, keys.clone()));
            self.feed.hold_keys(self.id, keys);
            seq
        } else {
            {
                let (feed_state, seq) = self.feed.snapshot();
                match feed_state {
                    FeedState::Points(points) => {
                        let points: Vec<Point> = points.into_iter().collect();
                        window.apply_batch(&self.points_batch(&points));
                    }
                    FeedState::Entries(entries) => {
                        let entries: Vec<Entry> = entries.into_iter().collect();
                        window.apply_batch(&self.entries_batch(&entries));
                    }
                    FeedState::Rows(_) => {}
                }
                seq
            }
        };
        state.window = window;
        state.base_seq = seq;
        state.seen = state.seen.max(seq);
        state.cut.clear();
        for pending in state.waiting.values_mut() {
            pending.mark_needs_reset();
        }
    }

    /// Handles one numbered update; returns a state for the sink.
    fn apply(&self, numbered: Numbered) -> Option<(LiveState, Option<LiveCode>)> {
        let mut state = self.lock();
        if numbered.seq <= state.base_seq {
            state.seen = state.seen.max(numbered.seq);
            return None;
        }
        state.seen = numbered.seq;
        let batch = match numbered.update {
            FeedUpdate::Replaced => {
                self.snapshot_into(&mut state);
                return None;
            }
            FeedUpdate::Resumed => {
                self.snapshot_into(&mut state);
                return Some((LiveState::Live, None));
            }
            FeedUpdate::Paused => {
                return Some((LiveState::Stale, Some(LiveCode::SourcePaused)));
            }
            FeedUpdate::Upsert(_) | FeedUpdate::Remove(_) => self.rows_change(&state),
            FeedUpdate::Point(point) => Some(self.points_batch(std::slice::from_ref(&point))),
            FeedUpdate::Entries(entries) => Some(self.entries_batch(&entries)),
        };
        if let Some(batch) = batch {
            if !batch.is_empty() {
                state.window.apply_batch(&batch);
                distribute(&mut state, &batch);
            }
        }
        None
    }

    /// The rows of the window now, projected to the asked fields, their keys,
    /// and the feed's number, computed under the feed's lock.
    fn rows_now(&self) -> (Vec<Vec<Value>>, Vec<String>, u64) {
        let decl = self.feed.declaration();
        let limit = match self.query.window() {
            LiveWindow::Rows(n) => usize::from(n),
            _ => 0,
        };
        let fields = self.query.fields();
        self.feed.with_rows(|rows, seq| {
            let by_order =
                |a: &&Vec<Value>, b: &&Vec<Value>| compare(&decl.fields, &decl.order, a, b);
            let mut all: Vec<&Vec<Value>> = rows.values().collect();
            if all.len() > limit {
                all.select_nth_unstable_by(limit, by_order);
                all.truncate(limit);
            }
            all.sort_by(by_order);
            let keys = all
                .iter()
                .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_string))
                .collect();
            let projected = all.iter().map(|r| project_row(r, fields)).collect();
            (projected, keys, seq)
        })
    }

    /// The batch that takes the window from what it holds to the feed's rows
    /// now: the keys gone, the rows new or changed, and the order when it
    /// changed.
    fn rows_change(&self, state: &ViewState) -> Option<LiveBatch> {
        let Window::Rows(window) = &state.window else {
            return None;
        };
        let (rows, keys, _) = self.rows_now();
        let mut batch = LiveBatch::empty(0);
        let now: HashSet<&String> = keys.iter().collect();
        batch.gone = window
            .order()
            .iter()
            .filter(|k| !now.contains(k))
            .cloned()
            .collect();
        let held: HashMap<&str, &Vec<Value>> = window
            .rows()
            .filter_map(|r| r.first().and_then(Value::as_str).map(|k| (k, r)))
            .collect();
        batch.rows = rows
            .into_iter()
            .filter(|r| {
                let key = r.first().and_then(Value::as_str).unwrap_or_default();
                held.get(key).is_none_or(|old| *old != r)
            })
            .collect();
        if window.order() != keys.as_slice() {
            batch.order = Some(keys.clone());
        }
        if batch.order.is_some() {
            self.feed.hold_keys(self.id, keys);
        }
        Some(batch)
    }

    fn points_batch(&self, points: &[Point]) -> LiveBatch {
        let fields = self.query.fields();
        let mut batch = LiveBatch::empty(0);
        batch.points = Some(LivePoints {
            t: points.iter().map(|p| p.t).collect(),
            series: fields
                .iter()
                .map(|at| {
                    let values: Vec<Option<f64>> = points
                        .iter()
                        .map(|p| p.values.get(*at).copied().flatten())
                        .collect();
                    LiveSeries {
                        lo: values.clone(),
                        hi: values,
                    }
                })
                .collect(),
        });
        batch
    }

    fn entries_batch(&self, entries: &[Entry]) -> LiveBatch {
        let fields = self.query.fields();
        let mut batch = LiveBatch::empty(0);
        batch.entries = entries
            .iter()
            .map(|e| {
                let mut row = Vec::with_capacity(fields.len() + 1);
                row.push(json!(e.t));
                row.extend(
                    fields
                        .iter()
                        .map(|at| e.values.get(*at).cloned().unwrap_or(Value::Null)),
                );
                row
            })
            .collect();
        batch
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.stop.cancel();
        self.feed.release_keys(self.id);
    }
}

/// `[key, the asked fields…]` of a feed's row `[key, every field…]`.
fn project_row(row: &[Value], fields: &[usize]) -> Vec<Value> {
    let mut projected = Vec::with_capacity(fields.len() + 1);
    projected.push(row.first().cloned().unwrap_or(Value::Null));
    projected.extend(
        fields
            .iter()
            .map(|at| row.get(at + 1).cloned().unwrap_or(Value::Null)),
    );
    projected
}

fn rows_reset(rows: Vec<Vec<Value>>, keys: Vec<String>) -> LiveReset {
    LiveReset {
        sub: 0,
        columns: Vec::new(),
        data: LiveData::Rows(rows),
        order: Some(keys),
        thinned: false,
        cut: false,
    }
}

/// Merges `batch` into every subscription's waiting batch. A subscription
/// whose reset was cut needs a reset at any change of membership or order,
/// and is sent changes only of the rows it was sent.
fn distribute(state: &mut ViewState, batch: &LiveBatch) {
    let ViewState { cut, waiting, .. } = state;
    for (sub, pending) in waiting.iter_mut() {
        match cut.get(sub) {
            Some(_) if batch.order.is_some() || !batch.gone.is_empty() => {
                pending.mark_needs_reset();
                cut.remove(sub);
            }
            Some(sent) => {
                let mut kept = batch.clone();
                kept.rows.retain(|r| {
                    r.first()
                        .and_then(Value::as_str)
                        .is_some_and(|k| sent.contains(k))
                });
                if !kept.is_empty() {
                    Pending::merge(pending, kept);
                }
            }
            None => Pending::merge(pending, batch.clone()),
        }
    }
}

/// The view's task: drains the feed's updates into the view until the view
/// is stopped.
async fn run(
    view: Weak<View>,
    stop: CancellationToken,
    mut updates: broadcast::Receiver<Numbered>,
    mut held: watch::Receiver<bool>,
    on_state: StateSink,
) {
    loop {
        while *held.borrow_and_update() {
            tokio::select! {
                () = stop.cancelled() => return,
                changed = held.changed() => if changed.is_err() { return },
            }
        }
        let got = tokio::select! {
            () = stop.cancelled() => return,
            got = updates.recv() => got,
        };
        let Some(view) = view.upgrade() else {
            return;
        };
        let state = match got {
            Ok(numbered) => view.apply(numbered),
            Err(RecvError::Lagged(_)) => {
                let mut state = view.lock();
                view.snapshot_into(&mut state);
                None
            }
            Err(RecvError::Closed) => return,
        };
        if let Some((state, code)) = state {
            on_state(state, code);
        }
    }
}
