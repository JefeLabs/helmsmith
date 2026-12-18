//! The affected run's schedule: which test executable starts first (the
//! longest a run before recorded, then the unknown ones by name), the file
//! that records each one's time, and the pool that runs at most N side by
//! side. The stand-in executables are closures that record when they start
//! and end; nothing here runs cargo, git or a process.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex, PoisonError};
use std::time::Duration;

use affected::{longest_first, side_by_side, timing_key, TestExecutable, TestRun, Timings};

fn run(package: &str, kind: &str, name: &str, filters: &[&str]) -> TestRun {
    TestRun {
        executable: TestExecutable {
            package: package.to_owned(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            path: PathBuf::from(format!("/path/to/repo/target/debug/deps/{name}-0123")),
        },
        filters: filters.iter().map(|filter| (*filter).to_owned()).collect(),
    }
}

/// Four executables in the order the build gives them.
fn runs() -> Vec<TestRun> {
    vec![
        run("shop-app", "lib", "shop_app", &[]),
        run("shop-app", "test", "flow", &[]),
        run("shop-model", "lib", "shop_model", &[]),
        run("shop-cli", "test", "commands", &["one_test"]),
    ]
}

/// The executables' names in the order `longest_first` starts them.
fn order(runs: &[TestRun], timings: &Timings) -> Vec<String> {
    longest_first(runs, timings)
        .into_iter()
        .map(|index| runs[index].executable.name.clone())
        .collect()
}

#[test]
fn a_run_with_no_timings_starts_the_executables_in_name_order() {
    // Name order is the package's, then the kind's, then the target's.
    assert_eq!(
        order(&runs(), &Timings::default()),
        ["shop_app", "flow", "commands", "shop_model"]
    );
}

#[test]
fn the_longest_recorded_starts_first_and_the_unknown_ones_last_by_name() {
    let runs = runs();
    let mut timings = Timings::default();
    timings.record(&runs[2], 3.0);
    timings.record(&runs[1], 40.5);
    assert_eq!(
        order(&runs, &timings),
        ["flow", "shop_model", "shop_app", "commands"]
    );
}

#[test]
fn a_time_is_kept_by_package_kind_target_and_filters() {
    // A lib and a test may share a name; a filtered run is not the whole.
    let lib = run("affected", "lib", "affected", &[]);
    let bin = run("affected", "bin", "affected", &[]);
    let filtered = run("affected", "test", "set", &["one_test"]);
    let whole = run("affected", "test", "set", &[]);
    let keys = [&lib, &bin, &filtered, &whole].map(timing_key);
    assert_eq!(
        keys,
        [
            "affected lib affected",
            "affected bin affected",
            "affected test set -- one_test",
            "affected test set",
        ]
    );
    let mut timings = Timings::default();
    timings.record(&filtered, 0.5);
    assert_eq!(timings.seconds(&filtered), Some(0.5));
    assert_eq!(timings.seconds(&whole), None);
}

#[test]
fn the_timings_file_is_written_and_read_back_and_a_run_adds_to_it() {
    let runs = runs();
    let mut timings = Timings::default();
    timings.record(&runs[0], 12.25);
    timings.record(&runs[3], 1.0);
    let text = timings.text();
    let mut read = Timings::read(&text);
    assert_eq!(read, timings, "{text}");
    // A later run that ran only one executable keeps the others' times.
    read.record(&runs[0], 2.0);
    let again = Timings::read(&read.text());
    assert_eq!(again.seconds(&runs[0]), Some(2.0));
    assert_eq!(again.seconds(&runs[3]), Some(1.0));
}

#[test]
fn a_broken_timings_file_falls_back_to_name_order() {
    for broken in [
        "",
        "not json",
        "{\"shop-app test flow\": \"long\"}",
        "[1, 2]",
        "{\"shop-app test flow\": -4}",
    ] {
        let timings = Timings::read(broken);
        assert_eq!(
            order(&runs(), &timings),
            ["shop_app", "flow", "commands", "shop_model"],
            "{broken}"
        );
    }
}

/// What the stand-ins saw: how many ran at once at most, and the order
/// they started in.
#[derive(Default)]
struct Seen {
    running: AtomicUsize,
    most: AtomicUsize,
    started: Mutex<Vec<usize>>,
    events: Mutex<Vec<String>>,
}

impl Seen {
    fn start(&self, index: usize) {
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        self.started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(index);
        self.event(format!("start {index}"));
    }

    fn end(&self, index: usize) {
        self.event(format!("end {index}"));
        self.running.fetch_sub(1, Ordering::SeqCst);
    }

    fn event(&self, line: String) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
    }

    fn events(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// No report of what still runs while a test lasts.
const NEVER: Duration = Duration::MAX;

#[test]
fn the_pool_says_what_still_runs_every_interval_and_for_how_long() {
    // Item 1 ends at once; item 0 runs until two reports were made, one
    // of them after item 1 ended (for 5 s at most).
    let reports: Mutex<Vec<Vec<(usize, Duration)>>> = Mutex::default();
    let reported = || reports.lock().unwrap_or_else(PoisonError::into_inner).len();
    // How many reports there were when item 1 ended.
    let at_one_s_end = AtomicUsize::new(usize::MAX);
    let items = [0, 1];
    let mut ended = Vec::new();
    side_by_side(
        2,
        &items,
        |index| {
            if *index == 0 {
                for _ in 0..1000 {
                    let at_end = at_one_s_end.load(Ordering::SeqCst);
                    if at_end != usize::MAX && reported() > at_end && reported() >= 2 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        },
        |index, ()| {
            ended.push(index);
            if index == 1 {
                at_one_s_end.store(reported(), Ordering::SeqCst);
            }
        },
        Duration::from_millis(20),
        |running| {
            reports
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(running.to_vec());
        },
    );
    assert_eq!(ended, [1, 0]);
    let reports = reports.into_inner().unwrap_or_else(PoisonError::into_inner);
    assert!(reports.len() >= 2, "{reports:?}");
    // Only what has not ended is named, and its time grows.
    let last = reports.last().unwrap_or_else(|| panic!("no report"));
    assert_eq!(last.len(), 1, "{reports:?}");
    assert_eq!(last[0].0, 0, "{reports:?}");
    assert!(last[0].1 >= Duration::from_millis(20), "{reports:?}");
    let zeros: Vec<Duration> = reports
        .iter()
        .filter_map(|report| report.iter().find(|(index, _)| *index == 0))
        .map(|(_, running)| *running)
        .collect();
    assert_eq!(zeros.len(), reports.len(), "{reports:?}");
    assert!(
        zeros.windows(2).all(|pair| pair[0] <= pair[1]),
        "{reports:?}"
    );
}

#[test]
fn the_pool_never_runs_more_than_n_at_once_and_takes_them_in_order() {
    let items: Vec<usize> = (0..9).collect();
    let seen = Seen::default();
    let mut done = Vec::new();
    side_by_side(
        3,
        &items,
        |index| {
            seen.start(*index);
            std::thread::sleep(Duration::from_millis(20));
            seen.end(*index);
            index * 10
        },
        |index, result| done.push((index, result)),
        NEVER,
        |_| {},
    );
    assert!(seen.most.load(Ordering::SeqCst) <= 3);
    // They are taken in order: when item i starts, every earlier one was
    // taken, and at most two of them (one per other worker) have not
    // started yet.
    let started = seen
        .started
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for (position, index) in started.iter().enumerate() {
        assert!(*index <= position + 2, "{started:?}");
    }
    let mut sorted = started.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, items);
    // Every result reaches `done`, each with its item's index.
    done.sort_unstable();
    assert_eq!(done, items.iter().map(|i| (*i, i * 10)).collect::<Vec<_>>());
}

#[test]
fn the_pool_runs_n_at_once() {
    // Each waits for the other two: three must run side by side, or none
    // ends.
    let barrier = Barrier::new(3);
    let items = [0, 1, 2];
    let mut ended = 0;
    side_by_side(
        3,
        &items,
        |_| {
            barrier.wait();
        },
        |_, ()| ended += 1,
        NEVER,
        |_| {},
    );
    assert_eq!(ended, 3);
}

#[test]
fn a_pool_of_one_runs_them_one_at_a_time() {
    let items = [0, 1, 2];
    let seen = Seen::default();
    side_by_side(
        1,
        &items,
        |index| {
            seen.start(*index);
            std::thread::sleep(Duration::from_millis(5));
            seen.end(*index);
        },
        |_, ()| {},
        NEVER,
        |_| {},
    );
    assert_eq!(
        seen.events(),
        ["start 0", "end 0", "start 1", "end 1", "start 2", "end 2"]
    );
}
