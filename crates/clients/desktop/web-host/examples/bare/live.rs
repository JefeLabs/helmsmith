//! The throughput test: the same made-up ticks streamed into a web page and
//! into a native view, side by side, and what each one drew and cost.
//!
//! The page gets its ticks as a document tab gets its document: made here,
//! and pushed to the page by a script. Both views are given a batch every
//! few milliseconds, draw at most once a frame, and say which batch a frame
//! held.

#[path = "live/data.rs"]
mod data;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc::{unbounded, UnboundedReceiver};
use futures::StreamExt as _;
use gpui_kit::component::chart::LineChart;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, size, App, AppContext as _, AsyncWindowContext, Bounds, Context, Entity, IntoElement,
    ParentElement as _, QuitMode, Render, SharedString, Styled as _, TitlebarOptions, WeakEntity,
    Window, WindowBounds, WindowOptions,
};
use helmsmith_web_host::embed::{embed, page_builder, EmbeddedPage};
use serde_json::{json, Value};
use wry::NewWindowResponse;

use data::{hundredths, processes, started_since, Batch, Board, Feed, Process, Source, ROWS};

const PAGE: &str = "helmsmith://app/live.html";
const SEED: u64 = 432;
/// How long both views run before anything is counted.
const WARM_UP: Duration = Duration::from_secs(5);
/// How long is counted.
const MEASURED: Duration = Duration::from_secs(30);
/// How often new ticks are handed over: more often than a frame is drawn.
const EVERY: Duration = Duration::from_millis(8);
/// How long the page may take to load.
const PATIENCE: Duration = Duration::from_secs(20);

/// Which views run. One alone is what tells its cost: the app's own
/// processor time is one number for both.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    Both,
    Web,
    Native,
}

impl Sides {
    fn has(self, side: Sides) -> bool {
        self == Sides::Both || self == side
    }
}

/// Runs the test at `rate` ticks a second, prints a line of JSON for each
/// view, and ends.
pub fn run(rate: usize, sides: Sides) {
    let pages = helmsmith_test_support::repo_root()
        .join("web")
        .join("live/dist");
    if sides.has(Sides::Web) && !pages.join("live.html").is_file() {
        eprintln!("Build the page first: npm run build:live in web/.");
        std::process::exit(1);
    }
    let before: BTreeSet<u32> = list_processes().iter().map(|process| process.pid).collect();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(780.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some(format!("Throughput: {rate} updates a second").into()),
                    ..TitlebarOptions::default()
                }),
                ..WindowOptions::default()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Live::new(rate, sides, pages, before, window, cx))
            });
            if let Err(e) = opened {
                eprintln!("the window could not be opened: {e:#}");
                cx.quit();
                return;
            }
            cx.activate(true);
        });
}

/// The page's side: what it is still to draw, and whether it has loaded.
struct Web {
    page: EmbeddedPage,
    feed: Feed,
    ready: bool,
}

impl Web {
    /// Builds the page, and gives what it posts.
    fn new(
        pages: PathBuf,
        most: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui_kit::Result<(Self, UnboundedReceiver<String>)> {
        let (said, messages) = unbounded();
        let builder = page_builder(Arc::from(pages))
            .with_url(PAGE)
            .with_navigation_handler(|url| url == PAGE)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |message| {
                // Nothing receives it once the window has gone.
                let _ = said.unbounded_send(message.into_body());
            });
        let background = cx.theme().background;
        let web = Self {
            page: embed(builder, background, window, cx)?,
            feed: Feed::new(most),
            ready: false,
        };
        Ok((web, messages))
    }

    fn take(&mut self, message: &str) {
        let Ok(message) = serde_json::from_str::<Value>(message) else {
            return;
        };
        match message["kind"].as_str() {
            Some("ready") => self.ready = true,
            Some("drew") => self.feed.drew(message["batch"].as_u64().unwrap_or(0)),
            _ => {}
        }
    }

    fn push(&mut self) {
        if let Some(batch) = self.feed.take() {
            self.page.eval(&script(&batch));
        }
    }
}

/// Pushes `batch` to the page as an event, as a document is pushed.
fn script(batch: &Batch) -> String {
    let ticks: Vec<(usize, i64, i64)> = batch
        .ticks
        .iter()
        .map(|tick| (tick.row, tick.value, tick.line))
        .collect();
    let data = json!({ "batch": batch.number, "ticks": ticks });
    let event = json!({ "type": "live", "data": data });
    format!("window.__helmsmithOnEvent({event});")
}

/// The native table's rows, and the line's points beside them.
struct Rows(Board);

