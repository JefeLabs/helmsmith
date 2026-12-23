//! The registry, the numbered feeds and the views, with fake sources and no
//! socket.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use helmsmith_kernel::tasks::TaskScope;
use helmsmith_live_window::{Take, Window};
use helmsmith_protocol::live::{
    LiveBatch, LiveCode, LiveData, LiveField, LiveFieldType, LivePoints, LiveReset, LiveSeries,
    LiveState, LiveSubscription, LiveWindow, OrderKey, Shape, SourceDecl,
};
use serde_json::{json, Value};

use crate::feeds::{FeedHandle, Registry, FEED_UPDATES, MAX_TRACKED_KEYS};
use crate::query::check;
use crate::source::{Entry, FeedState, FeedUpdate, Point, Source};
use crate::testing::{entries_decl, points_decl, rows_decl, FakeSource};
use crate::view::{StateSink, View};

/// A small generator with a fixed seed.
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn subscription(source: &str, fields: &[&str], window: LiveWindow) -> LiveSubscription {
    LiveSubscription {
        sub: 1,
        source: source.into(),
        fields: fields.iter().map(|f| (*f).to_string()).collect(),
        sort: None,
        filter: None,
        window,
    }
}

/// What a view gave its state sink.
type SinkCall = (LiveState, Option<LiveCode>);

fn quiet() -> StateSink {
    Arc::new(|_, _| {})
}

/// A registry of one fake source, its feed acquired, and the fake.
fn one_feed(
    decl: SourceDecl,
    first: FeedState,
    tasks: &TaskScope,
) -> (Arc<FakeSource>, FeedHandle) {
    let (fake, _updates) = FakeSource::new(decl.clone(), first);
    let source: Arc<dyn Source> = fake.clone();
    let registry = Registry::new(vec![source]);
    let handle = registry
        .acquire(&decl.id, tasks)
        .unwrap_or_else(|e| panic!("the feed starts: {e:?}"));
    (fake, handle)
}

