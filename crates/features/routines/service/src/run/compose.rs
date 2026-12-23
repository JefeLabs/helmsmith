//! A run's message, title and slug. The message is the routine's prompt with
//! `{now}` and `{last_run}` filled in; every other brace is text. Times are
//! written in the routine's zone, or in UTC for a routine with no schedule.

use chrono::{DateTime, Utc};
use helmsmith_protocol::ids::RoutineRunId;

use crate::schedule::due::Schedule;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `at`'s civil date and time where the routine runs: year, month, day and
/// "HH:MM", and the zone's name.
fn civil(at: DateTime<Utc>, zone: Option<&Schedule>) -> (String, String, String) {
    match zone {
        Some(schedule) => {
            // "YYYY-MM-DDTHH:MM" in the schedule's zone.
            let local = schedule.local(at);
            let (date, time) = local.split_once('T').unwrap_or((local.as_str(), ""));
            (
                date.to_owned(),
                time.to_owned(),
                schedule.zone_name().to_owned(),
            )
        }
        None => (
            at.format("%Y-%m-%d").to_string(),
            at.format("%H:%M").to_string(),
            "UTC".to_owned(),
        ),
    }
}

/// `at` as "YYYY-MM-DD HH:MM <zone>".
fn stamp(at: DateTime<Utc>, zone: Option<&Schedule>) -> String {
    let (date, time, name) = civil(at, zone);
    format!("{date} {time} {name}")
}

/// The routine's prompt with `{now}` and `{last_run}` (the newest earlier
/// start, or `never`) filled in. Nothing else is read as a placeholder.
pub(crate) fn compose_message(
    prompt: &str,
    now: DateTime<Utc>,
    last_run: Option<DateTime<Utc>>,
    zone: Option<&Schedule>,
) -> String {
    let last = last_run.map_or_else(|| "never".to_owned(), |at| stamp(at, zone));
    prompt
        .replace("{now}", &stamp(now, zone))
        .replace("{last_run}", &last)
}

/// A run's intent's title: `{label} · {Mon D}`, the date where the routine
/// runs.
pub(crate) fn run_title(label: &str, now: DateTime<Utc>, zone: Option<&Schedule>) -> String {
    let (date, _, _) = civil(now, zone);
    let mut parts = date.split('-').skip(1);
    let month = parts
        .next()
        .and_then(|m| m.parse::<usize>().ok())
        .and_then(|m| MONTHS.get(m.wrapping_sub(1)))
        .copied()
        .unwrap_or("");
    let day = parts
        .next()
        .and_then(|d| d.parse::<u32>().ok())
        .unwrap_or_default();
    format!("{label} · {month} {day}")
}

/// A run's intent's slug: `routine-{YYYYMMDD}-{the run id's first 6 hex
/// digits}`. The label is never in it, so it never reaches a branch name.
pub(crate) fn run_slug(now: DateTime<Utc>, zone: Option<&Schedule>, run: RoutineRunId) -> String {
    let (date, _, _) = civil(now, zone);
    let hex: String = run
        .to_string()
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(6)
        .collect();
    format!("routine-{}-{hex}", date.replace('-', ""))
}
