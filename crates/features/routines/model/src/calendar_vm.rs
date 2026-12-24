//! What the calendar's week draws: each due time, run and missed time as an
//! item in this computer's zone, with its outcome and its words; and the
//! week's layout: blocks at their wall-clock minutes in lanes, frequent
//! routines as bands in a strip, Mores for what does not fit, and the
//! daemon's markers of busy hours and the daily limit.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, TimeDelta, Timelike, Utc};
use helmsmith_desktop_model::times::LocalZone;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::prompt_operation::{AUTOMATIC_AT_ONCE, AUTOMATIC_RUNS_A_DAY};
use helmsmith_protocol::routine::{
    CutWhy, DayFacts, OutcomeCounts, Routine, RoutineRun, RunOutcome, RunState, ScheduleCut,
    ScheduleSpan, StartedBy,
};

use crate::history_vm::{state_text, WAITING_TO_START_TEXT};
use crate::list_vm::{run_state_text, shown_label};

/// The switch's words.
pub const CARDS_LABEL: &str = "Cards";
pub const CALENDAR_LABEL: &str = "Calendar";
/// The toolbar's words.
pub const WEEK_LABEL: &str = "Week";
pub const MONTH_LABEL: &str = "Month";
pub const TODAY_LABEL: &str = "Today";
pub const PREVIOUS_WEEK_LABEL: &str = "Previous week";
pub const NEXT_WEEK_LABEL: &str = "Next week";
pub const PREVIOUS_MONTH_LABEL: &str = "Previous month";
pub const NEXT_MONTH_LABEL: &str = "Next month";
/// While a read is out and nothing is drawn yet.
pub const CALENDAR_READING_TEXT: &str = "Reading the calendar…";
/// A read that failed; plan 2's `Try again` follows it.
pub const CALENDAR_FAILED_TEXT: &str = "Could not read the calendar.";
/// A due time's word.
pub const DUE_TEXT: &str = "Due";
/// Who started a run, in a block's text: a run by hand, a catch-up.
pub const BY_YOU_TEXT: &str = ", by you";
pub const LATE_TEXT: &str = ", late";

/// What the week's items are read from.
pub struct CalendarInput<'a> {
    pub span: &'a ScheduleSpan,
    pub routines: &'a [Routine],
    pub now: DateTime<Utc>,
    pub zone: &'a dyn LocalZone,
}

/// One due time, run or missed time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarItem {
    /// `due-{routine}-{unix}`, `run-{run}` or `missed-{run}-{unix}`.
    pub key: String,
    pub routine: RoutineId,
    pub at: DateTime<Utc>,
    pub outcome: RunOutcome,
    pub by_hand: bool,
    /// The block's name and tooltip.
    pub text: String,
}

/// What the calendar is, under its toolbar.
pub const INTRO_TEXT: &str = "Each block is a time a routine is due, or a run that happened. Past runs are coloured by what happened: point at one to read why. A routine's times are changed in its form; the calendar only shows them.";
/// What it does not show.
pub const NOTE_TEXT: &str =
    "A routine run on demand shows here only when it runs. A paused routine shows no times ahead.";

/// One key of the legend: its swatch's token and fill, its label, and
/// what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegendKey {
    pub id: &'static str,
    pub label: &'static str,
    pub meaning: &'static str,
    pub token: &'static str,
    pub filled: bool,
}

