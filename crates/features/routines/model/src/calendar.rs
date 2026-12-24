//! What the routines' calendar shows: its range of days in this computer's
//! zone, the day starts it sends the daemon, and its reads, numbered so only
//! the newest answer for the grid shown is kept.

use std::fmt;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, NaiveTime, TimeDelta, Utc, Weekday};
use helmsmith_desktop_model::times::LocalZone;
use helmsmith_protocol::routine::{ScheduleDays, ScheduleSpan};

/// The first day of a week when this Mac's own setting cannot be read.
pub const WEEK_STARTS_FALLBACK: Weekday = Weekday::Mon;

const NOON: NaiveTime = match NaiveTime::from_hms_opt(12, 0, 0) {
    Some(noon) => noon,
    None => NaiveTime::MIN,
};

/// The first day of the week holding `day`, a week starting on `first`.
pub fn week_start(day: NaiveDate, first: Weekday) -> NaiveDate {
    let back = (7 + day.weekday().num_days_from_monday() - first.num_days_from_monday()) % 7;
    day - TimeDelta::days(i64::from(back))
}

/// The whole weeks that hold `month`: the first day and 28 to 42 days.
/// A month that is not one gives its year's January.
pub fn month_grid(year: i32, month: u32, first: Weekday) -> (NaiveDate, u32) {
    let start = NaiveDate::from_ymd_opt(year, month, 1)
        .or_else(|| NaiveDate::from_ymd_opt(year, 1, 1))
        .unwrap_or(NaiveDate::MIN);
    let next = start
        .checked_add_months(Months::new(1))
        .unwrap_or(NaiveDate::MAX);
    let grid = week_start(start, first);
    let end = week_start(next - TimeDelta::days(1), first) + TimeDelta::days(7);
    let days = u32::try_from((end - grid).num_days()).unwrap_or(0);
    (grid, days)
}

/// The first instant whose local date in `zone` is `day`.
///
/// `zone` answers only an instant's local time, so midnight is tried with
/// the offset of the day before and of the day itself. When neither lands
/// on midnight, midnight is in a clock change's gap, and the day begins at
/// the change: the first instant between the two tries whose date is `day`.
pub fn day_start(day: NaiveDate, zone: &dyn LocalZone) -> DateTime<Utc> {
    let midnight = day.and_time(NaiveTime::MIN);
    let offset_near = |date: NaiveDate| {
        zone.local(date.and_time(NOON).and_utc())
            .offset()
            .local_minus_utc()
    };
    let before = day.pred_opt().map_or(offset_near(day), offset_near);
    let tries = [before, offset_near(day)]
        .map(|offset| midnight.and_utc() - TimeDelta::seconds(i64::from(offset)));
    let local_of = |at: DateTime<Utc>| zone.local(at).naive_local();
    if let Some(exact) = tries
        .iter()
        .copied()
        .filter(|at| local_of(*at) == midnight)
        .min()
    {
        return exact;
    }
    let (mut early, mut late) = (tries[0].min(tries[1]), tries[0].max(tries[1]));
    if local_of(late).date() != day || local_of(early).date() >= day {
        return late;
    }
    // `early` is the day before, `late` the day: find the first second of it.
    while late - early > TimeDelta::seconds(1) {
        let middle = early + (late - early) / 2;
        if local_of(middle).date() < day {
            early = middle;
        } else {
            late = middle;
        }
    }
    late
}

/// `days + 1` instants: each day's start, then the start of the day after
/// the last.
pub fn day_starts(first: NaiveDate, days: u32, zone: &dyn LocalZone) -> Vec<DateTime<Utc>> {
    (0..=days)
        .filter_map(|i| first.checked_add_days(Days::new(u64::from(i))))
        .map(|day| day_start(day, zone))
        .collect()
}

/// Reads wanted after a trigger wait this long after the last one.
pub const CALENDAR_SETTLE: Duration = Duration::from_secs(1);
/// And this long after the last read ended.
pub const CALENDAR_REREAD_GAP: Duration = Duration::from_secs(10);
/// A failed read is read again after this, doubled with each failure in a
/// row.
pub const CALENDAR_RETRY_FIRST: Duration = Duration::from_secs(10);
/// The longest wait after failures in a row.
pub const CALENDAR_RETRY_MAX: Duration = Duration::from_secs(300);

/// What the calendar shows: a week, or a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarMode {
    Week,
    Month,
}

/// What a read answers.
#[derive(Debug, Clone, PartialEq)]
pub enum CalendarAnswer {
    Week(ScheduleSpan),
    Month(ScheduleDays),
}

