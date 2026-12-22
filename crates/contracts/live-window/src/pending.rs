//! The batch that waits for a subscription's next turn to be written: one
//! for each subscription, merged, never queued, and held to its bounds.

use std::collections::{BTreeMap, HashMap, VecDeque};

use helmsmith_protocol::live::{
    LiveBatch, LivePoints, LiveSeries, LiveWindow, MAX_BATCH_BYTES, MAX_POINTS,
};
use serde_json::Value;

use crate::points::{bucket_width, thin};
use crate::rows::row_key;
use crate::{batch_bytes, encoded_bytes};

/// Past this many waiting entries, the oldest are dropped and counted as
/// skipped.
pub const MAX_WAITING_ENTRIES: usize = 200;

/// Room kept for the frame's own keys around the waiting values: `type`,
/// `sub`, the names of the lists and the flags.
const FRAME_ROOM: usize = 160;

/// What a subscription's turn takes from its waiting batch.
#[derive(Debug, Clone, PartialEq)]
pub enum Take {
    /// Nothing waits.
    Nothing,
    /// The batch to write.
    Batch(LiveBatch),
    /// What waited could not be sent as a batch: the subscription needs a
    /// reset.
    NeedsReset,
}

/// One subscription's waiting batch.
#[derive(Debug, Clone)]
pub struct Pending {
    needs_reset: bool,
    held: Held,
}

#[derive(Debug, Clone)]
enum Held {
    Rows(RowsWaiting),
    Points(PointsWaiting),
    Entries(EntriesWaiting),
}

impl Pending {
    /// An empty waiting batch for a subscription of `window`.
    pub fn new(window: LiveWindow) -> Pending {
        let held = match window {
            LiveWindow::Rows(_) => Held::Rows(RowsWaiting::default()),
            LiveWindow::Points(_) | LiveWindow::Seconds(_) => {
                Held::Points(PointsWaiting::new(bucket_width(window)))
            }
            LiveWindow::Entries(_) => Held::Entries(EntriesWaiting::default()),
        };
        Pending {
            needs_reset: false,
            held,
        }
    }

    /// Rows: an upsert replaces that key's row and leaves `gone`; a gone key
    /// drops its row and joins `gone`; the newest `order` wins; with an order
    /// waiting, past [`MAX_BATCH_BYTES`] the whole is replaced by "needs
    /// reset". Points: merged, then thinned at once (aligned buckets, the
    /// window's width doubled) whenever they pass [`MAX_POINTS`] points or
    /// [`MAX_BATCH_BYTES`]. Entries: appended; past [`MAX_WAITING_ENTRIES`]
    /// the oldest are dropped into `skipped`. Ignored once marked "needs
    /// reset".
    pub fn merge(&mut self, batch: LiveBatch) {
        if self.needs_reset {
            return;
        }
        let overflow = match &mut self.held {
            Held::Rows(rows) => rows.merge(batch),
            Held::Points(points) => {
                points.merge(&batch);
                false
            }
            Held::Entries(entries) => {
                entries.merge(batch);
                false
            }
        };
        if overflow {
            self.mark_needs_reset();
        }
    }

    /// Rows: with an order waiting, all of it (it fits, by `merge`);
    /// otherwise the gone keys and the changed rows that fit in
    /// [`MAX_BATCH_BYTES`], the rest kept. Points: all (they fit, by
    /// `merge`). Entries: the oldest that fit, with the count skipped.
    pub fn take(&mut self, sub: u32) -> Take {
        if self.needs_reset {
            return Take::NeedsReset;
        }
        if self.is_empty() {
            return Take::Nothing;
        }
        let mut batch = LiveBatch::empty(sub);
        match &mut self.held {
            Held::Rows(rows) => rows.take(&mut batch),
            Held::Points(points) => points.take(&mut batch),
            Held::Entries(entries) => entries.take(&mut batch),
        }
        Take::Batch(batch)
    }

    /// Empties it; `merge` ignores batches until [`Pending::clear`].
    pub fn mark_needs_reset(&mut self) {
        self.empty();
        self.needs_reset = true;
    }

    /// Empties it and takes batches again.
    pub fn clear(&mut self) {
        self.empty();
        self.needs_reset = false;
    }