/// The legend: the six outcomes, a busy hour, near the daily limit, and a
/// band.
pub const LEGEND: [LegendKey; 9] = [
    LegendKey {
        id: "due",
        label: DUE_TEXT,
        meaning: "A time the routine is due to run.",
        token: "muted-foreground",
        filled: false,
    },
    LegendKey {
        id: "ran",
        label: "Ran",
        meaning: "The run started.",
        token: "status-ok",
        filled: true,
    },
    LegendKey {
        id: "waiting",
        label: WAITING_TO_START_TEXT,
        meaning: "The run waits for a limit, a hold or a free slot, and starts if it can.",
        token: "status-info",
        filled: true,
    },
    LegendKey {
        id: "skipped",
        label: "Skipped",
        meaning: "Not started: the last run was still working, or waiting for your answer.",
        token: "status-warn",
        filled: true,
    },
    LegendKey {
        id: "missed",
        label: "Missed",
        meaning: "Not started: Helmsmith was not running, this computer was asleep, or the routine clock was late.",
        token: "status-error",
        filled: false,
    },
    LegendKey {
        id: "not-run",
        label: "Not run",
        meaning: "Not started: a cap, a limit or a problem stopped it. Runs that failed show here too.",
        token: "status-error",
        filled: true,
    },
    LegendKey {
        id: "busy-hour",
        label: "Busy hour",
        meaning: "More than 3 routines are due within an hour. This runtime starts at most 3 automatic runs at once, so some wait.",
        token: "status-warn",
        filled: true,
    },
    LegendKey {
        id: "near-limit",
        label: "Near the daily limit",
        meaning: "About 40 or more routine runs on this day. This runtime starts at most 50 routine runs and automatic operations in any 24 hours, runs by hand included, so later runs may not run.",
        token: "status-warn",
        filled: true,
    },
    LegendKey {
        id: "band",
        label: "Many times a day",
        meaning: "A routine due every hour or more often is drawn as one band. Open it to list its times.",
        token: "muted-foreground",
        filled: true,
    },
];

/// A legend key's name: `{label}: {meaning}`.
pub fn legend_text(key: &LegendKey) -> String {
    format!("{}: {}", key.label, key.meaning)
}

/// The token an outcome is painted in.
pub fn outcome_token(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Due => "muted-foreground",
        RunOutcome::Ran => "status-ok",
        RunOutcome::Waiting => "status-info",
        RunOutcome::Skipped => "status-warn",
        RunOutcome::Missed | RunOutcome::NotRun => "status-error",
    }
}

/// Whether an outcome's block is filled; else outlined.
pub fn outcome_filled(outcome: RunOutcome) -> bool {
    !matches!(outcome, RunOutcome::Due | RunOutcome::Missed)
}

/// A time on the calendar: `8:50 AM`.
pub fn time_text(at: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    zone.local(at).format("%-I:%M %p").to_string()
}

/// A wall-clock minute (hour × 60 + minute) as a time: `8:50 AM`.
pub fn minute_text(minute: u16) -> String {
    let (hour, minute) = (u32::from(minute / 60 % 24), u32::from(minute % 60));
    NaiveTime::from_hms_opt(hour, minute, 0)
        .unwrap_or(NaiveTime::MIN)
        .format("%-I:%M %p")
        .to_string()
}

/// A block's name and tooltip: `{label}, {time}{who}: {word}`, then
/// `: {reason}` when there is one.
fn block_text(label: &str, time: &str, who: &str, word: &str, reason: Option<&str>) -> String {
    match reason.filter(|reason| !reason.is_empty()) {
        Some(reason) => format!("{label}, {time}{who}: {word}: {reason}"),
        None => format!("{label}, {time}{who}: {word}"),
    }
}

/// The span's items before its cut, ascending by `at`; a run whose routine
/// is not listed keeps its own label.
pub fn items(input: &CalendarInput<'_>) -> Vec<CalendarItem> {
    let span = input.span;
    let listed: HashMap<RoutineId, String> = input
        .routines
        .iter()
        .map(|routine| (routine.id, shown_label(&routine.spec.label)))
        .collect();
    let label_of = |routine: RoutineId, own: &str| {
        listed
            .get(&routine)
            .cloned()
            .unwrap_or_else(|| shown_label(own))
    };
    let zone = input.zone;
    let mut items = Vec::new();
    for due in &span.due {
        let label = label_of(due.routine, &due.label);
        items.extend(due.at.iter().map(|at| CalendarItem {
            key: format!("due-{}-{}", due.routine, at.timestamp()),
            routine: due.routine,
            at: *at,
            outcome: RunOutcome::Due,
            by_hand: false,
            text: block_text(&label, &time_text(*at, zone), "", DUE_TEXT, None),
        }));
    }
    let runs: HashMap<RoutineRunId, &RoutineRun> =
        span.runs.iter().map(|run| (run.id, run)).collect();
    for run in span.runs.iter().filter(|run| run.state != RunState::Missed) {
        let queued = span.queued.contains(&run.id);
        let word = if queued {
            WAITING_TO_START_TEXT
        } else {
            state_text(run, None)
        };
        let who = match run.started_by {
            StartedBy::Schedule => "",
            StartedBy::Person => BY_YOU_TEXT,
            StartedBy::CatchUp => LATE_TEXT,
        };
        let at = run.shown_at();
        let label = label_of(run.routine_id, &run.label);
        items.push(CalendarItem {
            key: format!("run-{}", run.id),
            routine: run.routine_id,
            at,
            outcome: run.outcome(queued),
            by_hand: run.started_by == StartedBy::Person,
            text: block_text(
                &label,
                &time_text(at, zone),
                who,
                word,
                run.reason.as_deref(),
            ),
        });
    }
    for missed in &span.missed {
        let Some(run) = runs.get(&missed.run) else {
            continue;
        };
        let label = label_of(run.routine_id, &run.label);
        items.push(CalendarItem {
            key: format!("missed-{}-{}", run.id, missed.at.timestamp()),
            routine: run.routine_id,
            at: missed.at,
            outcome: RunOutcome::Missed,
            by_hand: false,
            text: block_text(
                &label,
                &time_text(missed.at, zone),
                "",
                run_state_text(RunState::Missed),
                run.reason.as_deref(),
            ),
        });
    }
    if let Some(cut) = &span.cut {
        items.retain(|item| item.at < cut.at);
    }
    items.sort_by(|a, b| (a.at, &a.key).cmp(&(b.at, &b.key)));
    items
}

