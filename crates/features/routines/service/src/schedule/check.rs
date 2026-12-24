//! The schedule's check before a save: it reads, it runs, its runs are 15
//! minutes apart; then its preset, its next due times, its runs a day and
//! its warnings.
//!
//! Spacing is read in two sets, never mixed in one list:
//! - **civil days:** every (month, day, weekday) a date can have, 29
//!   February included, with the date that follows it, as civil minutes.
//!   Where a zone's offset does not change, civil spacing is real spacing,
//!   so this is exact on every day but a change day, in every year;
//! - **change windows:** for each offset change of the zone in the 12
//!   months after now, the real instants of the local day before, the day
//!   of and the day after it.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Duration, Months, NaiveDate, Utc};
use helmsmith_protocol::prompt_operation::{CapSetting, AUTOMATIC_RUNS_A_DAY};
use helmsmith_protocol::routine::{
    DueTime, RoutineField, RoutineProblem, RoutineSchedule, ScheduleCheck, ScheduleWarning,
    WarningCode, DEFAULT_RUNS_A_DAY, MIN_SPACING_MINUTES,
};
use jiff::tz::TimeZone;
use jiff::Timestamp;

use super::cron::CronLine;
use super::due::{day_instants, local_text, to_timestamp, years_after, Schedule};
use super::preset::preset_of;
use super::zones;

/// How far ahead the zone's offset changes are read.
pub const CHANGE_WINDOW_MONTHS: u32 = 12;
/// How many due times the check gives.
const NEXT_COUNT: usize = 5;
/// The minutes of a day.
const DAY_MINUTES: u16 = 24 * 60;
/// How far ahead a date with a given month, day and weekday is looked for:
/// every one comes back within 400 years.
const SEARCH_DAYS: i64 = 400 * 366;

/// What the check reads.
pub struct CheckInput<'a> {
    pub schedule: &'a RoutineSchedule,
    pub runs_a_day: &'a CapSetting,
    /// The app's zone, to give each due time in it too.
    pub app_zone: Option<&'a str>,
    /// The other enabled routines' counted runs a day.
    pub others_a_day: u32,
    pub now: DateTime<Utc>,
}

/// The check's answer; the first problem wins, and with one, only
/// `problem` is set.
pub fn check_schedule(input: CheckInput<'_>) -> ScheduleCheck {
    let refused = |problem: RoutineProblem| ScheduleCheck {
        problem: Some(problem),
        preset: None,
        next: Vec::new(),
        runs_a_day: 0,
        warnings: Vec::new(),
    };
    let schedule = match Schedule::parse(input.schedule) {
        Ok(schedule) => schedule,
        Err(problem) => return refused(problem),
    };
    if let Some(problem) = never_runs(&schedule, input.now) {
        return refused(problem);
    }
    let mut days = DayTimes::new(schedule.lines());
    if let Some(problem) = days
        .civil_spacing(input.now)
        .or_else(|| window_spacing(&schedule, input.now))
    {
        return refused(problem);
    }
    let app_zone = input
        .app_zone
        .and_then(zones::zone)
        .filter(|(_, name)| name != schedule.zone_name());
    let next = years_after(input.now)
        .map(|until| {
            schedule
                .due_between(input.now, until)
                .take(NEXT_COUNT)
                .map(|at| DueTime {
                    at,
                    local: schedule.local(at),
                    app_local: app_zone.as_ref().map(|(zone, _)| local_text(zone, at)),
                })
                .collect()
        })
        .unwrap_or_default();
    let runs = days.busiest();
    let mut warnings = Vec::new();
    if let Some(cap) = cap_of(input.runs_a_day) {
        if runs > cap {
            let stops = days.stops_at(cap);
            warnings.push(ScheduleWarning {
                code: WarningCode::OverRoutineCap,
                message: format!(
                    "Runs {runs} times a day, but its cap is {cap} a day: on such a day it \
                     stops at {stops}."
                ),
            });
        }
    }
    let total = input
        .others_a_day
        .saturating_add(counted(runs, input.runs_a_day));
    if total > AUTOMATIC_RUNS_A_DAY {
        warnings.push(ScheduleWarning {
            code: WarningCode::OverDaemonCeiling,
            message: format!(
                "Enabled routines are scheduled for {total} runs a day together, more than the \
                 {AUTOMATIC_RUNS_A_DAY} this runtime starts in a day. Alert operations share \
                 those {AUTOMATIC_RUNS_A_DAY}."
            ),
        });
    }
    ScheduleCheck {
        problem: None,
        preset: preset_of(schedule.lines()),
        next,
        runs_a_day: runs,
        warnings,
    }
}

