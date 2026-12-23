//! Due times: a schedule's lines read in its zone.
//!
//! Each civil time a line names is read in the zone:
//! - a time that happens once is that instant;
//! - a time that happens twice, when clocks go back, is the first;
//! - a time clocks skip, when they go forward, is the gap's end: the zone's
//!   own transition, found from the reading at the gap's later offset,
//!   which always comes before it.
//!
//! Instants that two lines, or two times of one line, share are one due
//! time.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Months, Utc};
use helmsmith_protocol::routine::{
    RoutineField, RoutineProblem, RoutineSchedule, MAX_TIMES, NEVER_RUNS_YEARS,
};
use jiff::civil::{Date, DateTime as Civil};
use jiff::tz::{AmbiguousOffset, TimeZone};
use jiff::Timestamp;

use super::cron::CronLine;
use super::zones;

/// A schedule read: its zone, the zone's name as the data spells it, and
/// its lines.
#[derive(Clone)]
pub struct Schedule {
    zone: TimeZone,
    zone_name: String,
    lines: Vec<CronLine>,
}

/// Its count of lines only: a zone and a line never reach a log.
impl fmt::Debug for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Schedule")
            .field("lines", &self.lines.len())
            .finish_non_exhaustive()
    }
}

impl Schedule {
    /// Reads a stored or offered schedule: its zone, then its count of
    /// lines, then each line.
    ///
    /// # Errors
    ///
    /// A [`RoutineProblem`] on the field `Zone` or `Times`, with its
    /// sentence; a line's is led by "Line N: " when there are several.
    pub fn parse(schedule: &RoutineSchedule) -> Result<Schedule, RoutineProblem> {
        let Some((zone, zone_name)) = zones::zone(&schedule.zone) else {
            return Err(RoutineProblem {
                field: RoutineField::Zone,
                message: format!("{} is not a time zone this runtime knows.", schedule.zone),
            });
        };
        if !(1..=MAX_TIMES).contains(&schedule.times.len()) {
            return Err(RoutineProblem {
                field: RoutineField::Times,
                message: format!("A schedule has 1 to {MAX_TIMES} lines."),
            });
        }
        let several = schedule.times.len() > 1;
        let mut lines = Vec::with_capacity(schedule.times.len());
        for (n, text) in schedule.times.iter().enumerate() {
            match CronLine::parse(text) {
                Ok(line) => lines.push(line),
                Err(e) => {
                    let message = if several {
                        format!("Line {}: {}", n + 1, e.message)
                    } else {
                        e.message
                    };
                    return Err(RoutineProblem {
                        field: RoutineField::Times,
                        message,
                    });
                }
            }
        }
        Ok(Schedule {
            zone,
            zone_name,
            lines,
        })
    }

    /// The zone's name, as the zone data spells it.
    pub fn zone_name(&self) -> &str {
        &self.zone_name
    }

    /// The zone.
    pub fn zone(&self) -> &TimeZone {
        &self.zone
    }

    /// The lines, in their order.
    pub fn lines(&self) -> &[CronLine] {
        &self.lines
    }

    /// This schedule with only its line at `index`.
    pub(crate) fn only_line(&self, index: usize) -> Schedule {
        Schedule {
            zone: self.zone.clone(),
            zone_name: self.zone_name.clone(),
            lines: self.lines.get(index).cloned().into_iter().collect(),
        }
    }

    /// The first due instant strictly after `after`, within
    /// `NEVER_RUNS_YEARS` of it; `None` past that.
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let until = years_after(after)?;
        self.due_between(after, until).next()
    }

    /// Every due instant in (`after`, `until`], ascending, each instant
    /// once.
    pub fn due_between(
        &self,
        after: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> impl Iterator<Item = DateTime<Utc>> + '_ {
        let span = to_timestamp(after).zip(to_timestamp(until));
        let lines = span
            .map(|(after, until)| {
                self.lines
                    .iter()
                    .map(|line| LineDue::new(line, &self.zone, after, until))
                    .map(|mut due| (due.next(), due))
                    .collect()
            })
            .unwrap_or_default();
        Merged { lines, last: None }
    }

    /// `at` as "YYYY-MM-DDTHH:MM" in this schedule's zone.
    pub fn local(&self, at: DateTime<Utc>) -> String {
        local_text(&self.zone, at)
    }
}

/// `at` as "YYYY-MM-DDTHH:MM" in `zone`.
pub fn local_text(zone: &TimeZone, at: DateTime<Utc>) -> String {
    let Some(ts) = to_timestamp(at) else {
        return String::new();
    };
    let civil = zone.to_datetime(ts);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        civil.year(),
        civil.month(),
        civil.day(),
        civil.hour(),
        civil.minute()
    )
}

/// `at` plus `NEVER_RUNS_YEARS` calendar years.
pub(crate) fn years_after(at: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let months = u32::try_from(NEVER_RUNS_YEARS * 12).ok()?;
    at.checked_add_months(Months::new(months))
}

/// `at` minus `NEVER_RUNS_YEARS` calendar years.
pub(crate) fn years_before(at: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let months = u32::try_from(NEVER_RUNS_YEARS * 12).ok()?;
    at.checked_sub_months(Months::new(months))
}