/// A week's title: `Jan 11 – 17, 2027`, `Mar 29 – Apr 4, 2027`, or
/// `Dec 28, 2026 – Jan 3, 2027`.
pub fn week_title(first: NaiveDate) -> String {
    let last = first + TimeDelta::days(6);
    if first.year() != last.year() {
        format!(
            "{} – {}",
            first.format("%b %-d, %Y"),
            last.format("%b %-d, %Y")
        )
    } else if first.month() != last.month() {
        format!("{} – {}", first.format("%b %-d"), last.format("%b %-d, %Y"))
    } else {
        format!("{} – {}", first.format("%b %-d"), last.format("%-d, %Y"))
    }
}

/// A day's heading: `Mon 11`.
pub fn day_heading(day: NaiveDate) -> String {
    day.format("%a %-d").to_string()
}

/// An hour row's height, in pixels.
pub const HOUR_HEIGHT: f32 = 40.;
/// A single block's drawn length.
pub const BLOCK_MINUTES: u16 = 30;
/// Lanes for single blocks at once; past them, a More.
pub const MAX_LANES: u8 = 3;
/// Items of one routine in a day that make a band.
pub const BAND_MIN_ITEMS: usize = 4;
/// The most minutes between two items of a band.
pub const BAND_GAP_MINUTES: i64 = 60;
/// Bands side by side in a day's strip; past them, a band More.
pub const BAND_STRIP_LANES: u8 = 2;
/// Trouble items, or blocks, named in a band's or More's name.
pub const LISTED_MAX: usize = 3;
/// A day with this many starts or more is near the daily limit.
pub const NEAR_DAY_STARTS: u32 = 40;
/// Minutes in a day, for a block's end.
const DAY_MINUTES: u16 = 24 * 60;

/// The calendar with no routines.
pub const NO_ROUTINES_TEXT: &str =
    "No routines yet. A routine's times show here once it has a schedule.";
/// A week with nothing in it.
pub const EMPTY_WEEK_TEXT: &str = "Nothing is due this week, and no routine ran.";

/// What the week draws.
#[derive(Debug, Clone, PartialEq)]
pub struct WeekVm {
    pub title: String,
    pub days: Vec<DayVm>,
    pub now: Option<NowVm>,
    pub cut: Option<String>,
    pub empty: Option<&'static str>,
}

/// One day's column.
#[derive(Debug, Clone, PartialEq)]
pub struct DayVm {
    pub date: NaiveDate,
    pub heading: String,
    pub today: bool,
    /// In key order: the strip first, then by top, then lane.
    pub blocks: Vec<BlockVm>,
    pub busy: Vec<BusyVm>,
    pub limit: Option<LimitVm>,
}

/// One block: an item, a band, or a More.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockVm {
    /// An item's key, `band-{routine}-{first unix}`, `more-{date}-{top}` or
    /// `bands-more-{date}-{top}`.
    pub key: String,
    /// None for a More.
    pub routine: Option<RoutineId>,
    /// Wall-clock minutes (hour × 60 + minute); `end` at most 1440.
    pub top: u16,
    pub end: u16,
    pub place: BlockPlace,
    pub kind: BlockKind,
    pub title: String,
    pub text: String,
    pub token: &'static str,
    pub filled: bool,
    pub trouble: bool,
    /// A band's or More's items, for its list; else empty.
    pub opens: Vec<CalendarItem>,
}

