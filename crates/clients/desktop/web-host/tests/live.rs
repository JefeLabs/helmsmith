//! The throughput test's data and batching, which the bare window's two
//! views share. The window itself is run by a person.

#[path = "../examples/bare/live/data.rs"]
mod data;

use std::collections::BTreeSet;
use std::time::Duration;

use data::{
    hundredths, processes, started_since, Board, Counts, Feed, Row, Source, Tick, ACTIVE_ROWS,
    LINE_POINTS, ROWS, UNSEEN,
};

fn ticks(count: usize) -> Vec<Tick> {
    Source::new(7, 1_000).take(count)
}

fn rows_of(ticks: &[Tick]) -> BTreeSet<usize> {
    ticks.iter().map(|tick| tick.row).collect()
}

#[test]
fn the_same_seed_gives_the_same_ticks_however_they_are_taken() {
    let whole = Source::new(7, 1_000).take(2_500);
    let mut source = Source::new(7, 1_000);
    let mut parts = source.take(1);
    parts.extend(source.take(1_499));
    parts.extend(source.take(1_000));
    assert_eq!(whole, parts);
    assert_ne!(whole, Source::new(8, 1_000).take(2_500));
}

#[test]
fn a_fifth_of_the_rows_changes_each_second_and_not_the_same_fifth() {
    for rate in [1_000, 5_000, 20_000] {
        let mut source = Source::new(7, rate);
        let (first, second) = (rows_of(&source.take(rate)), rows_of(&source.take(rate)));
        assert_eq!((first.len(), second.len()), (ACTIVE_ROWS, ACTIVE_ROWS));
        assert_ne!(first, second);
        assert!(first.iter().chain(&second).all(|row| *row < ROWS));
    }
}

#[test]
fn what_is_due_follows_the_clock_and_makes_up_for_a_late_look() {
    let mut source = Source::new(7, 5_000);
    assert_eq!(source.due(Duration::from_millis(8)), 40);
    source.take(40);
    assert_eq!(source.due(Duration::from_millis(8)), 0);
    assert_eq!(source.due(Duration::from_millis(100)), 460);
    assert_eq!(source.due(Duration::ZERO), 0);
}

#[test]
fn everything_since_the_last_batch_goes_in_one() {
    let made = ticks(50);
    let mut feed = Feed::new(1_000);
    assert_eq!(feed.take(), None);
    feed.add(&made[..20]);
    feed.add(&made[20..]);
    let batch = feed.take().unwrap();
    assert_eq!((batch.number, batch.ticks), (1, made));
    assert_eq!(feed.take(), None);
}

#[test]
fn a_view_that_is_behind_is_given_nothing_until_it_draws() {
    let made = ticks(1);
    let mut feed = Feed::new(1_000);
    for _ in 0..UNSEEN {
        feed.add(&made);
        assert!(feed.take().is_some());
    }
    feed.add(&made);
    feed.add(&made);
    assert_eq!(feed.take(), None);
    assert_eq!(feed.behind(), UNSEEN + 2);
    feed.drew(1);
    let batch = feed.take().unwrap();
    assert_eq!(batch.ticks.len(), 2);
    assert_eq!(feed.behind(), UNSEEN - 1 + 2);
    feed.drew(batch.number);
    assert_eq!(feed.behind(), 0);
}

#[test]
fn past_the_most_that_may_wait_the_oldest_are_dropped() {
    let made = ticks(30);
    let mut feed = Feed::new(20);
    feed.add(&made);
    assert_eq!(feed.take().unwrap().ticks, made[10..]);
    let counts = feed.counts();
    assert_eq!((counts.updates, counts.dropped), (30, 10));
}

#[test]
fn a_frame_counts_once_and_only_with_something_new() {
    let made = ticks(1);
    let mut feed = Feed::new(1_000);
    for _ in 0..3 {
        feed.add(&made);
        feed.take();
    }
    // One frame drew two batches, and was told twice.
    feed.drew(2);
    feed.drew(2);
    feed.drew(1);
    assert_eq!(feed.counts().frames, 1);
    // A batch never given is not drawn.
    feed.drew(9);
    assert_eq!((feed.counts().frames, feed.behind()), (2, 0));
    feed.add(&made);
    feed.take();
    feed.drew(4);
    assert_eq!(feed.counts().frames, 3);
}

#[test]
fn the_warm_up_is_not_counted() {
    let made = ticks(30);
    let mut feed = Feed::new(20);
    feed.add(&made);
    feed.take();
    feed.drew(1);
    feed.measure();
    assert_eq!(feed.counts(), Counts::default());
    feed.add(&made[..5]);
    assert_eq!(feed.counts().updates, 5);
}

#[test]
fn a_board_keeps_each_row_s_latest_value_and_the_line_s_latest_points() {
    let tick = |row, value, line| Tick { row, value, line };
    let mut board = Board::new();
    board.apply(&[tick(3, 100, 1), tick(4, 50, 2), tick(3, 90, 3)]);
    assert_eq!(
        board.rows()[3],
        Row {
            value: 90,
            change: -10,
            updates: 2
        }
    );
    assert_eq!(board.rows()[5], Row::default());
    assert_eq!(board.line().collect::<Vec<_>>(), [1, 2, 3]);
    let made = ticks(LINE_POINTS + 10);
    board.apply(&made);
    let kept: Vec<i64> = made[10..].iter().map(|tick| tick.line).collect();
    assert_eq!(board.line().collect::<Vec<_>>(), kept);
}

#[test]
fn hundredths_are_written_with_their_sign() {
    let written = [0, 5, 10_025, -5, -10_025].map(hundredths);
    assert_eq!(written, ["0.00", "0.05", "100.25", "-0.05", "-100.25"]);
}

#[test]
fn processes_are_read_from_what_ps_lists() {
    let listed = "  12  2048   0:01.50 /path/to/WebKit/com.apple.WebKit.WebContent\n\
                  345 4096 61:00.25 /path/to/a program\nnonsense\n\
                  6 1 1-01:00:00 /path/to/com.apple.WebKit.WebContent\n";
    let read = processes(listed);
    assert_eq!(read.len(), 3);
    assert_eq!((read[0].pid, read[0].memory_kb), (12, 2048));
    assert_eq!(read[0].busy, Duration::from_millis(1_500));
    assert_eq!(read[1].busy, Duration::from_millis(3_660_250));
    assert_eq!(read[1].program, "/path/to/a program");
    assert_eq!(read[2].busy, Duration::from_secs(90_000));
    let before = BTreeSet::from([6]);
    let started = started_since(&before, &read, "com.apple.WebKit.WebContent");
    assert_eq!(started, [&read[0]]);
}
