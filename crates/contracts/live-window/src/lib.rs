//! The window rule of a live subscription, and the batch that waits to be
//! sent: what a window holds, how points are thinned, how a reset is kept to
//! one frame, and how changes merge while a write is slow.
//!
//! The daemon's views and the client's mirrors both apply this one rule, so a
//! reset made from a mirror equals one from the daemon. It has no clock, no
//! I/O and no log.

mod entries;
mod order;
mod pending;
mod points;
mod rows;
mod text;

use std::io;

use helmsmith_protocol::live::{
    LiveBatch, LiveColumn, LiveData, LiveReset, LiveWindow, Shape, MAX_RESET_BYTES,
};
use serde::Serialize;

pub use entries::EntriesWindow;
pub use order::compare;
pub use pending::{Pending, Take, MAX_WAITING_ENTRIES};
pub use points::{bucket_width, thin, PointsWindow};
pub use rows::RowsWindow;
pub use text::{clean_number, clean_text, clean_value};

/// The bytes of `value` encoded as JSON, counted without keeping them;
/// `usize::MAX` for a value that cannot be encoded.
pub fn encoded_bytes<T: Serialize + ?Sized>(value: &T) -> usize {
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => usize::MAX,
    }
}

/// The bytes of `reset` as one whole frame, `{"type":"reset",…}`.
pub fn reset_bytes(reset: &LiveReset) -> usize {
    #[derive(Serialize)]
    struct Frame<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        #[serde(flatten)]
        reset: &'a LiveReset,
    }
    encoded_bytes(&Frame {
        kind: "reset",
        reset,
    })
}

/// The bytes of `batch` as one whole frame, `{"type":"batch",…}`.
pub fn batch_bytes(batch: &LiveBatch) -> usize {
    #[derive(Serialize)]
    struct Frame<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        #[serde(flatten)]
        batch: &'a LiveBatch,
    }
    encoded_bytes(&Frame {
        kind: "batch",
        batch,
    })
}

/// What one subscription's window holds, by shape, with its columns.
#[derive(Debug, Clone)]
pub enum Window {
    Rows(RowsWindow),
    Points(PointsWindow),
    Entries(EntriesWindow),
}

impl Window {
    /// An empty window of `window`'s shape, holding `columns`.
    pub fn new(columns: Vec<LiveColumn>, window: LiveWindow) -> Window {
        match window {
            LiveWindow::Rows(n) => Window::Rows(RowsWindow::new(columns, usize::from(n))),
            LiveWindow::Points(_) | LiveWindow::Seconds(_) => {
                Window::Points(PointsWindow::new(columns, window))
            }
            LiveWindow::Entries(n) => Window::Entries(EntriesWindow::new(columns, usize::from(n))),
        }
    }

    pub fn columns(&self) -> &[LiveColumn] {
        match self {
            Window::Rows(w) => &w.columns,
            Window::Points(w) => &w.columns,
            Window::Entries(w) => &w.columns,
        }
    }

    pub fn shape(&self) -> Shape {
        match self {
            Window::Rows(_) => Shape::Rows,
            Window::Points(_) => Shape::Points,
            Window::Entries(_) => Shape::Entries,
        }
    }

    /// The rows, points (or buckets) or entries it holds.
    pub fn len(&self) -> usize {
        match self {
            Window::Rows(w) => w.len(),
            Window::Points(w) => w.len(),
            Window::Entries(w) => w.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Replaces what it holds with `reset`'s data. Data of another shape is
    /// ignored.
    pub fn apply_reset(&mut self, reset: &LiveReset) {
        match (self, &reset.data) {
            (Window::Rows(w), LiveData::Rows(rows)) => w.replace(rows, reset.order.as_deref()),
            (Window::Points(w), LiveData::Points(points)) => {
                w.clear();
                w.add(points, reset.thinned);
            }
            (Window::Entries(w), LiveData::Entries(entries)) => {
                w.clear();
                w.append(entries);
            }
            _ => {}
        }
    }

    /// Rows: gone, then rows, then order; order keys with no row held are
    /// ignored. Points: each merged into its bucket (`Seconds`) or appended
    /// and trimmed to n (`Points`). Entries: appended, then trimmed.
    pub fn apply_batch(&mut self, batch: &LiveBatch) {
        match self {
            Window::Rows(w) => w.apply(&batch.gone, &batch.rows, batch.order.as_deref()),
            Window::Points(w) => {
                if let Some(points) = &batch.points {
                    w.add(points, batch.thinned);
                }
            }
            Window::Entries(w) => w.append(&batch.entries),
        }
    }

    /// The window as one reset frame for `sub` whose whole encoding is at
    /// most [`MAX_RESET_BYTES`]: rows cut at the last that fits, entries
    /// keeping the newest, points thinned on a copy with the bucket width
    /// doubled until it fits; `cut` or `thinned` says so. The window itself
    /// is unchanged.
    pub fn reset(&self, sub: u32) -> LiveReset {
        match self {
            Window::Rows(w) => fit_rows(sub, w),
            Window::Points(w) => fit_points(sub, w),
            Window::Entries(w) => fit_entries(sub, w),
        }
    }
}

fn empty_reset(sub: u32, columns: &[LiveColumn], data: LiveData) -> LiveReset {
    LiveReset {
        sub,
        columns: columns.to_vec(),
        data,
        order: None,
        thinned: false,
        cut: false,
    }
}

fn fit_rows(sub: u32, w: &RowsWindow) -> LiveReset {
    let mut reset = empty_reset(sub, &w.columns, LiveData::Rows(Vec::new()));
    reset.order = Some(Vec::new());
    reset.cut = true;
    let mut room = MAX_RESET_BYTES.saturating_sub(reset_bytes(&reset));
    let mut rows = Vec::new();
    let mut order = Vec::new();
    for (row, key) in w.rows().zip(w.order()) {
        // The row and its key, with a comma each: at most one more than the
        // frame needs.
        let cost = encoded_bytes(row)
            .saturating_add(encoded_bytes(key))
            .saturating_add(2);
        if cost > room {
            break;
        }
        room -= cost;
        rows.push(row.clone());
        order.push(key.clone());
    }
    reset.cut = rows.len() < w.len();
    reset.data = LiveData::Rows(rows);
    reset.order = Some(order);
    reset
}

fn fit_entries(sub: u32, w: &EntriesWindow) -> LiveReset {
    let mut reset = empty_reset(sub, &w.columns, LiveData::Entries(Vec::new()));
    reset.cut = true;
    let mut room = MAX_RESET_BYTES.saturating_sub(reset_bytes(&reset));
    let mut newest = Vec::new();
    for entry in w.entries().iter().rev() {
        let cost = encoded_bytes(entry).saturating_add(1);
        if cost > room {
            break;
        }
        room -= cost;
        newest.push(entry.clone());
    }
    newest.reverse();
    reset.cut = newest.len() < w.len();
    reset.data = LiveData::Entries(newest);
    reset
}

fn fit_points(sub: u32, w: &PointsWindow) -> LiveReset {
    let (points, thinned) = w.points();
    let mut reset = empty_reset(sub, &w.columns, LiveData::Points(points));
    reset.thinned = thinned;
    let mut width = w.width();
    let mut changed = true;
    loop {
        // A thinning that merged nothing leaves the size as it was.
        if changed && reset_bytes(&reset) <= MAX_RESET_BYTES {
            return reset;
        }
        let LiveData::Points(points) = &mut reset.data else {
            return reset;
        };
        if points.t.len() <= 1 {
            return reset;
        }
        width = width.saturating_mul(2);
        changed = thin(points, width);
        reset.thinned |= changed;
    }
}