impl CalendarAnswer {
    /// Its runs, due times and missed times, for the log and `Debug`.
    fn counts(&self) -> (usize, usize, usize) {
        match self {
            CalendarAnswer::Week(span) => (
                span.runs.len(),
                span.due.iter().map(|due| due.at.len()).sum(),
                span.missed.len(),
            ),
            CalendarAnswer::Month(days) => (
                0,
                days.days
                    .iter()
                    .map(|day| day.counts.total())
                    .fold(0usize, |sum, n| {
                        sum.saturating_add(usize::try_from(n).unwrap_or(usize::MAX))
                    }),
                0,
            ),
        }
    }
}

/// A read that failed: when it ended, and why as a person reads it.
#[derive(Clone)]
struct Failure {
    at: Duration,
    why: String,
}

/// The calendar's range, its selection and its reads.
///
/// The grid shown follows the mode and an anchor day: the anchor's week, or
/// its month's whole weeks. A change of grid drops the answer shown and the
/// read out for the old one, so an answer is only ever drawn under its own
/// days.
#[derive(Clone)]
pub struct CalendarModel {
    mode: CalendarMode,
    first: Weekday,
    /// The day the grid is built from.
    anchor: NaiveDate,
    selected: NaiveDate,
    block: usize,
    /// The last number given to a read.
    numbered: u64,
    /// The read out for the grid shown.
    out: Option<u64>,
    /// The grid shown's newest answer, and its number.
    answer: Option<(u64, CalendarAnswer)>,
    failure: Option<Failure>,
    /// Failed reads in a row.
    failures: u32,
    /// Read at once: the grid was just shown, or Try again was pressed.
    at_once: bool,
    /// The last trigger since the last read began.
    stale: Option<Duration>,
    /// When the last read ended.
    ended: Option<Duration>,
}

impl CalendarModel {
    /// The week holding `today`, with `today` selected.
    pub fn new(today: NaiveDate, first: Weekday) -> Self {
        CalendarModel {
            mode: CalendarMode::Week,
            first,
            anchor: today,
            selected: today,
            block: 0,
            numbered: 0,
            out: None,
            answer: None,
            failure: None,
            failures: 0,
            at_once: true,
            stale: None,
            ended: None,
        }
    }

    pub fn mode(&self) -> CalendarMode {
        self.mode
    }

    pub fn first_weekday(&self) -> Weekday {
        self.first
    }

    /// The grid: its first day and how many days.
    pub fn shown(&self) -> (NaiveDate, u32) {
        match self.mode {
            CalendarMode::Week => (week_start(self.anchor, self.first), 7),
            CalendarMode::Month => month_grid(self.anchor.year(), self.anchor.month(), self.first),
        }
    }

    /// The month the grid is built from: its year and month.
    pub fn month(&self) -> (i32, u32) {
        (self.anchor.year(), self.anchor.month())
    }

    pub fn selected_day(&self) -> NaiveDate {
        self.selected
    }

    /// The selected block, in the selected day's key order.
    pub fn selected_block(&self) -> usize {
        self.block
    }

    /// Shows `mode`, keeping the selected day.
    pub fn set_mode(&mut self, mode: CalendarMode) -> bool {
        if mode == self.mode {
            return false;
        }
        self.show(|model| {
            model.mode = mode;
            model.anchor = model.selected;
        })
    }

    /// The next or previous week, or month (the day clamped to it).
    pub fn step(&mut self, forward: bool) -> bool {
        self.show(|model| {
            let (anchor, selected) = match model.mode {
                CalendarMode::Week => {
                    let by = TimeDelta::days(if forward { 7 } else { -7 });
                    (model.anchor + by, model.selected + by)
                }
                CalendarMode::Month => {
                    let month = first_of_month(model.anchor);
                    let month = if forward {
                        month.checked_add_months(Months::new(1))
                    } else {
                        month.checked_sub_months(Months::new(1))
                    }
                    .unwrap_or(month);
                    (month, clamped_day(month, model.selected.day()))
                }
            };
            model.anchor = anchor;
            model.selected = selected;
        })
    }

    pub fn go_today(&mut self, today: NaiveDate) -> bool {
        if today == self.selected && self.in_grid(today) {
            return false;
        }
        self.show(|model| {
            model.anchor = today;
            model.selected = today;
        })
    }

    /// Moves the selected day; the grid follows it when it leaves it.
    pub fn move_day(&mut self, by: i64) -> bool {
        if by == 0 {
            return false;
        }
        let day = self.selected + TimeDelta::days(by);
        self.show(|model| {
            model.selected = day;
            if !model.in_grid(day) {
                model.anchor = day;
            }
        })
    }

    /// Moves the selected block among the selected day's `blocks`.
    pub fn move_block(&mut self, down: bool, blocks: usize) -> bool {
        let last = match blocks.checked_sub(1) {
            Some(last) => last,
            None => return false,
        };
        let block = if down {
            (self.block + 1).min(last)
        } else {
            self.block.min(last).saturating_sub(1)
        };
        let moved = block != self.block;
        self.block = block;
        moved
    }