/// The most distinct civil times on one day, over every (month, day,
/// weekday) a date can have.
pub fn runs_a_day(lines: &[CronLine]) -> u32 {
    DayTimes::new(lines).busiest()
}

/// What a routine counts toward the daemon's runs a day: its runs a day,
/// held to its own cap; `no_limit` counts them all.
pub fn counted_a_day(lines: &[CronLine], cap: &CapSetting) -> u32 {
    counted(runs_a_day(lines), cap)
}

fn counted(runs: u32, cap: &CapSetting) -> u32 {
    cap_of(cap).map_or(runs, |cap| runs.min(cap))
}

/// A routine's own cap over 24 hours; `None`: no limit. The gate and the
/// calendar both read it.
pub(crate) fn cap_of(cap: &CapSetting) -> Option<u32> {
    match cap {
        CapSetting::Default => Some(DEFAULT_RUNS_A_DAY),
        CapSetting::Limit(n) => Some(*n),
        CapSetting::NoLimit => None,
    }
}

fn times_problem(message: String) -> RoutineProblem {
    RoutineProblem {
        field: RoutineField::Times,
        message,
    }
}

/// A line with no due time within 5 years of `now`.
fn never_runs(schedule: &Schedule, now: DateTime<Utc>) -> Option<RoutineProblem> {
    let count = schedule.lines().len();
    let silent = (0..count).find(|i| schedule.only_line(*i).next_after(now).is_none())?;
    Some(times_problem(if count == 1 {
        "This schedule never runs.".to_owned()
    } else {
        format!("Line {} never runs.", silent + 1)
    }))
}

/// A date's month, day and weekday (Sunday 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DayKey {
    pub month: u8,
    pub day: u8,
    pub weekday: u8,
}

impl DayKey {
    fn of(date: NaiveDate) -> DayKey {
        DayKey {
            month: u8::try_from(date.month()).unwrap_or(0),
            day: u8::try_from(date.day()).unwrap_or(0),
            weekday: u8::try_from(date.weekday().num_days_from_sunday()).unwrap_or(0),
        }
    }

    /// Every key a date can have, in calendar order: month, day, then
    /// weekday from Sunday.
    fn every() -> impl Iterator<Item = DayKey> {
        (1..=12u8).flat_map(|month| {
            (1..=days_in(month)).flat_map(move |day| {
                (0..7u8).map(move |weekday| DayKey {
                    month,
                    day,
                    weekday,
                })
            })
        })
    }

    /// The keys of the date that can follow this one: 28 February is
    /// followed by 29 February or 1 March.
    fn following(self) -> Vec<DayKey> {
        let weekday = (self.weekday + 1) % 7;
        let next = |month: u8, day: u8| DayKey {
            month,
            day,
            weekday,
        };
        if self.month == 2 && self.day == 28 {
            return vec![next(2, 29), next(3, 1)];
        }
        if self.day < days_in(self.month) {
            vec![next(self.month, self.day + 1)]
        } else if self.month == 12 {
            vec![next(1, 1)]
        } else {
            vec![next(self.month + 1, 1)]
        }
    }
}

