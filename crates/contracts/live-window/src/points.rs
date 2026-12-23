//! Points: thinning into time-aligned buckets, and a window of points.

use std::collections::{BTreeMap, VecDeque};

use helmsmith_protocol::live::{LiveColumn, LivePoints, LiveSeries, LiveWindow, MAX_POINTS};

/// The bucket width of a window, in milliseconds: `max(1, s × 1000 / 2500)`
/// for `Seconds(s)`, so that the window keeps at most about 2,500 buckets;
/// 1 for every other window.
pub fn bucket_width(window: LiveWindow) -> i64 {
    match window {
        LiveWindow::Seconds(s) => (i64::from(s) * 1000 / 2500).max(1),
        _ => 1,
    }
}

/// Puts `points` into buckets of `width` ms aligned at `floor(t / width)`,
/// each keeping, per series, its low and its high, at the bucket's start.
/// Returns whether any bucket took more than one point. Pure: the same points
/// give the same result whatever their order of arrival or grouping, and
/// thinning at a width and then at twice it equals thinning at twice it.
pub fn thin(points: &mut LivePoints, width: i64) -> bool {
    let width = width.max(1);
    let mut buckets: BTreeMap<i64, Slot> = BTreeMap::new();
    let mut merged = false;
    for (at, &t) in points.t.iter().enumerate() {
        let index = t.div_euclid(width);
        let slot = Slot::of(points, at, index.saturating_mul(width));
        match buckets.get_mut(&index) {
            Some(held) => {
                held.merge(&slot);
                merged = true;
            }
            None => {
                buckets.insert(index, slot);
            }
        }
    }
    *points = to_points(buckets.into_values(), points.series.len());
    merged
}

/// One time's low and high of each series, and how many points it holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Slot {
    pub(crate) t: i64,
    pub(crate) lo: Vec<Option<f64>>,
    pub(crate) hi: Vec<Option<f64>>,
    pub(crate) count: u32,
}

impl Slot {
    /// The point at `at` of `points`, at time `t`.
    pub(crate) fn of(points: &LivePoints, at: usize, t: i64) -> Slot {
        let value = |values: &Vec<Option<f64>>| values.get(at).copied().flatten();
        Slot {
            t,
            lo: points.series.iter().map(|s| value(&s.lo)).collect(),
            hi: points.series.iter().map(|s| value(&s.hi)).collect(),
            count: 1,
        }
    }

    pub(crate) fn merge(&mut self, other: &Slot) {
        for (held, new) in self.lo.iter_mut().zip(&other.lo) {
            *held = pick(*held, *new, f64::min);
        }
        for (held, new) in self.hi.iter_mut().zip(&other.hi) {
            *held = pick(*held, *new, f64::max);
        }
        self.count = self.count.saturating_add(other.count);
    }
}

/// `f` of both when both are numbers, else whichever is one: a value that
/// could not be read is no low and no high.
fn pick(a: Option<f64>, b: Option<f64>, f: fn(f64, f64) -> f64) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(f(a, b)),
        (a, None) => a,
        (None, b) => b,
    }
}

pub(crate) fn to_points(slots: impl IntoIterator<Item = Slot>, series: usize) -> LivePoints {
    let mut points = LivePoints {
        t: Vec::new(),
        series: (0..series)
            .map(|_| LiveSeries {
                lo: Vec::new(),
                hi: Vec::new(),
            })
            .collect(),
    };
    for slot in slots {
        points.t.push(slot.t);
        for (at, s) in points.series.iter_mut().enumerate() {
            s.lo.push(slot.lo.get(at).copied().flatten());
            s.hi.push(slot.hi.get(at).copied().flatten());
        }
    }
    points
}

/// A window of points: the newest `n` as they came for `Points(n)`, or the
/// buckets of the last `s` seconds for `Seconds(s)`.
#[derive(Debug, Clone)]
pub struct PointsWindow {
    pub(crate) columns: Vec<LiveColumn>,
    held: Held,
}

#[derive(Debug, Clone)]
enum Held {
    Newest {
        limit: usize,
        slots: VecDeque<Slot>,
    },
    Buckets {
        span_ms: i64,
        width: i64,
        buckets: BTreeMap<i64, Slot>,
        latest: Option<i64>,
    },
}

impl PointsWindow {
    /// An empty window with a series for each of `columns`.
    pub fn new(columns: Vec<LiveColumn>, window: LiveWindow) -> PointsWindow {
        let held = match window {
            LiveWindow::Seconds(s) => Held::Buckets {
                span_ms: i64::from(s) * 1000,
                width: bucket_width(window),
                buckets: BTreeMap::new(),
                latest: None,
            },
            LiveWindow::Points(n) => Held::Newest {
                limit: n as usize,
                slots: VecDeque::new(),
            },
            // Not a window of points: held as the most points of one.
            _ => Held::Newest {
                limit: MAX_POINTS as usize,
                slots: VecDeque::new(),
            },
        };
        PointsWindow { columns, held }
    }

    /// The bucket width a reset of it starts thinning from.
    pub(crate) fn width(&self) -> i64 {
        match &self.held {
            Held::Newest { .. } => 1,
            Held::Buckets { width, .. } => *width,
        }
    }

    pub fn len(&self) -> usize {
        match &self.held {
            Held::Newest { slots, .. } => slots.len(),
            Held::Buckets { buckets, .. } => buckets.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        match &mut self.held {
            Held::Newest { slots, .. } => slots.clear(),
            Held::Buckets {
                buckets, latest, ..
            } => {
                buckets.clear();
                *latest = None;
            }
        }
    }

    /// Adds `points`; with `thinned`, each counts as more than one point.
    pub fn add(&mut self, points: &LivePoints, thinned: bool) {
        for (at, &t) in points.t.iter().enumerate() {
            let mut slot = Slot::of(points, at, t);
            if thinned {
                slot.count = 2;
            }
            self.add_slot(slot);
        }
    }

    fn add_slot(&mut self, mut slot: Slot) {
        match &mut self.held {
            Held::Newest { limit, slots } => {
                slots.push_back(slot);
                while slots.len() > *limit {
                    slots.pop_front();
                }
            }
            Held::Buckets {
                span_ms,
                width,
                buckets,
                latest,
            } => {
                let newest = latest.map_or(slot.t, |l| l.max(slot.t));
                *latest = Some(newest);
                // A bucket is kept while any of its span is inside the window.
                let first = newest.saturating_sub(*span_ms).div_euclid(*width);
                let index = slot.t.div_euclid(*width);
                if index >= first {
                    slot.t = index.saturating_mul(*width);
                    match buckets.get_mut(&index) {
                        Some(held) => held.merge(&slot),
                        None => {
                            buckets.insert(index, slot);
                        }
                    }
                }
                if buckets.first_key_value().is_some_and(|(k, _)| *k < first) {
                    *buckets = buckets.split_off(&first);
                }
            }
        }
    }

    /// The window's points, and whether any of them holds more than one.
    pub fn points(&self) -> (LivePoints, bool) {
        let slots: Vec<Slot> = match &self.held {
            Held::Newest { slots, .. } => slots.iter().cloned().collect(),
            Held::Buckets { buckets, .. } => buckets.values().cloned().collect(),
        };
        let thinned = slots.iter().any(|s| s.count > 1);
        (to_points(slots, self.columns.len()), thinned)
    }
}