const COLUMNS: [&str; 4] = ["Name", "Last", "Change", "Updates"];

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        ROWS
    }

    fn column(&self, at: usize, _: &App) -> Column {
        Column::new(COLUMNS[at], COLUMNS[at]).width(px(140.))
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let values = self.0.rows()[row];
        match column {
            0 => format!("Row {}", row + 1),
            1 => hundredths(values.value),
            2 => hundredths(values.change),
            _ => values.updates.to_string(),
        }
    }
}

/// The native side: the toolkit's own line chart and table.
struct Native {
    feed: Feed,
    /// The latest batch the board holds, which the next frame draws.
    held: u64,
    table: Entity<TableState<Rows>>,
}

impl Native {
    fn new(most: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            feed: Feed::new(most),
            held: 0,
            table: cx.new(|cx| TableState::new(Rows(Board::new()), window, cx)),
        }
    }

    fn push(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = self.feed.take() else {
            return;
        };
        self.held = batch.number;
        self.table.update(cx, |table, cx| {
            table.delegate_mut().0.apply(&batch.ticks);
            cx.notify();
        });
        cx.notify();
    }
}

/// A point of the native line. The chart asks each for a name, which nothing
/// shows.
#[derive(Clone, Copy)]
struct Point(f64);

impl Render for Native {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.feed.drew(self.held);
        let board = &self.table.read(cx).delegate().0;
        let points: Vec<Point> = board.line().map(|at| Point(at as f64 / 100.0)).collect();
        let (low, high) = points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                (low.min(point.0), high.max(point.0))
            });
        let chart = LineChart::new(points)
            .x(|_| SharedString::default())
            .y(|point| point.0)
            // A line that never moved still needs a height to be drawn in.
            .y_domain(low, if high > low { high } else { low + 1.0 })
            .y_axis(true)
            .x_axis(false)
            .linear()
            .interactive(false)
            .appear(false);
        v_flex()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .h(px(260.))
                    .w_full()
                    .when(low.is_finite(), |frame| frame.child(chart)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.table).bordered(false)),
            )
    }
}

struct Live {
    rate: usize,
    sides: Sides,
    source: Source,
    /// When the ticks began: once every view can take them.
    began: Option<Instant>,
    web: Option<Web>,
    native: Option<Entity<Native>>,
}

