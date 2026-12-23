//! How the app says a routine's schedule: the daemon's preset as a sentence,
//! else its cron lines, with the zone's short name; and a time of day.

use helmsmith_protocol::routine::{ClockTime, DayOfWeek, RoutineSchedule, SchedulePreset};

/// A routine with no schedule.
pub const ON_DEMAND_TEXT: &str = "On demand";

/// `at` in the app's own format: "8:50 AM".
pub fn clock_text(at: ClockTime) -> String {
    let (hour, half) = match at.hour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{hour}:{:02} {half}", at.minute)
}

/// A zone's short name: its IANA name's last part, `_` read as a space
/// ("America/New_York" is "New York"; "UTC" stays).
pub fn zone_short(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// The day's name: "Sunday".
pub fn day_text(day: DayOfWeek) -> &'static str {
    match day {
        DayOfWeek::Sunday => "Sunday",
        DayOfWeek::Monday => "Monday",
        DayOfWeek::Tuesday => "Tuesday",
        DayOfWeek::Wednesday => "Wednesday",
        DayOfWeek::Thursday => "Thursday",
        DayOfWeek::Friday => "Friday",
        DayOfWeek::Saturday => "Saturday",
    }
}

/// The schedule as one sentence: the daemon's preset when it read one
/// (`Routine.preset`), else `Custom: …`; each but `On demand` ends with the
/// zone's short name.
pub fn schedule_text(
    schedule: Option<&RoutineSchedule>,
    preset: Option<&SchedulePreset>,
) -> String {
    let Some(schedule) = schedule else {
        return ON_DEMAND_TEXT.to_owned();
    };
    let said = match preset {
        Some(preset) => preset_text(preset),
        None => custom_text(&schedule.times),
    };
    format!("{said} · {}", zone_short(&schedule.zone))
}

/// A preset's sentence, without the zone.
pub fn preset_text(preset: &SchedulePreset) -> String {
    match preset {
        SchedulePreset::Daily { at } => format!("Every day at {}", clock_text(*at)),
        SchedulePreset::Weekdays { at } => format!("Weekdays at {}", clock_text(*at)),
        SchedulePreset::Weekly { day, at } => {
            format!("Every {} at {}", day_text(*day), clock_text(*at))
        }
        SchedulePreset::EveryHours { hours: 1, from } => {
            format!("Every hour at :{:02}", from.minute)
        }
        SchedulePreset::EveryHours { hours, from } => {
            format!("Every {hours} hours from {}", clock_text(*from))
        }
        SchedulePreset::Monthly { day, at } => {
            format!("Monthly on day {day} at {}", clock_text(*at))
        }
        SchedulePreset::TimesOfDay { times } => {
            let said: Vec<String> = times.iter().map(|t| clock_text(*t)).collect();
            format!("Every day at {}", joined(&said))
        }
    }
}

/// Lines no preset says: the one line, or how many.
fn custom_text(lines: &[String]) -> String {
    match lines {
        [line] => format!("Custom: {line}"),
        _ => format!("Custom: {} lines", lines.len()),
    }
}

/// "a", "a and b", "a, b and c".
fn joined(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