/// Waits until the fake source has started and given its feed a sender.
async fn sender_of(fake: &FakeSource) -> crate::source::FeedSender {
    for _ in 0..5000 {
        if let Some(sender) = fake.sender() {
            return sender;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("the fake source never ran");
}

fn row(key: &str, name: &str, state: &str) -> Vec<Value> {
    vec![json!(key), json!(name), json!(state)]
}

fn entry(n: i64) -> Entry {
    Entry {
        t: n,
        values: vec![json!("agent"), json!(format!("Mercury {n}")), json!(n)],
    }
}

/// The numbers of entries in `entries`, from their last value.
fn numbers(entries: &[Vec<Value>]) -> Vec<i64> {
    entries
        .iter()
        .map(|e| e[3].as_i64().unwrap_or_else(|| panic!("a number: {e:?}")))
        .collect()
}

fn reset_entries(reset: &LiveReset) -> Vec<Vec<Value>> {
    match &reset.data {
        LiveData::Entries(entries) => entries.clone(),
        other => panic!("not entries: {other:?}"),
    }
}

#[test]
fn a_subscription_is_checked_in_order() {
    let rows = rows_decl("own:agent");
    let mut not_live = rows.clone();
    not_live.live = false;
    let ok = subscription("own:agent", &["name"], LiveWindow::Rows(10));
    assert_eq!(check(&not_live, &ok), Err(LiveCode::NotLive));
    let mut filtered = ok.clone();
    filtered.filter = Some(json!({"field": "name"}));
    filtered.window = LiveWindow::Points(10);
    assert_eq!(check(&rows, &filtered), Err(LiveCode::BadFilter));
    let mut sorted = ok.clone();
    sorted.sort = Some(vec![OrderKey {
        field: "name".into(),
        descending: true,
    }]);
    sorted.window = LiveWindow::Points(10);
    assert_eq!(check(&rows, &sorted), Err(LiveCode::BadSort));
    let mut declared = ok.clone();
    declared.sort = Some(rows.order.clone());
    assert!(check(&rows, &declared).is_ok());
    let mut shaped = ok.clone();
    shaped.window = LiveWindow::Points(10);
    shaped.fields = vec!["nothing".into()];
    assert_eq!(check(&rows, &shaped), Err(LiveCode::ShapeMismatch));
    let mut large = ok.clone();
    large.window = LiveWindow::Rows(201);
    large.fields = vec!["nothing".into()];
    assert_eq!(check(&rows, &large), Err(LiveCode::WindowTooLarge));
    let mut unknown = ok.clone();
    unknown.fields = vec!["nothing".into()];
    assert_eq!(check(&rows, &unknown), Err(LiveCode::UnknownField));
    let mut with_ref = rows.clone();
    with_ref.fields.push(LiveField {
        key: "intent".into(),
        label: "Intent".into(),
        kind: LiveFieldType::Ref,
        unit: None,
        values: Vec::new(),
        sortable: false,
    });
    let mut asks_ref = ok.clone();
    asks_ref.fields = vec!["intent".into()];
    assert_eq!(check(&with_ref, &asks_ref), Err(LiveCode::UnknownField));
    let points = points_decl("own:runtime", 9);
    let mut too_many = subscription("own:runtime", &[], LiveWindow::Seconds(60));
    too_many.fields = points.fields.iter().map(|f| f.key.clone()).collect();
    assert_eq!(check(&points, &too_many), Err(LiveCode::UnknownField));
    too_many.fields.truncate(8);
    let query = check(&points, &too_many).unwrap();
    assert_eq!(query.columns(&points).len(), 8);
    assert_eq!(query.window(), LiveWindow::Seconds(60));
    assert!(check(&rows, &ok).is_ok());
}

#[tokio::test]
async fn an_unknown_source_is_refused() {
    let tasks = TaskScope::new();
    let (fake, _updates) = FakeSource::new(rows_decl("own:agent"), FeedState::rows());
    let source: Arc<dyn Source> = fake;
    let registry = Registry::new(vec![source]);
    assert!(matches!(
        registry.acquire("own:nothing", &tasks),
        Err(LiveCode::UnknownSource)
    ));
    assert_eq!(registry.declarations()[0].id, "own:agent");
    tasks.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_feed_starts_once_and_stops_a_minute_after_its_last_handle() {
    let tasks = TaskScope::new();
    let (fake, _updates) = FakeSource::new(rows_decl("own:agent"), FeedState::rows());
    let source: Arc<dyn Source> = fake.clone();
    let registry = Registry::new(vec![source]);
    let first = registry.acquire("own:agent", &tasks).unwrap();
    let second = registry.acquire("own:agent", &tasks).unwrap();
    sender_of(&fake).await;
    assert_eq!(fake.runs(), 1);
    drop(first);
    drop(second);
    tokio::time::sleep(Duration::from_secs(59)).await;
    assert!(fake.is_running(), "still running at 59 s");
    tokio::time::sleep(Duration::from_millis(1001)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(!fake.is_running(), "stopped at 60 s");
    // A new handle starts it again.
    let _again = registry.acquire("own:agent", &tasks).unwrap();
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fake.runs(), 2);
    tasks.cancel();
}

#[tokio::test]
async fn the_reset_and_the_start_of_the_batch_are_taken_together() {
    let tasks = TaskScope::new();
    let decl = rows_decl("own:agent");
    let (fake, handle) = one_feed(decl.clone(), FeedState::rows(), &tasks);
    let out = sender_of(&fake).await;
    let query = check(
        &decl,
        &subscription("own:agent", &["name", "state"], LiveWindow::Rows(10)),
    )
    .unwrap();
    let view = View::start(query, handle, &tasks, quiet());
    view.add(1);
    assert_eq!(view.needs_reset(), vec![1]);
    out.send(FeedUpdate::Upsert(vec![row("a1", "Mercury", "idle")]));
    view.caught_up_with_feed().await;
    let reset = view.reset_for(1);
    assert_eq!(
        reset.data,
        LiveData::Rows(vec![row("a1", "Mercury", "idle")])
    );
    assert!(view.needs_reset().is_empty());
    assert_eq!(view.take(1), Take::Nothing);
    out.send(FeedUpdate::Upsert(vec![row("a2", "Venus", "idle")]));
    view.caught_up_with_feed().await;
    let Take::Batch(batch) = view.take(1) else {
        panic!("no batch");
    };
    assert_eq!(batch.rows, vec![row("a2", "Venus", "idle")]);
    assert_eq!(batch.order, Some(vec!["a1".to_string(), "a2".to_string()]));
    tasks.cancel();
}

#[tokio::test]
async fn a_row_leaving_the_window_is_gone_and_its_order_comes_with_it() {
    let tasks = TaskScope::new();
    let decl = rows_decl("own:agent");
    let (fake, handle) = one_feed(decl.clone(), FeedState::rows(), &tasks);
    let out = sender_of(&fake).await;
    out.send(FeedUpdate::Upsert(vec![
        row("a", "Ann", "working"),
        row("b", "Bob", "working"),
        row("c", "Cy", "idle"),
    ]));
    let query = check(
        &decl,
        &subscription("own:agent", &["name", "state"], LiveWindow::Rows(2)),
    )
    .unwrap();
    let view = View::start(query, handle, &tasks, quiet());
    view.add(1);
    let reset = view.reset_for(1);
    assert_eq!(reset.order, Some(vec!["a".to_string(), "b".to_string()]));
    // Cy starts working, and Ann sorts before Bob and Cy: Bob leaves.
    out.send(FeedUpdate::Upsert(vec![row("c", "Ann", "working")]));
    view.caught_up_with_feed().await;
    let Take::Batch(batch) = view.take(1) else {
        panic!("no batch");
    };
    assert_eq!(batch.gone, vec!["b".to_string()]);
    assert_eq!(batch.rows, vec![row("c", "Ann", "working")]);
    assert_eq!(batch.order, Some(vec!["a".to_string(), "c".to_string()]));
    tasks.cancel();
}

#[tokio::test]
async fn a_rows_feed_forgets_only_keys_outside_every_window() {
    let tasks = TaskScope::new();
    let decl = rows_decl("own:agent");
    let (fake, handle) = one_feed(decl.clone(), FeedState::rows(), &tasks);
    let out = sender_of(&fake).await;
    out.send(FeedUpdate::Upsert(vec![
        row("k0", "a0", "working"),
        row("k1", "a1", "working"),
    ]));
    let query = check(
        &decl,
        &subscription("own:agent", &["name"], LiveWindow::Rows(2)),
    )
    .unwrap();
    let mut updates = handle.subscribe();
    let view = View::start(query, handle.clone(), &tasks, quiet());
    view.add(1);
    view.caught_up_with_feed().await;
    for i in 2..=MAX_TRACKED_KEYS {
        out.send(FeedUpdate::Upsert(vec![row(
            &format!("k{i}"),
            &format!("z{i}"),
            "idle",
        )]));
    }
    let (state, _) = handle.snapshot();
    let FeedState::Rows(rows) = state else {
        panic!("not rows");
    };
    assert_eq!(rows.len(), MAX_TRACKED_KEYS);
    assert!(rows.contains_key("k0") && rows.contains_key("k1"));
    assert!(!rows.contains_key("k2"));
    let mut removed = Vec::new();
    loop {
        match updates.try_recv() {
            Ok(numbered) => {
                if let FeedUpdate::Remove(keys) = numbered.update {
                    removed.extend(keys);
                }
            }
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => break,
        }
    }
    assert_eq!(removed, vec!["k2".to_string()]);
    tasks.cancel();
}

/// Drains what `view` has for sub 1 into `seen`: a reset when it needs one
/// (the run starts again from it), else its batch. Checks each number comes
/// at most once and, after a reset, with no gap but the entries a batch
/// counts as skipped.
fn drain(view: &View, seen: &mut Vec<i64>, resets: &mut usize) {
    if view.needs_reset().contains(&1) {
        let got = numbers(&reset_entries(&view.reset_for(1)));
        assert!(
            got.windows(2).all(|w| w[1] == w[0] + 1),
            "a reset with a gap: {got:?}"
        );
        *seen = got;
        *resets += 1;
        return;
    }
    match view.take(1) {
        Take::Batch(batch) => {
            // Entries dropped while waiting are counted: the batch starts
            // that many past the last one seen.
            let mut skipped = i64::try_from(batch.skipped).unwrap_or(i64::MAX);
            for n in numbers(&batch.entries) {
                if let Some(last) = seen.last() {
                    assert_eq!(n, last + 1 + skipped, "after {last}");
                }
                skipped = 0;
                seen.push(n);
            }
        }
        Take::NeedsReset => panic!("needs_reset() did not say so"),
        Take::Nothing => {}
    }
}

#[tokio::test]
async fn a_lag_and_a_replace_racing_never_duplicate_an_entry() {
    let tasks = TaskScope::new();
    let decl = entries_decl("own:activity");
    let (fake, handle) = one_feed(decl.clone(), FeedState::entries(), &tasks);
    let out = sender_of(&fake).await;
    let fields = ["kind", "subject", "text"];
    let query = check(
        &decl,
        &subscription("own:activity", &fields, LiveWindow::Entries(500)),
    )
    .unwrap();
    let view = View::start(query, handle, &tasks, quiet());
    view.add(1);
    let mut rng = Seeded(0x1a6);
    let mut tail: VecDeque<Entry> = VecDeque::new();
    let mut seen = Vec::new();
    let mut resets = 0;
    let mut n = 0_i64;
    for round in 0..12 {
        // Every third round the view's task is held back past the feed's
        // buffer, so it meets a lag.
        let held = round % 3 == 1;
        view.hold_back(held);
        let count = if held { FEED_UPDATES + 300 } else { 400 };
        for _ in 0..count {
            out.send(FeedUpdate::Entries(vec![entry(n)]));
            tail.push_back(entry(n));
            if tail.len() > 500 {
                tail.pop_front();
            }
            n += 1;
            if rng.below(97) == 0 {
                out.replace(FeedState::Entries(tail.clone()));
            }
            if !held && rng.below(50) == 0 {
                view.caught_up_with_feed().await;
                drain(&view, &mut seen, &mut resets);
            }
        }
        view.hold_back(false);
        view.caught_up_with_feed().await;
        drain(&view, &mut seen, &mut resets);
        drain(&view, &mut seen, &mut resets);
    }
    view.caught_up_with_feed().await;
    for _ in 0..4 {
        drain(&view, &mut seen, &mut resets);
    }
    assert_eq!(seen.last(), Some(&(n - 1)));
    assert!(resets >= 4, "{resets} resets");
    tasks.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_view_made_mid_stream_sees_each_entry_once() {
    let tasks = TaskScope::new();
    let decl = entries_decl("own:activity");
    let (fake, handle) = one_feed(decl.clone(), FeedState::entries(), &tasks);
    let out = sender_of(&fake).await;
    let fields = ["kind", "subject", "text"];
    let query = check(
        &decl,
        &subscription("own:activity", &fields, LiveWindow::Entries(500)),
    )
    .unwrap();
    let first = View::start(query.clone(), handle.clone(), &tasks, quiet());
    first.add(1);
    let sending = {
        let out = out.clone();
        tokio::spawn(async move {
            for n in 0..3000 {
                out.send(FeedUpdate::Entries(vec![entry(n)]));
                if n % 10 == 0 {
                    tokio::time::sleep(Duration::from_micros(50)).await;
                }
            }
        })
    };
    tokio::time::sleep(Duration::from_millis(5)).await;
    let second = View::start(query, handle, &tasks, quiet());
    second.add(1);
    let mut seen = Vec::new();
    let mut resets = 0;
    while !sending.is_finished() {
        drain(&second, &mut seen, &mut resets);
        tokio::task::yield_now().await;
    }
    second.caught_up_with_feed().await;
    for _ in 0..4 {
        drain(&second, &mut seen, &mut resets);
    }
    assert_eq!(seen.last(), Some(&2999));
    tasks.cancel();
}

fn one_point(t: i64, values: &[f64]) -> LiveBatch {
    let mut batch = LiveBatch::empty(1);
    batch.points = Some(LivePoints {
        t: vec![t],
        series: values
            .iter()
            .map(|v| LiveSeries {
                lo: vec![Some(*v)],
                hi: vec![Some(*v)],
            })
            .collect(),
    });
    batch
}

#[tokio::test]
async fn a_view_fed_one_by_one_and_a_mirror_fed_in_batches_agree() {
    let tasks = TaskScope::new();
    let decl = points_decl("own:runtime", 3);
    let (fake, handle) = one_feed(decl.clone(), FeedState::points(), &tasks);
    let out = sender_of(&fake).await;
    let asked = subscription("own:runtime", &["s0", "s2"], LiveWindow::Seconds(3600));
    let query = check(&decl, &asked).unwrap();
    let mut mirror = Window::new(query.columns(&decl), LiveWindow::Seconds(3600));
    let view = View::start(query, handle, &tasks, quiet());
    view.add(1);
    let mut rng = Seeded(0x9e3);
    let mut waiting: Vec<(i64, [f64; 3])> = Vec::new();
    for i in 0..20_000_i64 {
        let values = [(i % 31) as f64, -1.0, (i % 7) as f64 / 3.0];
        out.send(FeedUpdate::Point(Point {
            t: 1_700_000_000_000 + i,
            values: values.iter().map(|v| Some(*v)).collect(),
        }));
        waiting.push((1_700_000_000_000 + i, values));
        if rng.below(300) == 0 {
            for (t, v) in waiting.drain(..) {
                mirror.apply_batch(&one_point(t, &[v[0], v[2]]));
            }
        }
        if i % 500 == 0 {
            view.caught_up_with_feed().await;
        }
    }
    for (t, v) in waiting.drain(..) {
        mirror.apply_batch(&one_point(t, &[v[0], v[2]]));
    }
    view.caught_up_with_feed().await;
    assert_eq!(view.reset_for(1), mirror.reset(1));
    tasks.cancel();
}

/// A rows source of twelve text fields, ordered by the first.
fn wide_decl() -> SourceDecl {
    let mut decl = rows_decl("own:wide");
    decl.fields = (0..12)
        .map(|i| LiveField {
            key: format!("f{i:02}"),
            label: format!("F{i}"),
            kind: LiveFieldType::Text,
            unit: None,
            values: Vec::new(),
            sortable: true,
        })
        .collect();
    decl.order = vec![OrderKey {
        field: "f00".into(),
        descending: false,
    }];
    decl
}

fn wide_row(key: &str, first: &str, cell: &str) -> Vec<Value> {
    let mut row = vec![json!(key), json!(first)];
    row.extend((1..12).map(|_| json!(cell)));
    row
}

#[tokio::test]
async fn a_cut_reset_turns_later_moves_into_resets() {
    let tasks = TaskScope::new();
    let decl = wide_decl();
    let (fake, handle) = one_feed(decl.clone(), FeedState::rows(), &tasks);
    let out = sender_of(&fake).await;
    let cell = "€".repeat(256);
    out.send(FeedUpdate::Upsert(
        (0..200)
            .map(|i| wide_row(&format!("k{i:03}"), &format!("{i:03}{cell}"), &cell))
            .collect(),
    ));
    let fields: Vec<String> = decl.fields.iter().map(|f| f.key.clone()).collect();
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    let query = check(
        &decl,
        &subscription("own:wide", &fields, LiveWindow::Rows(200)),
    )
    .unwrap();
    let view = View::start(query, handle, &tasks, quiet());
    view.add(1);
    let reset = view.reset_for(1);
    assert!(reset.cut);
    let LiveData::Rows(sent) = &reset.data else {
        panic!("not rows");
    };
    assert!(sent.len() < 200);
    // A change to a row already sent, that keeps its place, is a batch.
    out.send(FeedUpdate::Upsert(vec![wide_row(
        "k000",
        &format!("000{cell}"),
        "changed",
    )]));
    view.caught_up_with_feed().await;
    let Take::Batch(batch) = view.take(1) else {
        panic!("no batch");
    };
    assert_eq!(batch.rows.len(), 1);
    assert_eq!(batch.order, None);
    // A row from past the cut that moves into what was sent needs a reset.
    out.send(FeedUpdate::Upsert(vec![wide_row("k199", "", &cell)]));
    view.caught_up_with_feed().await;
    assert_eq!(view.take(1), Take::NeedsReset);
    assert_eq!(view.needs_reset(), vec![1]);
    tasks.cancel();
}

#[tokio::test]
async fn a_pause_and_a_resume_reach_the_state_sink_and_a_resume_needs_a_reset() {
    let tasks = TaskScope::new();
    let decl = entries_decl("own:activity");
    let (fake, handle) = one_feed(decl.clone(), FeedState::entries(), &tasks);
    let out = sender_of(&fake).await;
    let states: Arc<Mutex<Vec<SinkCall>>> = Arc::default();
    let sink: StateSink = {
        let states = states.clone();
        Arc::new(move |state, code| states.lock().unwrap().push((state, code)))
    };
    let query = check(
        &decl,
        &subscription("own:activity", &["text"], LiveWindow::Entries(10)),
    )
    .unwrap();
    let view = View::start(query, handle, &tasks, sink);
    view.add(1);
    view.reset_for(1);
    out.send(FeedUpdate::Paused);
    out.send(FeedUpdate::Resumed);
    view.caught_up_with_feed().await;
    assert_eq!(
        *states.lock().unwrap(),
        vec![
            (LiveState::Stale, Some(LiveCode::SourcePaused)),
            (LiveState::Live, None)
        ]
    );
    assert_eq!(view.needs_reset(), vec![1]);
    assert!(view.remove(1));
    tasks.cancel();
}

#[test]
fn the_test_declarations_have_their_shapes() {
    assert_eq!(rows_decl("own:a").shape, Shape::Rows);
    assert_eq!(points_decl("own:b", 2).fields.len(), 2);
    assert_eq!(entries_decl("own:c").shape, Shape::Entries);
}
