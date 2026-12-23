//! The form's presets, read back from cron lines.
//!
//! A line is read by the days it runs, not by how its day fields are
//! written: `"0 9 15 * 0-6"` runs every day (either day field matching is
//! enough), so it reads as a daily preset, not a monthly one.

use helmsmith_protocol::routine::{
    ClockTime, DayOfWeek, SchedulePreset, EVERY_HOURS, MAX_TIMES, MONTHLY_LAST_DAY,
};

use super::cron::CronLine;

/// Every month's bit, 1 to 12.
const ALL_MONTHS: u16 = 0x1ffe;
/// Monday to Friday's bits, Sunday 0.
const WEEKDAYS: u8 = 0b0011_1110;

/// The days a line runs on, when a preset can say them.
enum Days {
    Every,
    /// Only on these weekdays (bits, Sunday 0), whatever the date.
    Weekdays(u8),
    /// Only on this day of the month, whatever the weekday.
    MonthDay(u8),
}

/// The preset `lines` are, if any.
pub fn preset_of(lines: &[CronLine]) -> Option<SchedulePreset> {
    match lines {
        [line] => one_line(line),
        _ if (2..=MAX_TIMES).contains(&lines.len()) => times_of_day(lines),
        _ => None,
    }
}

fn one_line(line: &CronLine) -> Option<SchedulePreset> {
    let days = days_of(line)?;
    let minute = single(line.minute_set())?;
    let hours: Vec<u8> = line.hours().collect();
    let one_hour = |hour: &u8| ClockTime {
        hour: *hour,
        minute,
    };
    match (days, hours.as_slice()) {
        (Days::Every, [hour]) => Some(SchedulePreset::Daily { at: one_hour(hour) }),
        (Days::Weekdays(WEEKDAYS), [hour]) => {
            Some(SchedulePreset::Weekdays { at: one_hour(hour) })
        }
        (Days::Weekdays(days), [hour]) if days.count_ones() == 1 => {
            let day = DayOfWeek::ALL.into_iter().find(|d| days == 1 << d.number())?;
            Some(SchedulePreset::Weekly {
                day,
                at: one_hour(hour),
            })
        }
        (Days::MonthDay(day), [hour]) if day <= MONTHLY_LAST_DAY => {
            Some(SchedulePreset::Monthly {
                day,
                at: one_hour(hour),
            })
        }
        (Days::Every, hours) => every_hours(hours, minute),
        _ => None,
    }
}

/// Hours an even step apart around the day: every N hours.
fn every_hours(hours: &[u8], minute: u8) -> Option<SchedulePreset> {
    let count = u8::try_from(hours.len()).ok()?;
    if count < 2 || 24 % count != 0 {
        return None;
    }
    let step = 24 / count;
    if !EVERY_HOURS.contains(&step) || !hours.windows(2).all(|w| w[1] - w[0] == step) {
        return None;
    }
    Some(SchedulePreset::EveryHours {
        hours: step,
        from: ClockTime {
            hour: hours[0],
            minute,
        },
    })
}

/// 2 to 8 lines, each once a day every day.
fn times_of_day(lines: &[CronLine]) -> Option<SchedulePreset> {
    let mut times = Vec::with_capacity(lines.len());
    for line in lines {
        let Days::Every = days_of(line)? else {
            return None;
        };
        times.push(ClockTime {
            hour: single(u64::from(line.hour_set()))?,
            minute: single(line.minute_set())?,
        });
    }
    times.sort_unstable();
    times.dedup();
    match times[..] {
        [at] => Some(SchedulePreset::Daily { at }),
        _ => Some(SchedulePreset::TimesOfDay { times }),
    }
}

/// The days `line` runs on, read over every day of the month and weekday;
/// `None` when no preset says them (some months only, or a mix of dates and
/// weekdays).
fn days_of(line: &CronLine) -> Option<Days> {
    if line.month_set() != ALL_MONTHS {
        return None;
    }
    // Every month is in the line, so January's 31 days stand for them all.
    let runs = |day: u8, weekday: u8| line.matches_date(1, day, weekday);
    let mut weekdays = 0u8;
    let mut by_weekday = true;
    for weekday in 0..7 {
        let first = runs(1, weekday);
        if (2..=31).any(|day| runs(day, weekday) != first) {
            by_weekday = false;
            break;
        }
        if first {
            weekdays |= 1 << weekday;
        }
    }
    if by_weekday {
        return match weekdays {
            0 => None,
            0x7f => Some(Days::Every),
            days => Some(Days::Weekdays(days)),
        };
    }
    let mut days = Vec::new();
    for day in 1..=31 {
        let first = runs(day, 0);
        if (1..7).any(|weekday| runs(day, weekday) != first) {
            return None;
        }
        if first {
            days.push(day);
        }
    }
    match days[..] {
        [day] => Some(Days::MonthDay(day)),
        _ => None,
    }
}

/// The one bit set in `set`, if only one is.
fn single(set: u64) -> Option<u8> {
    if set.count_ones() == 1 {
        u8::try_from(set.trailing_zeros()).ok()
    } else {
        None
    }
}
