//! What the calendar's month draws: one cell per day of its whole weeks,
//! each with the daemon's count for that day and its marks. Nothing is
//! counted here: the daemon's day facts are drawn as they are.

use chrono::{Datelike, NaiveDate, TimeDelta};
use helmsmith_desktop_model::times::LocalZone;
use helmsmith_protocol::prompt_operation::AUTOMATIC_RUNS_A_DAY;
use helmsmith_protocol::routine::{DayFacts, OutcomeCounts, RunOutcome, ScheduleDays};

use crate::calendar_vm::{counts_text, cut_text, LEGEND, NEAR_DAY_STARTS, NO_ROUTINES_TEXT};

/// A month with nothing in it.
pub const EMPTY_MONTH_TEXT: &str = "Nothing is due this month, and no routine ran.";

/// What the month draws.
#[derive(Debug, Clone, PartialEq)]
pub struct MonthVm {
    pub title: String,
    pub weeks: Vec<Vec<CellVm>>,
    pub cut: Option<String>,
    pub empty: Option<&'static str>,
}

/// One day's cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellVm {
    pub date: NaiveDate,
    pub in_month: bool,
    pub today: bool,
    /// Blank at 0; `{n}+` when the day was not counted to its end.
    pub count: String,
    pub marks: Vec<DayMark>,
    /// The cell's name and tooltip.
    pub text: String,
}

/// A mark on a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayMark {
    Trouble,
    Waiting,
    BusyHour,
    NearLimit,
    OverLimit,
}

/// A month's title: `January 2027`.
pub fn month_title(year: i32, month: u32) -> String {
    NaiveDate::from_ymd_opt(year, month, 1)
        .map(|first| first.format("%B %Y").to_string())
        .unwrap_or_default()
}

/// The words a mark adds to a day's name, each ending in `.`: the legend's
/// labels (for trouble, those of the trouble outcomes the day holds).
fn mark_words(mark: DayMark, counts: &OutcomeCounts) -> Vec<String> {
    let label = |id: &str| {
        LEGEND
            .iter()
            .find(|key| key.id == id)
            .map_or_else(String::new, |key| format!("{}.", key.label))
    };
    match mark {
        DayMark::Trouble => [
            (RunOutcome::Skipped, "skipped"),
            (RunOutcome::Missed, "missed"),
            (RunOutcome::NotRun, "not-run"),
        ]
        .into_iter()
        .filter(|(outcome, _)| counts.of(*outcome) > 0)
        .map(|(_, id)| label(id))
        .collect(),
        DayMark::Waiting => vec![label("waiting")],
        DayMark::BusyHour => vec![label("busy-hour")],
        DayMark::NearLimit | DayMark::OverLimit => vec![label("near-limit")],
    }
}

/// A day's marks, from its facts.
fn marks_of(facts: &DayFacts) -> Vec<DayMark> {
    [
        (facts.counts.trouble() > 0, DayMark::Trouble),
        (facts.counts.waiting > 0, DayMark::Waiting),
        (!facts.busy.is_empty(), DayMark::BusyHour),
        (
            (NEAR_DAY_STARTS..=AUTOMATIC_RUNS_A_DAY).contains(&facts.starts),
            DayMark::NearLimit,
        ),
        (facts.starts > AUTOMATIC_RUNS_A_DAY, DayMark::OverLimit),
    ]
    .into_iter()
    .filter_map(|(on, mark)| on.then_some(mark))
    .collect()
}

/// A day's cell: `{Mon, Jan 11}: {n} times ({counts})` or `: nothing`, then
/// each mark's words; a day not counted to its end says `{n}+ times`.
fn cell(date: NaiveDate, facts: &DayFacts, month: u32, today: NaiveDate) -> CellVm {
    let total = facts.counts.total();
    let plus = if facts.complete { "" } else { "+" };
    let day = date.format("%a, %b %-d");
    let mut text = if total == 0 && facts.complete {
        format!("{day}: nothing")
    } else {
        format!(
            "{day}: {total}{plus} times ({})",
            counts_text(&facts.counts)
        )
    };
    let marks = marks_of(facts);
    for words in marks
        .iter()
        .flat_map(|mark| mark_words(*mark, &facts.counts))
    {
        text = format!("{}. {words}", text.trim_end_matches('.'));
    }
    if !facts.complete {
        text = format!(
            "{}. Too many times to count them all.",
            text.trim_end_matches('.')
        );
    }
    CellVm {
        date,
        in_month: date.month() == month,
        today: date == today,
        count: match (total, facts.complete) {
            (0, true) => String::new(),
            (n, true) => n.to_string(),
            (n, false) => format!("{n}+"),
        },
        marks,
        text,
    }
}

/// The month `month` drawn over `grid` (its first day and length) from the
/// daemon's `days`.
pub fn month_vm(
    days: &ScheduleDays,
    grid: (NaiveDate, u32),
    month: u32,
    routines_listed: bool,
    today: NaiveDate,
    zone: &dyn LocalZone,
) -> MonthVm {
    let (first, length) = grid;
    let missing = DayFacts::default();
    let cells: Vec<CellVm> = (0..length)
        .map(|i| {
            let date = first + TimeDelta::days(i64::from(i));
            let facts = usize::try_from(i)
                .ok()
                .and_then(|i| days.days.get(i))
                .unwrap_or(&missing);
            cell(date, facts, month, today)
        })
        .collect();
    let counted = days.days.iter().any(|day| day.counts.total() > 0);
    let empty = (!counted).then_some(if routines_listed {
        EMPTY_MONTH_TEXT
    } else {
        NO_ROUTINES_TEXT
    });
    let year = (first + TimeDelta::days(7)).year();
    MonthVm {
        title: month_title(year, month),
        weeks: cells.chunks(7).map(<[CellVm]>::to_vec).collect(),
        cut: days.cut.as_ref().map(|cut| cut_text(cut, zone, true)),
        empty,
    }
}
