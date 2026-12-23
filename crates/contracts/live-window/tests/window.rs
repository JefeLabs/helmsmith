//! The window rule and the waiting batch, as the daemon and the client both
//! apply them.

use std::cmp::Ordering;

use helmsmith_live_window::{
    batch_bytes, bucket_width, clean_number, clean_text, clean_value, compare, reset_bytes, thin,
    Pending, Take, Window, MAX_WAITING_ENTRIES,
};
use helmsmith_protocol::live::{
    EnumValue, LiveBatch, LiveColumn, LiveData, LiveField, LiveFieldType, LivePoints, LiveReset,
    LiveSeries, LiveServerFrame, LiveWindow, OrderKey, MAX_BATCH_BYTES, MAX_RESET_BYTES,
};
use serde_json::{json, Value};

/// A small generator with a fixed seed, so a "random" run is the same each time.
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn text_column(key: &str) -> LiveColumn {
    LiveColumn {
        key: key.into(),
        label: key.into(),
        kind: LiveFieldType::Text,
        unit: None,
        values: Vec::new(),
    }
}

fn number_column(key: &str) -> LiveColumn {
    LiveColumn {
        key: key.into(),
        label: key.into(),
        kind: LiveFieldType::Number,
        unit: None,
        values: Vec::new(),
    }
}

fn state_values() -> Vec<EnumValue> {
    ["working", "idle"]
        .into_iter()
        .map(|v| EnumValue {
            value: v.into(),
            label: v.into(),
            tone: None,
        })
        .collect()
}

fn rows_columns() -> Vec<LiveColumn> {
    vec![
        text_column("name"),
        LiveColumn {
            key: "state".into(),
            label: "State".into(),
            kind: LiveFieldType::Enum,
            unit: None,
            values: state_values(),
        },
    ]
}

fn rows_reset(rows: Vec<Vec<Value>>) -> LiveReset {
    let order = rows
        .iter()
        .map(|r| r[0].as_str().unwrap_or_default().to_string())
        .collect();
    LiveReset {
        sub: 1,
        columns: rows_columns(),
        data: LiveData::Rows(rows),
        order: Some(order),
        thinned: false,
        cut: false,
    }
}

fn frame_bytes(reset: &LiveReset) -> usize {
    serde_json::to_vec(&LiveServerFrame::Reset(reset.clone()))
        .unwrap_or_else(|e| panic!("a reset encodes: {e}"))
        .len()
}

fn points_batch(points: &[(i64, f64)], series: usize) -> LiveBatch {
    let mut batch = LiveBatch::empty(1);
    batch.points = Some(LivePoints {
        t: points.iter().map(|p| p.0).collect(),
        series: (0..series)
            .map(|_| LiveSeries {
                lo: points.iter().map(|p| Some(p.1)).collect(),
                hi: points.iter().map(|p| Some(p.1)).collect(),
            })
            .collect(),
    });
    batch
}

fn points_of(reset: &LiveReset) -> &LivePoints {
    match &reset.data {
        LiveData::Points(points) => points,
        other => panic!("not points: {other:?}"),
    }
}

#[test]
fn text_is_cut_then_stripped() {
    assert_eq!(clean_text(&"a\u{7}".repeat(300)), "a".repeat(128));
    assert_eq!(clean_text("Mercury\r\n"), "Mercury");
    assert_eq!(clean_value(json!("a\u{0}b")), json!("ab"));
    assert_eq!(clean_value(json!(3)), json!(3));
    assert_eq!(clean_number(f64::NAN), None);
    assert_eq!(clean_number(f64::INFINITY), None);
    assert_eq!(clean_number(f64::NEG_INFINITY), None);
    assert_eq!(clean_number(2.0), Some(2.0));
}

#[test]
fn rows_follow_the_order_and_never_pass_the_limit() {
    let mut w = Window::new(rows_columns(), LiveWindow::Rows(2));
    w.apply_reset(&rows_reset(vec![
        vec![json!("a"), json!("Ann"), json!("working")],
        vec![json!("b"), json!("Bob"), json!("idle")],
    ]));
    let mut batch = LiveBatch::empty(1);
    batch.gone = vec!["a".into()];
    batch.rows = vec![vec![json!("c"), json!("Cy"), json!("idle")]];
    batch.order = Some(vec!["b".into(), "c".into()]);
    w.apply_batch(&batch);
    let reset = w.reset(1);
    assert_eq!(reset.order, Some(vec!["b".to_string(), "c".to_string()]));
    let LiveData::Rows(rows) = &reset.data else {
        panic!("not rows");
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0], json!("b"));
    assert_eq!(rows[1], vec![json!("c"), json!("Cy"), json!("idle")]);
    assert!(!reset.cut);
}