    /// Whether it is marked "needs reset".
    pub fn needs_reset(&self) -> bool {
        self.needs_reset
    }

    /// Whether nothing waits (a mark of "needs reset" aside).
    pub fn is_empty(&self) -> bool {
        match &self.held {
            Held::Rows(rows) => rows.is_empty(),
            Held::Points(points) => points.points.t.is_empty(),
            Held::Entries(entries) => entries.entries.is_empty() && entries.skipped == 0,
        }
    }

    /// The bytes of everything waiting, encoded as one batch frame.
    pub fn waiting_bytes(&self) -> usize {
        let mut copy = self.clone();
        copy.needs_reset = false;
        let mut batch = LiveBatch::empty(u32::MAX);
        match &mut copy.held {
            Held::Rows(rows) => rows.take_all(&mut batch),
            Held::Points(points) => points.take(&mut batch),
            Held::Entries(entries) => {
                batch.entries = entries.entries.drain(..).map(|(e, _)| e).collect();
                batch.skipped = entries.skipped;
            }
        }
        batch_bytes(&batch)
    }

    fn empty(&mut self) {
        match &mut self.held {
            Held::Rows(rows) => *rows = RowsWaiting::default(),
            Held::Points(points) => *points = PointsWaiting::new(points.base_width),
            Held::Entries(entries) => *entries = EntriesWaiting::default(),
        }
    }
}

/// Changed rows in the order they first changed, the gone keys and the newest
/// order, with their encoded bytes.
#[derive(Debug, Clone, Default)]
struct RowsWaiting {
    next: u64,
    by_key: HashMap<String, u64>,
    rows: BTreeMap<u64, (Vec<Value>, usize)>,
    gone: Vec<String>,
    order: Option<(Vec<String>, usize)>,
    bytes: usize,
}

impl RowsWaiting {
    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.gone.is_empty() && self.order.is_none()
    }

    /// Merges `batch`; true when an order waits and the whole would pass the
    /// batch's bound.
    fn merge(&mut self, batch: LiveBatch) -> bool {
        for key in batch.gone {
            self.drop_row(&key);
            if !self.gone.contains(&key) {
                self.bytes += encoded_bytes(&key) + 1;
                self.gone.push(key);
            }
        }
        for row in batch.rows {
            let Some(key) = row_key(&row).map(str::to_string) else {
                continue;
            };
            if let Some(at) = self.gone.iter().position(|k| *k == key) {
                self.bytes -= encoded_bytes(&key) + 1;
                self.gone.remove(at);
            }
            let size = encoded_bytes(&row) + 1;
            self.bytes += size;
            let seq = match self.by_key.get(&key) {
                Some(seq) => *seq,
                None => {
                    self.next += 1;
                    self.by_key.insert(key, self.next);
                    self.next
                }
            };
            if let Some((_, old)) = self.rows.insert(seq, (row, size)) {
                self.bytes -= old;
            }
        }
        if let Some(order) = batch.order {
            let size = encoded_bytes(&order);
            if let Some((_, old)) = self.order.replace((order, size)) {
                self.bytes -= old;
            }
            self.bytes += size;
        }
        self.order.is_some() && FRAME_ROOM + self.bytes > MAX_BATCH_BYTES
    }

    fn drop_row(&mut self, key: &str) {
        if let Some(seq) = self.by_key.remove(key) {
            if let Some((_, size)) = self.rows.remove(&seq) {
                self.bytes -= size;
            }
        }
    }

    fn take_all(&mut self, batch: &mut LiveBatch) {
        batch.gone = std::mem::take(&mut self.gone);
        batch.rows = std::mem::take(&mut self.rows)
            .into_values()
            .map(|(row, _)| row)
            .collect();
        batch.order = self.order.take().map(|(order, _)| order);
        *self = RowsWaiting::default();
    }

    fn take(&mut self, batch: &mut LiveBatch) {
        if self.order.is_some() {
            return self.take_all(batch);
        }
        let mut room = MAX_BATCH_BYTES.saturating_sub(FRAME_ROOM);
        for key in std::mem::take(&mut self.gone) {
            let size = encoded_bytes(&key) + 1;
            self.bytes -= size;
            room = room.saturating_sub(size);
            batch.gone.push(key);
        }
        while let Some(entry) = self.rows.first_entry() {
            let size = entry.get().1;
            // At least one row goes, so a turn always makes progress.
            if size > room && !batch.rows.is_empty() {
                break;
            }
            room = room.saturating_sub(size);
            let (row, _) = entry.remove();
            self.bytes -= size;
            if let Some(key) = row_key(&row) {
                self.by_key.remove(key);
            }
            batch.rows.push(row);
        }
    }
}