/// Where a block sits in its day's column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockPlace {
    Lane { lane: u8, lanes: u8 },
    Strip { lane: u8, lanes: u8 },
}

/// What a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    One(RunOutcome),
    Band { count: u32 },
    More { count: u32 },
}

/// A busy window's part in one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyVm {
    pub top: u16,
    pub end: u16,
    pub routines: u32,
    pub text: String,
}

/// A day near or over the daily limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitVm {
    pub starts: u32,
    pub over: bool,
    pub text: String,
}

/// Where the now line is: its day's index and wall-clock minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NowVm {
    pub day: usize,
    pub minute: u16,
}

/// An outcome's word in counts: `due`, `ran`, `waiting to start`, ...
pub fn outcome_word(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Due => "due",
        RunOutcome::Ran => "ran",
        RunOutcome::Waiting => "waiting to start",
        RunOutcome::Skipped => "skipped",
        RunOutcome::Missed => "missed",
        RunOutcome::NotRun => "not run",
    }
}

/// The non-zero outcomes in the legend's order: `4 due, 3 ran, 1 skipped`.
pub fn counts_text(counts: &OutcomeCounts) -> String {
    RunOutcome::ALL
        .into_iter()
        .filter(|outcome| counts.of(*outcome) > 0)
        .map(|outcome| format!("{} {}", counts.of(outcome), outcome_word(outcome)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `And {k} more.`
fn and_more(more: usize) -> Option<String> {
    (more > 0).then(|| format!("And {more} more."))
}

/// `text` ending in one `.`.
fn sentence(text: &str) -> String {
    format!("{}.", text.trim_end_matches('.'))
}

/// A busy window's words.
pub fn busy_text(routines: u32, from: &str, to: &str) -> String {
    format!(
        "{routines} routines are due between {from} and {to}. This runtime starts at most {AUTOMATIC_AT_ONCE} automatic runs at once, so some wait."
    )
}

/// A day's limit words.
pub fn limit_text(starts: u32, over: bool) -> String {
    if over {
        format!("About {starts} routine runs on this day, more than the {AUTOMATIC_RUNS_A_DAY} this runtime starts in any 24 hours: runs past the {AUTOMATIC_RUNS_A_DAY} are not run.")
    } else {
        format!("About {starts} routine runs on this day, near the {AUTOMATIC_RUNS_A_DAY} this runtime starts in any 24 hours.")
    }
}

/// Where and why an answer is cut, in words.
pub fn cut_text(cut: &ScheduleCut, zone: &dyn LocalZone, month: bool) -> String {
    let moment = zone.local(cut.at).format("%a, %b %-d at %-I:%M %p");
    match (cut.why, month) {
        (CutWhy::Full, false) => format!("Too many times to show after {moment}."),
        (CutWhy::Full, true) => {
            format!("Too many times to count after {moment}. Show a week to see them.")
        }
        (CutWhy::Late, _) => format!(
            "This runtime was slow to read the times after {moment}. Try again in a moment."
        ),
    }
}

/// A wall-clock minute: hour × 60 + minute.
fn wall_minute(at: DateTime<Utc>, zone: &dyn LocalZone) -> u16 {
    let local = zone.local(at);
    u16::try_from(local.hour() * 60 + local.minute()).unwrap_or(0)
}

/// The week whose first day is `first`.
pub fn week_vm(input: &CalendarInput<'_>, first: NaiveDate) -> WeekVm {
    let zone = input.zone;
    let items = items(input);
    let labels = labels(input);
    let today = zone.local(input.now).date_naive();
    let days: Vec<DayVm> = (0..7)
        .map(|i| {
            let date = first + TimeDelta::days(i);
            let of_day: Vec<&CalendarItem> = items
                .iter()
                .filter(|item| zone.local(item.at).date_naive() == date)
                .collect();
            DayVm {
                date,
                heading: day_heading(date),
                today: date == today,
                blocks: day_blocks(date, &of_day, &labels, zone),
                busy: busy_of(input, date),
                limit: usize::try_from(i)
                    .ok()
                    .and_then(|i| input.span.days.get(i))
                    .and_then(limit_of),
            }
        })
        .collect();
    let now = days
        .iter()
        .position(|day| day.date == today)
        .filter(|_| in_span(input.span, input.now))
        .map(|day| NowVm {
            day,
            minute: wall_minute(input.now, zone),
        });
    let empty = items.is_empty().then_some(if input.routines.is_empty() {
        NO_ROUTINES_TEXT
    } else {
        EMPTY_WEEK_TEXT
    });
    WeekVm {
        title: week_title(first),
        days,
        now,
        cut: input
            .span
            .cut
            .as_ref()
            .map(|cut| cut_text(cut, zone, false)),
        empty,
    }
}

fn in_span(span: &ScheduleSpan, at: DateTime<Utc>) -> bool {
    match (span.starts.first(), span.starts.last()) {
        (Some(first), Some(last)) => *first <= at && at < *last,
        _ => false,
    }
}

/// Each routine's label: the list's, else the span's own.
fn labels(input: &CalendarInput<'_>) -> HashMap<RoutineId, String> {
    let mut labels: HashMap<RoutineId, String> = HashMap::new();
    for run in &input.span.runs {
        labels.insert(run.routine_id, shown_label(&run.label));
    }
    for due in &input.span.due {
        labels.insert(due.routine, shown_label(&due.label));
    }
    for routine in input.routines {
        labels.insert(routine.id, shown_label(&routine.spec.label));
    }
    labels
}

fn limit_of(facts: &DayFacts) -> Option<LimitVm> {
    (facts.starts >= NEAR_DAY_STARTS).then(|| {
        let over = facts.starts > AUTOMATIC_RUNS_A_DAY;
        LimitVm {
            starts: facts.starts,
            over,
            text: limit_text(facts.starts, over),
        }
    })
}

/// The busy windows' parts in `date`, from every day's windows: a window
/// crossing midnight is split between its two days.
fn busy_of(input: &CalendarInput<'_>, date: NaiveDate) -> Vec<BusyVm> {
    let zone = input.zone;
    let starts = &input.span.starts;
    let Some(index) = starts
        .iter()
        .position(|start| zone.local(*start).date_naive() == date)
    else {
        return Vec::new();
    };
    let (Some(start), Some(next)) = (starts.get(index), starts.get(index + 1)) else {
        return Vec::new();
    };
    input
        .span
        .days
        .iter()
        .flat_map(|facts| facts.busy.iter())
        .filter(|window| window.from < *next && window.to > *start)
        .map(|window| {
            let from = window.from.max(*start);
            let end = if window.to >= *next {
                DAY_MINUTES
            } else {
                wall_minute(window.to, zone)
            };
            BusyVm {
                top: wall_minute(from, zone),
                end,
                routines: window.routines,
                text: busy_text(
                    window.routines,
                    &time_text(window.from, zone),
                    &time_text(window.to, zone),
                ),
            }
        })
        .collect()
}

/// A block's place before folding: its minutes and its key, for ordering.
struct Placed {
    top: u16,
    end: u16,
    block: BlockVm,
    /// Its items: a single block's one, or a band's.
    items: Vec<CalendarItem>,
}

/// `date`'s blocks: its bands in the strip, then its single blocks in lanes.
fn day_blocks(
    date: NaiveDate,
    items: &[&CalendarItem],
    labels: &HashMap<RoutineId, String>,
    zone: &dyn LocalZone,
) -> Vec<BlockVm> {
    let (bands, singles) = bands_and_singles(items, labels, zone);
    let mut strip = place(date, bands, STRIP);
    let mut lanes = place(date, singles, LANES);
    let order = |block: &BlockVm| {
        let lane = match block.place {
            BlockPlace::Lane { lane, .. } | BlockPlace::Strip { lane, .. } => lane,
        };
        (block.top, lane)
    };
    strip.sort_by_key(order);
    lanes.sort_by_key(order);
    strip.extend(lanes);
    strip
}

/// Splits a day's items into bands and single blocks.
fn bands_and_singles(
    items: &[&CalendarItem],
    labels: &HashMap<RoutineId, String>,
    zone: &dyn LocalZone,
) -> (Vec<Placed>, Vec<Placed>) {
    let mut by_routine: Vec<(RoutineId, Vec<&CalendarItem>)> = Vec::new();
    for item in items {
        match by_routine.iter_mut().find(|(id, _)| *id == item.routine) {
            Some((_, list)) => list.push(item),
            None => by_routine.push((item.routine, vec![item])),
        }
    }
    let mut bands = Vec::new();
    let mut singles = Vec::new();
    for (routine, list) in by_routine {
        let label = labels.get(&routine).cloned().unwrap_or_default();
        for run in close_runs(&list) {
            if let (true, Some(first), Some(last)) =
                (run.len() >= BAND_MIN_ITEMS, run.first(), run.last())
            {
                bands.push(band(routine, &label, (first, last), &run, zone));
            } else {
                singles.extend(run.into_iter().map(|item| single(item, &label, zone)));
            }
        }
    }
    (bands, singles)
}

/// One routine's items cut where two are more than `BAND_GAP_MINUTES` apart.
fn close_runs<'a>(items: &[&'a CalendarItem]) -> Vec<Vec<&'a CalendarItem>> {
    let mut runs: Vec<Vec<&CalendarItem>> = Vec::new();
    for item in items {
        match runs.last_mut() {
            Some(run)
                if run
                    .last()
                    .is_some_and(|last| (item.at - last.at).num_minutes() <= BAND_GAP_MINUTES) =>
            {
                run.push(item);
            }
            _ => runs.push(vec![item]),
        }
    }
    runs
}

