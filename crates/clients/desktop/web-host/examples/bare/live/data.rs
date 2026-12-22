//! The throughput test's data, the same for the page and for the native
//! view: made-up ticks, what is handed over between two frames, and what a
//! view keeps to draw. No GPUI and no web view.

use std::collections::{BTreeSet, VecDeque};
use std::time::Duration;

/// The table's rows.
pub const ROWS: usize = 200;
/// How many of the rows change in one second.
pub const ACTIVE_ROWS: usize = ROWS / 5;
/// How many points the line keeps: the latest ones.
pub const LINE_POINTS: usize = 2_000;
/// How many batches may be on their way to a view that has not drawn them.
pub const UNSEEN: usize = 8;

/// One update: a row's new value, and the line's next point. Both in
/// hundredths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tick {
    pub row: usize,
    pub value: i64,
    pub line: i64,
}

/// A seeded source of ticks: the same seed and rate give the same ones.
pub struct Source {
    state: u64,
    rate: usize,
    made: usize,
    active: Vec<usize>,
    values: Vec<i64>,
    line: i64,
}

impl Source {
    pub fn new(seed: u64, rate: usize) -> Self {
        Self {
            state: seed,
            rate: rate.max(1),
            made: 0,
            active: Vec::new(),
            values: vec![10_000; ROWS],
            line: 50_000,
        }
    }

    /// How many ticks are still to be made for `elapsed` of the stream.
    pub fn due(&self, elapsed: Duration) -> usize {
        let rate = u128::try_from(self.rate).unwrap_or(0);
        let all = elapsed.as_nanos() * rate / 1_000_000_000;
        usize::try_from(all).map_or(0, |all| all.saturating_sub(self.made))
    }

    /// The next `count` ticks. Each second of them changes its own fifth of
    /// the rows, one after the other.
    pub fn take(&mut self, count: usize) -> Vec<Tick> {
        (0..count).map(|_| self.tick()).collect()
    }

    fn tick(&mut self) -> Tick {
        let at = self.made % self.rate;
        if at == 0 {
            self.choose_rows();
        }
        self.made += 1;
        let row = self.active[at % ACTIVE_ROWS];
        let value = (self.values[row] + self.step()).max(1);
        self.values[row] = value;
        self.line += self.step();
        Tick {
            row,
            value,
            line: self.line,
        }
    }

    fn choose_rows(&mut self) {
        let mut rows: Vec<usize> = (0..ROWS).collect();
        for at in 0..ACTIVE_ROWS {
            let other = at + self.below(ROWS - at);
            rows.swap(at, other);
        }
        rows.truncate(ACTIVE_ROWS);
        self.active = rows;
    }

    /// From -25 to 25.
    fn step(&mut self) -> i64 {
        i64::try_from(self.below(51)).map_or(0, |step| step - 25)
    }

    fn below(&mut self, limit: usize) -> usize {
        let limit = u64::try_from(limit).unwrap_or(u64::MAX).max(1);
        usize::try_from(self.next() % limit).unwrap_or(0)
    }

    /// SplitMix64.
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Ticks handed to a view together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub number: u64,
    pub ticks: Vec<Tick>,
}

/// What a view did since [`Feed::measure`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// The ticks made for the view.
    pub updates: usize,
    /// The ticks thrown away because the view fell too far behind.
    pub dropped: usize,
    /// The frames that drew something new.
    pub frames: usize,
}

/// The ticks on their way to one view. A view that has not drawn the latest
/// [`UNSEEN`] batches is given no more: its ticks wait here, and past `most`
/// waiting ones the oldest are dropped.
pub struct Feed {
    most: usize,
    waiting: VecDeque<Tick>,
    given: u64,
    drawn: u64,
    /// How many ticks each batch given and not yet drawn holds.
    unseen: VecDeque<usize>,
    counts: Counts,
}

impl Feed {
    pub fn new(most: usize) -> Self {
        Self {
            most,
            waiting: VecDeque::new(),
            given: 0,
            drawn: 0,
            unseen: VecDeque::new(),
            counts: Counts::default(),
        }
    }

    pub fn add(&mut self, ticks: &[Tick]) {
        self.counts.updates += ticks.len();
        self.waiting.extend(ticks);
        let over = self.waiting.len().saturating_sub(self.most);
        self.waiting.drain(..over);
        self.counts.dropped += over;
    }