/// Waiting points, thinned into buckets of `width` once they pass a bound.
#[derive(Debug, Clone)]
struct PointsWaiting {
    base_width: i64,
    width: i64,
    points: LivePoints,
    /// At most the encoded bytes of `points`: each value counted with a comma.
    bytes: usize,
    thinned: bool,
}

impl PointsWaiting {
    fn new(base_width: i64) -> PointsWaiting {
        PointsWaiting {
            base_width,
            width: base_width,
            points: LivePoints {
                t: Vec::new(),
                series: Vec::new(),
            },
            bytes: 0,
            thinned: false,
        }
    }

    fn merge(&mut self, batch: &LiveBatch) {
        let Some(new) = &batch.points else {
            return;
        };
        if new.t.is_empty() {
            return;
        }
        if self.points.t.is_empty() {
            self.points.series = (0..new.series.len())
                .map(|_| LiveSeries {
                    lo: Vec::new(),
                    hi: Vec::new(),
                })
                .collect();
            self.bytes = encoded_bytes(&self.points);
        }
        self.thinned |= batch.thinned;
        for (at, t) in new.t.iter().enumerate() {
            self.points.t.push(*t);
            self.bytes += encoded_bytes(t) + 1;
            for (held, came) in self.points.series.iter_mut().zip(&new.series) {
                let lo = came.lo.get(at).copied().flatten();
                let hi = came.hi.get(at).copied().flatten();
                self.bytes += encoded_bytes(&lo) + encoded_bytes(&hi) + 2;
                held.lo.push(lo);
                held.hi.push(hi);
            }
        }
        if !self.fits() {
            self.shrink();
        }
    }

    fn fits(&self) -> bool {
        self.points.t.len() <= MAX_POINTS as usize && FRAME_ROOM + self.bytes <= MAX_BATCH_BYTES
    }

    /// Thins at the current width, then at twice it, until the points fit.
    fn shrink(&mut self) {
        loop {
            self.thinned |= thin(&mut self.points, self.width);
            self.bytes = encoded_bytes(&self.points);
            if self.fits() || self.points.t.len() <= 1 {
                return;
            }
            self.width = self.width.saturating_mul(2);
        }
    }

    fn take(&mut self, batch: &mut LiveBatch) {
        let taken = std::mem::replace(self, PointsWaiting::new(self.base_width));
        batch.thinned = taken.thinned;
        batch.points = Some(taken.points);
    }
}

/// Waiting entries, oldest first, each with its encoded bytes, and the count
/// dropped.
#[derive(Debug, Clone, Default)]
struct EntriesWaiting {
    entries: VecDeque<(Vec<Value>, usize)>,
    skipped: u64,
}

impl EntriesWaiting {
    fn merge(&mut self, batch: LiveBatch) {
        self.skipped = self.skipped.saturating_add(batch.skipped);
        for entry in batch.entries {
            let size = encoded_bytes(&entry) + 1;
            self.entries.push_back((entry, size));
        }
        while self.entries.len() > MAX_WAITING_ENTRIES {
            self.entries.pop_front();
            self.skipped = self.skipped.saturating_add(1);
        }
    }

    fn take(&mut self, batch: &mut LiveBatch) {
        let mut room = MAX_BATCH_BYTES.saturating_sub(FRAME_ROOM);
        while let Some((_, size)) = self.entries.front() {
            let size = *size;
            if size > room && !batch.entries.is_empty() {
                break;
            }
            room = room.saturating_sub(size);
            if let Some((entry, _)) = self.entries.pop_front() {
                batch.entries.push(entry);
            }
        }
        batch.skipped = std::mem::take(&mut self.skipped);
    }
}