fn block_end(top: u16) -> u16 {
    top.saturating_add(BLOCK_MINUTES).min(DAY_MINUTES)
}

fn single(item: &CalendarItem, label: &str, zone: &dyn LocalZone) -> Placed {
    let top = wall_minute(item.at, zone);
    let end = block_end(top);
    Placed {
        top,
        end,
        block: BlockVm {
            key: item.key.clone(),
            routine: Some(item.routine),
            top,
            end,
            place: BlockPlace::Lane { lane: 0, lanes: 1 },
            kind: BlockKind::One(item.outcome),
            title: label.to_owned(),
            text: item.text.clone(),
            token: outcome_token(item.outcome),
            filled: outcome_filled(item.outcome),
            trouble: item.outcome.is_trouble(),
            opens: Vec::new(),
        },
        items: vec![item.clone()],
    }
}

/// What a trouble item says in a band's name: `{time}: {word}: {reason}.`
fn trouble_line(item: &CalendarItem, label: &str) -> String {
    let rest = item
        .text
        .strip_prefix(label)
        .and_then(|rest| rest.strip_prefix(", "))
        .unwrap_or(&item.text);
    sentence(rest)
}

fn band(
    routine: RoutineId,
    label: &str,
    (first, last): (&CalendarItem, &CalendarItem),
    items: &[&CalendarItem],
    zone: &dyn LocalZone,
) -> Placed {
    let opens: Vec<CalendarItem> = items.iter().map(|item| (*item).clone()).collect();
    let top = wall_minute(first.at, zone);
    let end = block_end(wall_minute(last.at, zone)).max(block_end(top));
    let mut counts = OutcomeCounts::default();
    for item in items {
        counts.add(item.outcome);
    }
    let trouble: Vec<&&CalendarItem> = items.iter().filter(|i| i.outcome.is_trouble()).collect();
    let mut parts = vec![format!(
        "{label}, {} – {}: {} times ({}).",
        time_text(first.at, zone),
        time_text(last.at, zone),
        items.len(),
        counts_text(&counts)
    )];
    parts.extend(
        trouble
            .iter()
            .take(LISTED_MAX)
            .map(|item| trouble_line(item, label)),
    );
    parts.extend(and_more(trouble.len().saturating_sub(LISTED_MAX)));
    Placed {
        top,
        end,
        block: BlockVm {
            key: format!("band-{routine}-{}", first.at.timestamp()),
            routine: Some(routine),
            top,
            end,
            place: BlockPlace::Strip { lane: 0, lanes: 1 },
            kind: BlockKind::Band {
                count: u32::try_from(items.len()).unwrap_or(u32::MAX),
            },
            title: label.to_owned(),
            text: parts.join(" "),
            token: "muted-foreground",
            filled: true,
            trouble: !trouble.is_empty(),
            opens: opens.clone(),
        },
        items: opens,
    }
}