impl Live {
    fn new(
        rate: usize,
        sides: Sides,
        pages: PathBuf,
        before: BTreeSet<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // A view may fall one second behind; past that it drops.
        let most = rate;
        let mut web = None;
        if sides.has(Sides::Web) {
            match Web::new(pages, most, window, cx) {
                Ok((side, messages)) => {
                    web = Some(side);
                    listen(messages, window, cx);
                }
                Err(e) => stop(&format!("the page could not be built: {e:#}")),
            }
        }
        let native = sides
            .has(Sides::Native)
            .then(|| cx.new(|cx| Native::new(most, window, cx)));
        cx.spawn_in(window, async move |live, cx| {
            while live.update(cx, |live, cx| live.push(cx)).is_ok() {
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
        cx.spawn_in(window, async move |live, cx| {
            // An error says only that the window was closed before the end.
            if let Ok(lines) = measure(&live, before, cx).await {
                for line in lines {
                    println!("{line}");
                }
                let _ = cx.update(|_, cx| cx.quit());
            }
        })
        .detach();
        Self {
            rate,
            sides,
            source: Source::new(SEED, rate),
            began: None,
            web,
            native,
        }
    }

    /// Whether the ticks have begun, which they do once the page has loaded.
    fn running(&self) -> bool {
        self.began.is_some()
    }

    fn push(&mut self, cx: &mut Context<Self>) {
        if self.began.is_none() && self.web.as_ref().is_none_or(|web| web.ready) {
            self.began = Some(Instant::now());
        }
        let Some(began) = self.began else {
            return;
        };
        let due = self.source.due(began.elapsed());
        let ticks = self.source.take(due);
        if let Some(web) = &mut self.web {
            web.feed.add(&ticks);
            web.push();
        }
        if let Some(native) = &self.native {
            native.update(cx, |native, cx| {
                native.feed.add(&ticks);
                native.push(cx);
            });
        }
    }

    fn count_from_now(&mut self, cx: &mut Context<Self>) {
        if let Some(web) = &mut self.web {
            web.feed.measure();
        }
        if let Some(native) = &self.native {
            native.update(cx, |native, _| native.feed.measure());
        }
    }

    /// What each view did over the counted time.
    fn lines(&self, over: Duration, cx: &App) -> Vec<Value> {
        let web = self.web.as_ref().map(|web| ("web", &web.feed));
        let native = self
            .native
            .as_ref()
            .map(|native| ("native", &native.read(cx).feed));
        [web, native]
            .into_iter()
            .flatten()
            .map(|(side, feed)| self.line(side, feed, over))
            .collect()
    }

    fn line(&self, side: &str, feed: &Feed, over: Duration) -> Value {
        let counts = feed.counts();
        json!({
            "side": side,
            "rate": self.rate,
            "alone": self.sides != Sides::Both,
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "seconds": tenths(over.as_secs_f64()),
            "fps": tenths(counts.frames as f64 / over.as_secs_f64()),
            "updates": counts.updates,
            "dropped": counts.dropped,
            "behind": feed.behind(),
        })
    }
}

/// Gives the page's messages to the window's web side.
fn listen(mut messages: UnboundedReceiver<String>, window: &mut Window, cx: &mut Context<Live>) {
    cx.spawn_in(window, async move |live, cx| {
        while let Some(message) = messages.next().await {
            let taken = live.update(cx, |live, _| {
                if let Some(web) = &mut live.web {
                    web.take(&message);
                }
            });
            if taken.is_err() {
                break;
            }
        }
    })
    .detach();
}

impl Render for Live {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let side = |name: &'static str, view: gpui_kit::AnyElement| {
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .border_r_1()
                .border_color(border)
                .child(div().flex_none().p_2().child(name))
                .child(div().flex_1().min_h_0().w_full().child(view))
        };
        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .children(
                self.web
                    .as_ref()
                    .map(|web| side("Web page", web.page.view().into_any_element())),
            )
            .children(
                self.native
                    .as_ref()
                    .map(|native| side("Native view", native.clone().into_any_element())),
            )
    }
}

/// Waits for the ticks to begin, lets both views warm up, counts, and gives
/// a line for each view: what it did, and what the processes used.
async fn measure(
    live: &WeakEntity<Live>,
    before: BTreeSet<u32>,
    cx: &mut AsyncWindowContext,
) -> gpui_kit::Result<Vec<Value>> {
    let asked = Instant::now();
    while !live.update(cx, |live, _| live.running())? {
        if asked.elapsed() > PATIENCE {
            stop("the page did not load");
        }
        cx.background_executor().timer(EVERY).await;
    }
    cx.background_executor().timer(WARM_UP).await;
    let from = cx.background_spawn(async { list_processes() }).await;
    let began = Instant::now();
    live.update(cx, |live, cx| live.count_from_now(cx))?;
    cx.background_executor().timer(MEASURED).await;
    let over = began.elapsed();
    let mut lines = live.update(cx, |live, cx| live.lines(over, cx))?;
    let to = cx.background_spawn(async { list_processes() }).await;
    let own = std::process::id();
    let app: Vec<&Process> = from.iter().filter(|process| process.pid == own).collect();
    let web = |program| used(&started_since(&before, &from, program), &to, over);
    for line in &mut lines {
        line["app"] = used(&app, &to, over);
        if line["side"] == "web" {
            line["web_content"] = web("com.apple.WebKit.WebContent");
            line["web_gpu"] = web("com.apple.WebKit.GPU");
        }
    }
    Ok(lines)
}

/// What `from`'s processes used until `to`, together: the part of one
/// processor, and the memory they hold at the end.
fn used(from: &[&Process], to: &[Process], over: Duration) -> Value {
    let pairs: Vec<(&Process, &Process)> = from
        .iter()
        .filter_map(|then| {
            let now = to.iter().find(|now| now.pid == then.pid)?;
            Some((*then, now))
        })
        .collect();
    let busy: Duration = pairs
        .iter()
        .map(|(then, now)| now.busy.saturating_sub(then.busy))
        .sum();
    let memory: u64 = pairs.iter().map(|(_, now)| now.memory_kb).sum();
    json!({
        "processes": pairs.len(),
        "cpu_percent": tenths(100.0 * busy.as_secs_f64() / over.as_secs_f64()),
        "memory_mb": memory / 1024,
    })
}

fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn list_processes() -> Vec<Process> {
    let listed = Command::new("/bin/ps")
        .args(["-axo", "pid=,rss=,time=,comm="])
        .output();
    match listed {
        Ok(listed) => processes(&String::from_utf8_lossy(&listed.stdout)),
        Err(e) => stop(&format!("ps could not be run: {e}")),
    }
}

/// Ends the program: there is nothing to measure.
fn stop(why: &str) -> ! {
    eprintln!("{why}");
    std::process::exit(1);
}