#[test]
fn an_order_naming_a_row_not_held_ignores_it() {
    let mut w = Window::new(rows_columns(), LiveWindow::Rows(5));
    w.apply_reset(&rows_reset(vec![vec![
        json!("a"),
        json!("Ann"),
        json!("working"),
    ]]));
    let mut batch = LiveBatch::empty(1);
    batch.order = Some(vec!["a".into(), "x".into()]);
    w.apply_batch(&batch);
    assert_eq!(w.reset(1).order, Some(vec!["a".to_string()]));
}

#[test]
fn a_rows_reset_too_large_is_cut_and_says_so() {
    let columns: Vec<LiveColumn> = (0..12).map(|i| text_column(&format!("f{i}"))).collect();
    let cell = "€".repeat(256);
    let rows: Vec<Vec<Value>> = (0..200)
        .map(|i| {
            let mut row = vec![json!(format!("k{i:03}"))];
            row.extend((0..12).map(|_| json!(cell)));
            row
        })
        .collect();
    let mut w = Window::new(columns.clone(), LiveWindow::Rows(200));
    w.apply_reset(&LiveReset {
        sub: 1,
        columns,
        order: Some(rows.iter().map(|r| r[0].as_str().unwrap().into()).collect()),
        data: LiveData::Rows(rows),
        thinned: false,
        cut: false,
    });
    let reset = w.reset(1);
    assert!(
        frame_bytes(&reset) <= MAX_RESET_BYTES,
        "{}",
        frame_bytes(&reset)
    );
    assert!(reset.cut);
    let LiveData::Rows(sent) = &reset.data else {
        panic!("not rows");
    };
    assert!(!sent.is_empty() && sent.len() < 200, "{}", sent.len());
    for row in sent {
        assert_eq!(row.len(), 13);
        assert!(row[1..].iter().all(|v| v == &json!(cell)));
    }
    assert_eq!(reset.order.as_ref().map(Vec::len), Some(sent.len()));
    assert_eq!(w.len(), 200, "the window itself is unchanged");
}

#[test]
fn a_full_points_reset_fits_in_one_frame() {
    let columns: Vec<LiveColumn> = (0..8).map(|i| number_column(&format!("s{i}"))).collect();
    let mut w = Window::new(columns, LiveWindow::Points(5000));
    let points: Vec<(i64, f64)> = (0..5000).map(|i| (i * 1000, 1.0 / 3.0)).collect();
    w.apply_batch(&points_batch(&points, 8));
    let reset = w.reset(1);
    assert!(
        frame_bytes(&reset) <= MAX_RESET_BYTES,
        "{}",
        frame_bytes(&reset)
    );
    assert!(reset.thinned);
    assert_eq!(w.len(), 5000);
    let p = points_of(&reset);
    assert!(p.series.iter().all(|s| s.lo.len() == p.t.len()));
}

#[test]
fn compare_puts_enum_values_in_their_declared_order_then_names() {
    let fields = vec![
        LiveField {
            key: "name".into(),
            label: "Name".into(),
            kind: LiveFieldType::Text,
            unit: None,
            values: Vec::new(),
            sortable: true,
        },
        LiveField {
            key: "state".into(),
            label: "State".into(),
            kind: LiveFieldType::Enum,
            unit: None,
            values: state_values(),
            sortable: true,
        },
    ];
    let order = vec![
        OrderKey {
            field: "state".into(),
            descending: false,
        },
        OrderKey {
            field: "name".into(),
            descending: false,
        },
    ];
    let row = |key: &str, name: Value, state: &str| vec![json!(key), name, json!(state)];
    let idle_ann = row("1", json!("Ann"), "idle");
    let working_zed = row("2", json!("Zed"), "working");
    let working_bob = row("3", json!("Bob"), "working");
    let working_none = row("4", Value::Null, "working");
    let mut rows = vec![
        idle_ann.clone(),
        working_none.clone(),
        working_zed.clone(),
        working_bob.clone(),
    ];
    rows.sort_by(|a, b| compare(&fields, &order, a, b));
    assert_eq!(rows, vec![working_bob, working_zed, working_none, idle_ann]);
    // Equal values fall back to the key.
    let a = row("a", json!("Same"), "idle");
    let b = row("b", json!("Same"), "idle");
    assert_eq!(compare(&fields, &order, &a, &b), Ordering::Less);
}