    /// Everything waiting, as one batch, when there is something and the
    /// view keeps up.
    pub fn take(&mut self) -> Option<Batch> {
        if self.waiting.is_empty() || self.unseen.len() >= UNSEEN {
            return None;
        }
        self.given += 1;
        self.unseen.push_back(self.waiting.len());
        Some(Batch {
            number: self.given,
            ticks: self.waiting.drain(..).collect(),
        })
    }

    /// The view drew a frame that holds every batch up to `number`. A frame
    /// with nothing new is not counted.
    pub fn drew(&mut self, number: u64) {
        let number = number.min(self.given);
        if number <= self.drawn {
            return;
        }
        let batches = usize::try_from(number - self.drawn).unwrap_or(usize::MAX);
        self.unseen.drain(..batches.min(self.unseen.len()));
        self.drawn = number;
        self.counts.frames += 1;
    }

    /// Counts from now on.
    pub fn measure(&mut self) {
        self.counts = Counts::default();
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// The ticks made and neither dropped nor drawn: how far behind the view
    /// is.
    pub fn behind(&self) -> usize {
        self.waiting.len() + self.unseen.iter().sum::<usize>()
    }
}

/// One row of the table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Row {
    /// The latest value, in hundredths, once there is one.
    pub value: i64,
    /// How far it is from the row's first value.
    pub change: i64,
    /// How many ticks it had.
    pub updates: usize,
}

/// What a view draws: the rows, and the line's latest points.
#[derive(Default)]
pub struct Board {
    rows: Vec<Row>,
    first: Vec<Option<i64>>,
    line: VecDeque<i64>,
}

impl Board {
    pub fn new() -> Self {
        Self {
            rows: vec![Row::default(); ROWS],
            first: vec![None; ROWS],
            line: VecDeque::with_capacity(LINE_POINTS),
        }
    }

    pub fn apply(&mut self, ticks: &[Tick]) {
        for tick in ticks {
            let first = *self.first[tick.row].get_or_insert(tick.value);
            let row = &mut self.rows[tick.row];
            row.value = tick.value;
            row.change = tick.value - first;
            row.updates += 1;
            if self.line.len() == LINE_POINTS {
                self.line.pop_front();
            }
            self.line.push_back(tick.line);
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn line(&self) -> impl ExactSizeIterator<Item = i64> + '_ {
        self.line.iter().copied()
    }
}

/// Hundredths as the table writes them, `100.25`.
pub fn hundredths(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let value = value.unsigned_abs();
    format!("{sign}{}.{:02}", value / 100, value % 100)
}

/// One process, as `ps` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub memory_kb: u64,
    /// The processor time it has used since it started.
    pub busy: Duration,
    pub program: String,
}

/// Reads the lines of `ps -axo pid=,rss=,time=,comm=`; a line it cannot read
/// is left out.
pub fn processes(listed: &str) -> Vec<Process> {
    listed.lines().filter_map(process).collect()
}

fn process(line: &str) -> Option<Process> {
    let (pid, rest) = line.trim().split_once(char::is_whitespace)?;
    let (memory, rest) = rest.trim_start().split_once(char::is_whitespace)?;
    let (busy, program) = rest.trim_start().split_once(char::is_whitespace)?;
    Some(Process {
        pid: pid.parse().ok()?,
        memory_kb: memory.parse().ok()?,
        busy: busy_time(busy)?,
        program: program.trim().to_owned(),
    })
}

/// `[[days-]hours:]minutes:seconds.hundredths`.
fn busy_time(text: &str) -> Option<Duration> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<f64>().ok()?, clock),
        None => (0.0, text),
    };
    let mut seconds = 0.0;
    for part in clock.split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    Duration::try_from_secs_f64(days * 86_400.0 + seconds).ok()
}

/// The processes of `now` that run `program` and were not there `before`.
pub fn started_since<'a>(
    before: &BTreeSet<u32>,
    now: &'a [Process],
    program: &str,
) -> Vec<&'a Process> {
    now.iter()
        .filter(|process| process.program.ends_with(program) && !before.contains(&process.pid))
        .collect()
}