/// How a column's part folds: past `most` lanes at once, a cluster keeps
/// `keep` lanes and folds its other blocks into one More in lane `keep`.
#[derive(Clone, Copy)]
struct Folding {
    most: u8,
    keep: u8,
    strip: bool,
}

const LANES: Folding = Folding {
    most: MAX_LANES,
    keep: MAX_LANES - 1,
    strip: false,
};

const STRIP: Folding = Folding {
    most: BAND_STRIP_LANES,
    keep: BAND_STRIP_LANES,
    strip: true,
};

/// Places `blocks` in lanes, cluster by cluster: blocks that overlap take
/// the first free lane, folded as `folding` says.
fn place(date: NaiveDate, mut blocks: Vec<Placed>, folding: Folding) -> Vec<BlockVm> {
    blocks.sort_by(|a, b| {
        (a.top, &a.block.title, &a.block.key).cmp(&(b.top, &b.block.title, &b.block.key))
    });
    let mut placed = Vec::new();
    let mut cluster: Vec<(u8, Placed)> = Vec::new();
    let mut cluster_end = 0u16;
    for block in blocks {
        if !cluster.is_empty() && block.top >= cluster_end {
            placed.extend(fold(date, std::mem::take(&mut cluster), folding));
        }
        let lane = free_lane(&cluster, block.top);
        cluster_end = if cluster.is_empty() {
            block.end
        } else {
            cluster_end.max(block.end)
        };
        cluster.push((lane, block));
    }
    placed.extend(fold(date, cluster, folding));
    placed
}