#[test]
fn a_seconds_window_is_held_at_its_buckets_whatever_the_arrival() {
    let columns = vec![number_column("cpu"), number_column("memory")];
    let points: Vec<(i64, f64)> = (0..20_000)
        .map(|i| (1_700_000_000_000 + i, (i % 97) as f64))
        .collect();
    let mut one_by_one = Window::new(columns.clone(), LiveWindow::Seconds(3600));
    for p in &points {
        one_by_one.apply_batch(&points_batch(std::slice::from_ref(p), 2));
    }
    let mut batched = Window::new(columns, LiveWindow::Seconds(3600));
    let mut rng = Seeded(0x5eed);
    let mut at = 0;
    while at < points.len() {
        let n = (1 + rng.below(700) as usize).min(points.len() - at);
        batched.apply_batch(&points_batch(&points[at..at + n], 2));
        at += n;
    }
    let reset = one_by_one.reset(1);
    assert_eq!(reset, batched.reset(1));
    let p = points_of(&reset);
    assert!(!p.t.is_empty());
    for s in &p.series {
        assert!(s.lo.len() <= 5000 && s.hi.len() <= 5000);
    }
    assert!(reset.thinned);
}

#[test]
fn the_bucket_width_follows_the_window() {
    assert_eq!(bucket_width(LiveWindow::Seconds(3600)), 1440);
    assert_eq!(bucket_width(LiveWindow::Seconds(1)), 1);
    assert_eq!(bucket_width(LiveWindow::Points(5000)), 1);
}

#[test]
fn thinning_keeps_the_low_and_the_high() {
    let mut points = LivePoints {
        t: (0..10).collect(),
        series: vec![LiveSeries {
            lo: (0..10).map(|i| Some(f64::from(i))).collect(),
            hi: (0..10).map(|i| Some(f64::from(i))).collect(),
        }],
    };
    assert!(thin(&mut points, 16));
    assert_eq!(points.t, vec![0]);
    assert_eq!(points.series[0].lo, vec![Some(0.0)]);
    assert_eq!(points.series[0].hi, vec![Some(9.0)]);
}

#[test]
fn thinning_is_the_same_whatever_the_order_and_a_null_is_no_low() {
    let mut a = LivePoints {
        t: vec![5, 1, 3],
        series: vec![LiveSeries {
            lo: vec![Some(2.0), None, Some(7.0)],
            hi: vec![Some(2.0), None, Some(7.0)],
        }],
    };
    let mut b = LivePoints {
        t: vec![3, 5, 1],
        series: vec![LiveSeries {
            lo: vec![Some(7.0), Some(2.0), None],
            hi: vec![Some(7.0), Some(2.0), None],
        }],
    };
    thin(&mut a, 4);
    thin(&mut b, 4);
    assert_eq!(a, b);
    assert_eq!(a.t, vec![0, 4]);
    assert_eq!(a.series[0].lo, vec![Some(7.0), Some(2.0)]);
}

fn big_row(key: &str, tag: &str) -> Vec<Value> {
    vec![
        json!(key),
        json!(format!("{tag}{}", "x".repeat(2048))),
        json!("idle"),
    ]
}

#[test]
fn pending_rows_with_an_order_past_the_limit_need_a_reset() {
    let mut pending = Pending::new(LiveWindow::Rows(200));
    let mut batch = LiveBatch::empty(1);
    batch.rows = (0..200).map(|i| big_row(&format!("k{i}"), "")).collect();
    batch.order = Some((0..200).map(|i| format!("k{i}")).collect());
    pending.merge(batch);
    assert_eq!(pending.take(1), Take::NeedsReset);
    assert!(pending.is_empty());
}

#[test]
fn pending_rows_without_an_order_send_what_fits_and_keep_the_rest() {
    let mut pending = Pending::new(LiveWindow::Rows(200));
    let mut batch = LiveBatch::empty(1);
    batch.rows = (0..60)
        .map(|i| big_row(&format!("k{i:02}"), "old"))
        .collect();
    pending.merge(batch);
    let Take::Batch(first) = pending.take(7) else {
        panic!("no first batch");
    };
    assert_eq!(first.sub, 7);
    let first_bytes = serde_json::to_vec(&LiveServerFrame::Batch(first.clone()))
        .unwrap()
        .len();
    assert!(first_bytes <= MAX_BATCH_BYTES, "{first_bytes}");
    assert!(first.rows.len() < 60);
    let changed = format!("k{:02}", first.rows.len() + 1);
    let mut again = LiveBatch::empty(1);
    again.rows = vec![big_row(&changed, "new")];
    pending.merge(again);
    let Take::Batch(second) = pending.take(7) else {
        panic!("no second batch");
    };
    assert_eq!(first.rows.len() + second.rows.len(), 60);
    let sent: Vec<&Value> = first
        .rows
        .iter()
        .chain(&second.rows)
        .map(|r| &r[0])
        .collect();
    assert_eq!(sent.iter().filter(|k| **k == &json!(changed)).count(), 1);
    let newer = second.rows.iter().find(|r| r[0] == json!(changed)).unwrap();
    assert!(newer[1].as_str().unwrap().starts_with("new"));
    assert_eq!(pending.take(7), Take::Nothing);
}