/// A month's most days, 29 for February.
fn days_in(month: u8) -> u8 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A set of a day's minutes, 0 to 1 439.
#[derive(Clone, Copy, Default)]
struct Minutes([u64; 23]);

impl Minutes {
    fn of(line: &CronLine) -> Minutes {
        let mut set = Minutes::default();
        for hour in line.hours() {
            for minute in line.minutes() {
                let at = usize::from(hour) * 60 + usize::from(minute);
                set.0[at / 64] |= 1 << (at % 64);
            }
        }
        set
    }

    fn union(mut self, other: &Minutes) -> Minutes {
        for (word, more) in self.0.iter_mut().zip(other.0) {
            *word |= more;
        }
        self
    }

    fn list(&self) -> Vec<u16> {
        (0..DAY_MINUTES)
            .filter(|at| self.0[usize::from(*at) / 64] & (1 << (at % 64)) != 0)
            .collect()
    }
}

/// The civil times of each day key, worked out once for each set of lines
/// that match a date together.
struct DayTimes<'a> {
    lines: &'a [CronLine],
    sets: Vec<Minutes>,
    by_lines: HashMap<u32, Vec<u16>>,
}

impl<'a> DayTimes<'a> {
    fn new(lines: &'a [CronLine]) -> DayTimes<'a> {
        DayTimes {
            lines,
            sets: lines.iter().map(Minutes::of).collect(),
            by_lines: HashMap::new(),
        }
    }

    /// The lines that run on a date with this key, as bits.
    fn lines_on(&self, key: DayKey) -> u32 {
        self.lines
            .iter()
            .take(32)
            .enumerate()
            .filter(|(_, line)| line.matches_date(key.month, key.day, key.weekday))
            .fold(0, |mask, (i, _)| mask | 1 << i)
    }

    /// The day's civil minutes, ascending.
    fn times(&mut self, key: DayKey) -> &[u16] {
        let mask = self.lines_on(key);
        let sets = &self.sets;
        self.by_lines.entry(mask).or_insert_with(|| {
            sets.iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .fold(Minutes::default(), |all, (_, set)| all.union(set))
                .list()
        })
    }

    fn busiest(&mut self) -> u32 {
        DayKey::every()
            .map(|key| self.times(key).len())
            .max()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    }

    /// The civil time past the cap on the first busiest day, in calendar
    /// order: when such a day stops.
    fn stops_at(&mut self, cap: u32) -> String {
        let busiest = self.busiest();
        let at = DayKey::every().find_map(|key| {
            let times = self.times(key);
            (u32::try_from(times.len()).ok() == Some(busiest))
                .then(|| times.get(usize::try_from(cap).ok()?).copied())
                .flatten()
        });
        at.map(clock).unwrap_or_default()
    }

    /// The civil pass: the first pair of runs closer than the smallest
    /// spacing, on the soonest date from `now` it falls on.
    fn civil_spacing(&mut self, now: DateTime<Utc>) -> Option<RoutineProblem> {
        let mut within: HashMap<DayKey, (u16, u16)> = HashMap::new();
        let mut across: HashSet<(DayKey, DayKey)> = HashSet::new();
        for key in DayKey::every() {
            let times = self.times(key).to_vec();
            if let Some(pair) = times.windows(2).find(|w| too_close(w[0], w[1])) {
                within.insert(key, (pair[0], pair[1]));
            }
            let Some(&last) = times.last() else {
                continue;
            };
            for next in key.following() {
                if let Some(&first) = self.times(next).first() {
                    if too_close(last, first + DAY_MINUTES) {
                        across.insert((key, next));
                    }
                }
            }
        }
        if within.is_empty() && across.is_empty() {
            return None;
        }
        let today = now.date_naive();
        for n in 0..SEARCH_DAYS {
            let date = today + Duration::days(n);
            let key = DayKey::of(date);
            if let Some(&(a, b)) = within.get(&key) {
                return Some(spacing_problem(b - a, (date, a), (date, b)));
            }
            let next_date = date + Duration::days(1);
            let next = DayKey::of(next_date);
            if across.contains(&(key, next)) {
                let last = self.times(key).last().copied().unwrap_or(0);
                let first = self.times(next).first().copied().unwrap_or(0);
                return Some(spacing_problem(
                    first + DAY_MINUTES - last,
                    (date, last),
                    (next_date, first),
                ));
            }
        }
        Some(times_problem(format!(
            "Two runs would come closer than {MIN_SPACING_MINUTES} minutes apart; runs must be \
             at least {MIN_SPACING_MINUTES} minutes apart."
        )))
    }
}

fn too_close(earlier: u16, later: u16) -> bool {
    i64::from(later - earlier) < MIN_SPACING_MINUTES
}

/// "HH:MM" of a minute of the day.
fn clock(at: u16) -> String {
    format!("{:02}:{:02}", at / 60, at % 60)
}

fn spacing_problem(
    minutes: u16,
    (first_date, first): (NaiveDate, u16),
    (second_date, second): (NaiveDate, u16),
) -> RoutineProblem {
    spacing_sentence(
        i64::from(minutes),
        (first_date.format("%Y-%m-%d").to_string(), clock(first)),
        (second_date.format("%Y-%m-%d").to_string(), clock(second)),
    )
}

fn spacing_sentence(
    minutes: i64,
    (first_date, first): (String, String),
    (second_date, second): (String, String),
) -> RoutineProblem {
    let when = if first_date == second_date {
        format!("on {first_date} at {first} and {second}")
    } else {
        format!("on {first_date} at {first} and {second_date} at {second}")
    };
    times_problem(format!(
        "Two runs would come {minutes} minutes apart, {when}; runs must be at least \
         {MIN_SPACING_MINUTES} minutes apart."
    ))
}

/// The windows pass: for each offset change of the zone in the 12 months
/// after `now`, the real instants of the local day before, the day of and
/// the day after it; the first pair closer than the smallest spacing.
fn window_spacing(schedule: &Schedule, now: DateTime<Utc>) -> Option<RoutineProblem> {
    let zone = schedule.zone();
    let start = to_timestamp(now)?;
    let end = to_timestamp(now.checked_add_months(Months::new(CHANGE_WINDOW_MONTHS))?)?;
    let changes: Vec<Timestamp> = zone
        .following(start)
        .map(|change| change.timestamp())
        .take_while(|at| *at <= end)
        .collect();
    for change in changes {
        let day = zone.to_datetime(change).date();
        let days = [day.yesterday().ok(), Some(day), day.tomorrow().ok()];
        let mut instants: Vec<Timestamp> = days
            .into_iter()
            .flatten()
            .flat_map(|date| {
                schedule
                    .lines()
                    .iter()
                    .flat_map(move |line| day_instants(line, zone, date))
            })
            .collect();
        instants.sort_unstable();
        instants.dedup();
        let close = instants
            .windows(2)
            .find(|w| w[1].as_second() - w[0].as_second() < MIN_SPACING_MINUTES * 60);
        if let Some(pair) = close {
            let minutes = (pair[1].as_second() - pair[0].as_second()) / 60;
            return Some(spacing_sentence(
                minutes,
                local_parts(zone, pair[0]),
                local_parts(zone, pair[1]),
            ));
        }
    }
    None
}

/// An instant's local date and "HH:MM" in `zone`.
fn local_parts(zone: &TimeZone, at: Timestamp) -> (String, String) {
    let civil = zone.to_datetime(at);
    (
        format!(
            "{:04}-{:02}-{:02}",
            civil.year(),
            civil.month(),
            civil.day()
        ),
        format!("{:02}:{:02}", civil.hour(), civil.minute()),
    )
}

#[cfg(test)]
mod tests;
