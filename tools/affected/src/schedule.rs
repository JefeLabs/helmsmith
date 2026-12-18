//! The order a run starts its test executables in and the pool that runs
//! them side by side: the longest a run before recorded starts first, the
//! unknown ones after them by name, and at most N run at once. Each one's
//! time is kept in a file in the build folder ([`TIMINGS_FILE`]) for the
//! next run. Running a process is `main.rs`'s.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::atomic::{self, AtomicUsize};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::exec::TestRun;

/// The file, in the build folder, that holds each test executable's time.
pub const TIMINGS_FILE: &str = "affected-timings.json";

/// The seconds each test executable took when it last ran, by
/// [`timing_key`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timings {
    seconds: BTreeMap<String, f64>,
}

/// The name a test executable's time is kept under: its package, its
/// target's kind and name, and the filters it was given after ` -- `. A
/// library and a test may share a name, and a filtered run's time is not
/// the whole executable's.
#[must_use]
pub fn timing_key(run: &TestRun) -> String {
    let test = &run.executable;
    let mut key = format!("{} {} {}", test.package, test.kind, test.name);
    if !run.filters.is_empty() {
        key.push_str(" -- ");
        key.push_str(&run.filters.join(" "));
    }
    key
}

impl Timings {
    /// The timings file's text read. A file that cannot be read as one, or
    /// holds a time that is not a number of seconds, is read as no timings:
    /// the run then starts its executables in name order. Never an error.
    #[must_use]
    pub fn read(text: &str) -> Self {
        let seconds: BTreeMap<String, f64> = serde_json::from_str(text).unwrap_or_default();
        if seconds
            .values()
            .any(|seconds| !seconds.is_finite() || *seconds < 0.0)
        {
            return Self::default();
        }
        Self { seconds }
    }

    /// The file's text: one JSON object, each key's seconds.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = serde_json::to_string_pretty(&self.seconds).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Keeps `seconds` as `run`'s time, over any it had.
    pub fn record(&mut self, run: &TestRun, seconds: f64) {
        self.seconds.insert(timing_key(run), seconds);
    }

    /// `run`'s time when it last ran, if one was recorded.
    #[must_use]
    pub fn seconds(&self, run: &TestRun) -> Option<f64> {
        self.seconds.get(&timing_key(run)).copied()
    }
}

/// The order to start `runs` in, as their indexes: those with a recorded
/// time first, the longest first; then the rest in name order (package,
/// kind, target, filters). Equal times go in name order too.
#[must_use]
pub fn longest_first(runs: &[TestRun], timings: &Timings) -> Vec<usize> {
    let name = |index: usize| {
        let test = &runs[index].executable;
        (
            test.package.as_str(),
            test.kind.as_str(),
            test.name.as_str(),
            runs[index].filters.as_slice(),
        )
    };
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_by(|&a, &b| {
        let by_time = match (timings.seconds(&runs[a]), timings.seconds(&runs[b])) {
            (Some(a), Some(b)) => b.total_cmp(&a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        by_time.then_with(|| name(a).cmp(&name(b)))
    });
    order
}

/// Runs `run` on each of `items`, at most `jobs` at once (at least one),
/// starting them in order; `done` gets each item's index and result on
/// this thread as each ends. Every `every` while any runs, `running` gets
/// on this thread each index that has started and not ended, in order,
/// with how long it has run; a hung item can then be named.
pub fn side_by_side<T: Sync, R: Send>(
    jobs: usize,
    items: &[T],
    run: impl Fn(&T) -> R + Sync,
    mut done: impl FnMut(usize, R),
    every: Duration,
    mut running: impl FnMut(&[(usize, Duration)]),
) {
    let next = AtomicUsize::new(0);
    // Each started item's start, until it ends.
    let started: Mutex<BTreeMap<usize, Instant>> = Mutex::default();
    let (sender, results) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, items.len().max(1)) {
            let sender = sender.clone();
            let (next, run, started) = (&next, &run, &started);
            scope.spawn(move || loop {
                let index = next.fetch_add(1, atomic::Ordering::SeqCst);
                let Some(item) = items.get(index) else {
                    break;
                };
                lock(started).insert(index, Instant::now());
                let result = run(item);
                // Gone before its result is sent, so no report after its
                // end names it.
                lock(started).remove(&index);
                if sender.send((index, result)).is_err() {
                    break;
                }
            });
        }
        // Only the workers hold a sender now: the results end with them.
        drop(sender);
        // `None` when `every` is too long to come.
        let mut report_at = Instant::now().checked_add(every);
        loop {
            let received = match report_at {
                Some(at) => results.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => results.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok((index, result)) => done(index, result),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    let still: Vec<(usize, Duration)> = lock(&started)
                        .iter()
                        .map(|(index, start)| (*index, now.saturating_duration_since(*start)))
                        .collect();
                    if !still.is_empty() {
                        running(&still);
                    }
                    report_at = report_at.and_then(|at| at.checked_add(every));
                }
            }
        }
    });
}

/// The map's lock; a worker's panic ends the whole run anyway.
fn lock<V>(map: &Mutex<V>) -> std::sync::MutexGuard<'_, V> {
    map.lock().unwrap_or_else(PoisonError::into_inner)
}