/// The first lane whose last block ends by `top`.
fn free_lane(cluster: &[(u8, Placed)], top: u16) -> u8 {
    (0u8..)
        .find(|lane| {
            cluster
                .iter()
                .filter(|(l, _)| l == lane)
                .all(|(_, placed)| placed.end <= top)
        })
        .unwrap_or(0)
}

/// One cluster's blocks with their places, folded as `folding` says.
fn fold(date: NaiveDate, cluster: Vec<(u8, Placed)>, folding: Folding) -> Vec<BlockVm> {
    let Folding { most, keep, strip } = folding;
    let needed = cluster.iter().map(|(lane, _)| lane + 1).max().unwrap_or(0);
    let folds = needed > most;
    let lanes = if folds { keep + 1 } else { needed };
    let where_ = |lane: u8| {
        if strip {
            BlockPlace::Strip { lane, lanes }
        } else {
            BlockPlace::Lane { lane, lanes }
        }
    };
    let (kept, folded): (Vec<_>, Vec<_>) = cluster
        .into_iter()
        .partition(|(lane, _)| !folds || *lane < keep);
    let mut blocks: Vec<BlockVm> = kept
        .into_iter()
        .map(|(lane, placed)| BlockVm {
            place: where_(lane),
            ..placed.block
        })
        .collect();
    if !folded.is_empty() {
        let folded: Vec<Placed> = folded.into_iter().map(|(_, placed)| placed).collect();
        blocks.push(more(date, &folded, where_(keep), strip));
    }
    blocks
}

/// The More of `folded`, spanning only their minutes.
fn more(date: NaiveDate, folded: &[Placed], place: BlockPlace, strip: bool) -> BlockVm {
    let top = folded.iter().map(|placed| placed.top).min().unwrap_or(0);
    let end = folded.iter().map(|placed| placed.end).max().unwrap_or(top);
    let count = folded.len();
    let mut parts = vec![format!("{count} more:")];
    parts.extend(
        folded
            .iter()
            .take(LISTED_MAX)
            .map(|placed| sentence(&placed.block.text)),
    );
    parts.extend(and_more(count.saturating_sub(LISTED_MAX)));
    let opens: Vec<CalendarItem> = folded
        .iter()
        .flat_map(|placed| placed.items.iter().cloned())
        .collect();
    let prefix = if strip { "bands-more" } else { "more" };
    BlockVm {
        key: format!("{prefix}-{date}-{top}"),
        routine: None,
        top,
        end,
        place,
        kind: BlockKind::More {
            count: u32::try_from(count).unwrap_or(u32::MAX),
        },
        title: more_title(count),
        text: parts.join(" "),
        token: "muted-foreground",
        filled: false,
        trouble: folded.iter().any(|placed| placed.block.trouble),
        opens,
    }
}

/// A More's title: `{n} more`.
pub fn more_title(count: usize) -> String {
    format!("{count} more")
}