#[test]
fn pending_points_never_grow_past_their_bound() {
    let mut pending = Pending::new(LiveWindow::Seconds(600));
    let mut t = 1_700_000_000_000_i64;
    for _ in 0..200 {
        let points: Vec<(i64, f64)> = (0..1000)
            .map(|i| {
                t += 1;
                (t, 1.0 / f64::from(i + 3))
            })
            .collect();
        pending.merge(points_batch(&points, 3));
        assert!(
            pending.waiting_bytes() <= MAX_BATCH_BYTES,
            "{}",
            pending.waiting_bytes()
        );
    }
    let Take::Batch(batch) = pending.take(1) else {
        panic!("no batch");
    };
    assert!(batch.thinned);
    let bytes = serde_json::to_vec(&LiveServerFrame::Batch(batch.clone()))
        .unwrap()
        .len();
    assert!(bytes <= MAX_BATCH_BYTES, "{bytes}");
    assert!(pending.is_empty());
}

#[test]
fn pending_entries_past_two_hundred_count_the_skipped() {
    let mut pending = Pending::new(LiveWindow::Entries(500));
    let mut batch = LiveBatch::empty(1);
    batch.entries = (0..250)
        .map(|i| vec![json!(i), json!("agent"), json!("Mercury"), json!("started")])
        .collect();
    pending.merge(batch);
    let Take::Batch(taken) = pending.take(1) else {
        panic!("no batch");
    };
    assert!(taken.entries.len() <= MAX_WAITING_ENTRIES);
    assert_eq!(taken.skipped, 50);
    // The newest are kept.
    assert_eq!(taken.entries.last().unwrap()[0], json!(249));
    assert_eq!(taken.entries[0][0], json!(50));
}

#[test]
fn a_marked_pending_ignores_batches_until_cleared() {
    let mut pending = Pending::new(LiveWindow::Entries(500));
    pending.mark_needs_reset();
    let mut batch = LiveBatch::empty(1);
    batch.entries = vec![vec![
        json!(1),
        json!("agent"),
        json!("Mercury"),
        json!("started"),
    ]];
    pending.merge(batch.clone());
    assert!(pending.is_empty());
    assert_eq!(pending.take(1), Take::NeedsReset);
    assert_eq!(pending.take(1), Take::NeedsReset);
    pending.clear();
    assert_eq!(pending.take(1), Take::Nothing);
    pending.merge(batch);
    assert!(matches!(pending.take(1), Take::Batch(b) if b.entries.len() == 1));
}

#[test]
fn an_entries_window_keeps_the_newest_and_a_large_reset_is_cut() {
    let columns = vec![
        text_column("kind"),
        text_column("subject"),
        text_column("text"),
    ];
    let mut w = Window::new(columns, LiveWindow::Entries(500));
    let cell = "€".repeat(256);
    let mut batch = LiveBatch::empty(1);
    batch.entries = (0..600)
        .map(|i| vec![json!(i), json!(cell), json!(cell), json!(cell)])
        .collect();
    w.apply_batch(&batch);
    assert_eq!(w.len(), 500);
    let reset = w.reset(1);
    assert!(frame_bytes(&reset) <= MAX_RESET_BYTES);
    assert!(reset.cut);
    let LiveData::Entries(entries) = &reset.data else {
        panic!("not entries");
    };
    assert_eq!(entries.last().unwrap()[0], json!(599));
}

#[test]
fn a_frame_is_measured_as_it_is_written() {
    let reset = rows_reset(vec![vec![json!("a"), json!("Ann €"), json!("idle")]]);
    assert_eq!(reset_bytes(&reset), frame_bytes(&reset));
    let mut batch = points_batch(&[(5, 0.1), (6, f64::from(u32::MAX))], 2);
    batch.skipped = 4;
    batch.thinned = true;
    assert_eq!(
        batch_bytes(&batch),
        serde_json::to_vec(&LiveServerFrame::Batch(batch.clone()))
            .unwrap()
            .len()
    );
}