    /// Selects `day` and its block `block` (a click); the grid follows the
    /// day.
    pub fn select_block(&mut self, day: NaiveDate, block: usize) -> bool {
        let moved = self.move_day((day - self.selected).num_days());
        let changed = moved || block != self.block;
        self.block = block;
        changed
    }

    /// Shows `day`'s week, with `day` selected.
    pub fn open_week(&mut self, day: NaiveDate) -> bool {
        self.show(|model| {
            model.mode = CalendarMode::Week;
            model.anchor = day;
            model.selected = day;
        })
    }

    /// Numbers a read of the grid shown, begun at `at`.
    pub fn begin_read(&mut self, at: Duration) -> u64 {
        let _ = at;
        self.numbered += 1;
        self.out = Some(self.numbered);
        self.at_once = false;
        self.stale = None;
        self.numbered
    }

    /// Takes read `number`'s answer, landed at `at`; false when it is
    /// dropped: not the read out for the grid shown.
    pub fn take_answer(
        &mut self,
        number: u64,
        answer: Result<CalendarAnswer, String>,
        at: Duration,
    ) -> bool {
        if self.out != Some(number) {
            return false;
        }
        self.out = None;
        self.ended = Some(at);
        match answer {
            Ok(answer) => {
                self.answer = Some((number, answer));
                self.failure = None;
                self.failures = 0;
            }
            Err(why) => {
                self.failure = Some(Failure { at, why });
                self.failures = self.failures.saturating_add(1);
            }
        }
        true
    }

    /// A trigger at `at`: the grid shown may have changed.
    pub fn mark_stale(&mut self, at: Duration) {
        self.stale = Some(at);
    }

    /// The Try again button.
    pub fn try_again(&mut self) {
        self.at_once = true;
    }

    /// When the next read is wanted, on the shell's monotonic time; zero is
    /// at once; none: no read is wanted.
    pub fn next_read_at(&self) -> Option<Duration> {
        if self.out.is_some() {
            return None;
        }
        if self.at_once {
            return Some(Duration::ZERO);
        }
        if let Some(failure) = self.failures.checked_sub(1).and(self.failure.as_ref()) {
            let doublings = self.failures.saturating_sub(1).min(16);
            let wait = CALENDAR_RETRY_FIRST
                .saturating_mul(1 << doublings)
                .min(CALENDAR_RETRY_MAX);
            return Some(failure.at + wait);
        }
        let stale = self.stale?;
        let settled = stale + CALENDAR_SETTLE;
        Some(match self.ended {
            Some(ended) => settled.max(ended + CALENDAR_REREAD_GAP),
            None => settled,
        })
    }

    /// The grid shown's newest answer.
    pub fn answer(&self) -> Option<&CalendarAnswer> {
        self.answer.as_ref().map(|(_, answer)| answer)
    }

    /// The newest answer's number; 0 while there is none.
    pub fn answer_number(&self) -> u64 {
        self.answer.as_ref().map_or(0, |(number, _)| *number)
    }

    /// Why the last read failed, while it is the last.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_ref().map(|failure| failure.why.as_str())
    }

    pub fn read_out(&self) -> bool {
        self.out.is_some()
    }

    fn in_grid(&self, day: NaiveDate) -> bool {
        let (first, days) = self.shown();
        day >= first && day < first + TimeDelta::days(i64::from(days))
    }

    /// Applies `change`; when the grid or its mode changed, drops what was
    /// read for the old one and reads the new one at once. Answers whether
    /// anything changed.
    fn show(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = (self.mode, self.shown(), self.selected);
        change(self);
        let after = (self.mode, self.shown(), self.selected);
        if before == after {
            return false;
        }
        self.block = 0;
        if (before.0, before.1) != (after.0, after.1) {
            self.answer = None;
            self.out = None;
            self.failure = None;
            self.stale = None;
            self.at_once = true;
        }
        true
    }
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

/// `day` of `month`'s month, or its last day.
fn clamped_day(month: NaiveDate, day: u32) -> NaiveDate {
    (1..=day)
        .rev()
        .find_map(|day| month.with_day(day))
        .unwrap_or(month)
}

impl fmt::Debug for CalendarModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (runs, due, missed) = self.answer.as_ref().map_or((0, 0, 0), |(_, a)| a.counts());
        let (first, days) = self.shown();
        f.debug_struct("CalendarModel")
            .field("mode", &self.mode)
            .field("first", &first)
            .field("days", &days)
            .field("answer", &self.answer_number())
            .field("runs", &runs)
            .field("due", &due)
            .field("missed", &missed)
            .field("out", &self.out)
            .field("failures", &self.failures)
            .finish()
    }
}