pub(crate) fn to_timestamp(at: DateTime<Utc>) -> Option<Timestamp> {
    let nanos = i32::try_from(at.timestamp_subsec_nanos()).ok()?;
    Timestamp::new(at.timestamp(), nanos).ok()
}

pub(crate) fn from_timestamp(ts: Timestamp) -> Option<DateTime<Utc>> {
    let nanos = u32::try_from(ts.subsec_nanosecond()).ok()?;
    DateTime::from_timestamp(ts.as_second(), nanos)
}

/// The instant a civil time in `zone` is due at, by the rules above.
pub(crate) fn resolve(zone: &TimeZone, civil: Civil) -> Option<Timestamp> {
    match zone.to_ambiguous_timestamp(civil).offset() {
        AmbiguousOffset::Unambiguous { offset } => offset.to_timestamp(civil).ok(),
        AmbiguousOffset::Fold { before, after } => {
            let first = before.to_timestamp(civil).ok()?;
            let second = after.to_timestamp(civil).ok()?;
            Some(first.min(second))
        }
        AmbiguousOffset::Gap { before, after } => {
            let early = after.to_timestamp(civil).ok()?;
            let late = before.to_timestamp(civil).ok()?;
            match zone.following(early).next() {
                Some(change) if change.timestamp() >= early && change.timestamp() <= late => {
                    Some(change.timestamp())
                }
                // Never expected: the reading before the gap is at or after
                // its end, so the due time is late but never lost.
                _ => {
                    static WARNED: AtomicBool = AtomicBool::new(false);
                    if !WARNED.swap(true, Ordering::Relaxed) {
                        tracing::warn!(
                            "a daylight-saving gap had no transition in the bundled data"
                        );
                    }
                    Some(late)
                }
            }
        }
    }
}

/// The civil times `line` names on `date`, each read in `zone`, in civil
/// order (which is their instants' order).
pub(crate) fn day_instants(line: &CronLine, zone: &TimeZone, date: Date) -> Vec<Timestamp> {
    let weekday = u8::try_from(date.weekday().to_sunday_zero_offset()).unwrap_or(0);
    let (Ok(month), Ok(day)) = (u8::try_from(date.month()), u8::try_from(date.day())) else {
        return Vec::new();
    };
    if !line.matches_date(month, day, weekday) {
        return Vec::new();
    }
    let mut instants = Vec::new();
    for hour in line.hours() {
        for minute in line.minutes() {
            let (Ok(h), Ok(m)) = (i8::try_from(hour), i8::try_from(minute)) else {
                continue;
            };
            let Ok(civil) = Civil::new(date.year(), date.month(), date.day(), h, m, 0, 0) else {
                continue;
            };
            if let Some(ts) = resolve(zone, civil) {
                instants.push(ts);
            }
        }
    }
    instants
}

/// One line's due instants in (`after`, `until`], walking its zone's civil
/// dates from the day before `after`'s to the day after `until`'s.
struct LineDue<'a> {
    line: &'a CronLine,
    zone: &'a TimeZone,
    next_date: Option<Date>,
    last_date: Date,
    after: Timestamp,
    until: Timestamp,
    day: std::vec::IntoIter<Timestamp>,
}

impl<'a> LineDue<'a> {
    fn new(line: &'a CronLine, zone: &'a TimeZone, after: Timestamp, until: Timestamp) -> Self {
        let first = zone.to_datetime(after).date();
        let last = zone.to_datetime(until).date();
        LineDue {
            line,
            zone,
            next_date: Some(first.yesterday().unwrap_or(first)),
            last_date: last.tomorrow().unwrap_or(last),
            after,
            until,
            day: Vec::new().into_iter(),
        }
    }
}

impl Iterator for LineDue<'_> {
    type Item = Timestamp;

    fn next(&mut self) -> Option<Timestamp> {
        loop {
            if let Some(ts) = self.day.next() {
                if ts <= self.after {
                    continue;
                }
                if ts > self.until {
                    self.next_date = None;
                    self.day = Vec::new().into_iter();
                    return None;
                }
                return Some(ts);
            }
            let date = self.next_date?;
            if date > self.last_date {
                self.next_date = None;
                return None;
            }
            self.next_date = date.tomorrow().ok();
            self.day = day_instants(self.line, self.zone, date).into_iter();
        }
    }
}

/// The lines' due instants merged in order, each instant once.
struct Merged<'a> {
    lines: Vec<(Option<Timestamp>, LineDue<'a>)>,
    last: Option<Timestamp>,
}

impl Iterator for Merged<'_> {
    type Item = DateTime<Utc>;

    fn next(&mut self) -> Option<DateTime<Utc>> {
        loop {
            let (head, due) = self
                .lines
                .iter_mut()
                .filter(|(head, _)| head.is_some())
                .min_by_key(|(head, _)| *head)?;
            let ts = (*head)?;
            *head = due.next();
            if self.last == Some(ts) {
                continue;
            }
            self.last = Some(ts);
            if let Some(at) = from_timestamp(ts) {
                return Some(at);
            }
        }
    }
}

#[cfg(test)]
mod tests;
