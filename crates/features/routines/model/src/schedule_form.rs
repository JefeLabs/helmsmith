//! The schedule's part of a routine's form: when a routine runs, as the form
//! holds it (a preset's fields as typed, or Custom's lines), read back from
//! the daemon's preset and written as the schedule to send; a due time in
//! words; and the round of the schedule's check whose answer is taken.

use chrono::{NaiveDateTime, Timelike as _};
use helmsmith_protocol::routine::{
    ClockTime, DayOfWeek, DueTime, MissedRuns, RoutineField, RoutineSchedule, SchedulePreset,
};

use crate::form_vm::{FieldProblem, When, TIME_UNREADABLE_TEXT};
use crate::schedule_words::clock_text;

/// When's choices, after On demand and before Custom.
pub const EVERY_DAY_LABEL: &str = "Every day";
pub const WEEKDAYS_LABEL: &str = "Weekdays";
pub const EVERY_WEEK_LABEL: &str = "Every week";
pub const EVERY_FEW_HOURS_LABEL: &str = "Every few hours";
pub const EVERY_MONTH_LABEL: &str = "Every month";
pub const SEVERAL_TIMES_LABEL: &str = "Several times a day";
/// The presets' sub-labels.
pub const AT_LABEL: &str = "at";
pub const ON_LABEL: &str = "on";
pub const EVERY_LABEL: &str = "every";
pub const FROM_LABEL: &str = "from";
pub const ON_DAY_LABEL: &str = "on day";
pub const ADD_TIME_LABEL: &str = "Add a time";
/// Next runs' heading.
pub const NEXT_RUNS_LABEL: &str = "Next runs";
/// A check that failed.
pub const CHECK_FAILED_TEXT: &str =
    "The schedule could not be checked. The daemon checks it again when you save.";
/// This computer's zone could not be read.
pub const ZONE_FALLBACK_TEXT: &str =
    "Helmsmith could not read this computer's time zone, so UTC is used. Type another to change it.";

/// The fewest and most times of Several times a day.
pub const FEWEST_TIMES: usize = 2;
pub const MOST_TIMES: usize = 8;

/// Which preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetKind {
    Daily,
    Weekdays,
    Weekly,
    EveryHours,
    Monthly,
    TimesOfDay,
}

impl PresetKind {
    /// Every preset, in When's order.
    pub const ALL: [PresetKind; 6] = [
        PresetKind::Daily,
        PresetKind::Weekdays,
        PresetKind::Weekly,
        PresetKind::EveryHours,
        PresetKind::Monthly,
        PresetKind::TimesOfDay,
    ];

    /// Its choice in When.
    pub fn label(self) -> &'static str {
        match self {
            PresetKind::Daily => EVERY_DAY_LABEL,
            PresetKind::Weekdays => WEEKDAYS_LABEL,
            PresetKind::Weekly => EVERY_WEEK_LABEL,
            PresetKind::EveryHours => EVERY_FEW_HOURS_LABEL,
            PresetKind::Monthly => EVERY_MONTH_LABEL,
            PresetKind::TimesOfDay => SEVERAL_TIMES_LABEL,
        }
    }
}

/// A preset as the form holds it: every preset's fields, the times as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetDraft {
    pub kind: PresetKind,
    pub at: String,
    pub day: DayOfWeek,
    pub hours: u8,
    pub month_day: u8,
    pub times: Vec<String>,
}

impl PresetDraft {
    /// A fresh preset of `kind`: 09:00, Monday, every 6 hours, the 1st, and
    /// 09:00 and 17:00.
    pub fn new(kind: PresetKind) -> Self {
        Self {
            kind,
            at: "09:00".into(),
            day: DayOfWeek::Monday,
            hours: 6,
            month_day: 1,
            times: vec!["09:00".into(), "17:00".into()],
        }
    }

    /// The draft of the daemon's reading.
    pub fn of(preset: &SchedulePreset) -> Self {
        let typed = |at: &ClockTime| format!("{:02}:{:02}", at.hour, at.minute);
        match preset {
            SchedulePreset::Daily { at } => Self {
                at: typed(at),
                ..Self::new(PresetKind::Daily)
            },
            SchedulePreset::Weekdays { at } => Self {
                at: typed(at),
                ..Self::new(PresetKind::Weekdays)
            },
            SchedulePreset::Weekly { day, at } => Self {
                day: *day,
                at: typed(at),
                ..Self::new(PresetKind::Weekly)
            },
            SchedulePreset::EveryHours { hours, from } => Self {
                hours: *hours,
                at: typed(from),
                ..Self::new(PresetKind::EveryHours)
            },
            SchedulePreset::Monthly { day, at } => Self {
                month_day: *day,
                at: typed(at),
                ..Self::new(PresetKind::Monthly)
            },
            SchedulePreset::TimesOfDay { times } => Self {
                times: times.iter().map(typed).collect(),
                ..Self::new(PresetKind::TimesOfDay)
            },
        }
    }

    /// The preset it is, or a Times problem for a time that does not read.
    fn preset(&self) -> Result<SchedulePreset, FieldProblem> {
        let unreadable = FieldProblem {
            field: RoutineField::Times,
            message: TIME_UNREADABLE_TEXT,
        };
        let at = || clock_of(&self.at).ok_or(unreadable);
        Ok(match self.kind {
            PresetKind::Daily => SchedulePreset::Daily { at: at()? },
            PresetKind::Weekdays => SchedulePreset::Weekdays { at: at()? },
            PresetKind::Weekly => SchedulePreset::Weekly {
                day: self.day,
                at: at()?,
            },
            PresetKind::EveryHours => SchedulePreset::EveryHours {
                hours: self.hours,
                from: at()?,
            },
            PresetKind::Monthly => SchedulePreset::Monthly {
                day: self.month_day,
                at: at()?,
            },
            PresetKind::TimesOfDay => SchedulePreset::TimesOfDay {
                times: self
                    .times
                    .iter()
                    .map(|text| clock_of(text).ok_or(unreadable))
                    .collect::<Result<_, _>>()?,
            },
        })
    }
}

/// A time of day as typed: `H:MM` or `HH:MM`, 00:00 to 23:59.
pub fn clock_of(text: &str) -> Option<ClockTime> {
    let (hour, minute) = text.trim().split_once(':')?;
    let digits = |part: &str, least: usize, most: usize| {
        let fits = (least..=most).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        fits.then(|| part.parse::<u8>().ok()).flatten()
    };
    let (hour, minute) = (digits(hour, 1, 2)?, digits(minute, 2, 2)?);
    (hour <= 23 && minute <= 59).then_some(ClockTime { hour, minute })
}

/// The form's When for a routine's schedule: on demand, the daemon's preset
/// (`Routine.preset`), else its lines as Custom, one per row.
pub fn when_of(schedule: Option<&RoutineSchedule>, preset: Option<&SchedulePreset>) -> When {
    match (schedule, preset) {
        (None, _) => When::OnDemand,
        (Some(_), Some(preset)) => When::Preset(PresetDraft::of(preset)),
        (Some(schedule), None) => When::Custom(schedule.times.join("\n")),
    }
}

/// The schedule to send: none on demand; a preset's lines, or Custom's
/// non-blank lines trimmed; in `zone` with `missed`.
///
/// # Errors
/// The problems by field (`Times` for a time that does not read).
pub fn schedule_of(
    when: &When,
    zone: &str,
    missed: MissedRuns,
) -> Result<Option<RoutineSchedule>, Vec<FieldProblem>> {
    let unreadable = || {
        vec![FieldProblem {
            field: RoutineField::Times,
            message: TIME_UNREADABLE_TEXT,
        }]
    };
    let times = match when {
        When::OnDemand => return Ok(None),
        When::Custom(text) => text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect(),
        When::Preset(draft) => {
            let preset = draft.preset().map_err(|problem| vec![problem])?;
            preset.lines().ok_or_else(unreadable)?
        }
    };
    Ok(Some(RoutineSchedule {
        zone: zone.trim().to_owned(),
        times,
        missed,
    }))
}

/// A due time in words: `{Day}, {Mon} {d} at {t}` in the routine's zone,
/// then ` ({t} here)` when this computer's time differs, ` ({Day} {t} here)`
/// when its day does too.
pub fn due_text(due: &DueTime) -> String {
    let Some(local) = parse_local(&due.local) else {
        return due.local.clone();
    };
    let said = format!("{} at {}", local.format("%a, %b %-d"), time_of(local));
    match due.app_local.as_deref().and_then(parse_local) {
        Some(here) if here == local => said,
        Some(here) if here.date() == local.date() => format!("{said} ({} here)", time_of(here)),
        Some(here) => format!("{said} ({} {} here)", here.format("%a"), time_of(here)),
        None => said,
    }
}

fn time_of(at: NaiveDateTime) -> String {
    clock_text(ClockTime {
        hour: u8::try_from(at.hour()).unwrap_or(0),
        minute: u8::try_from(at.minute()).unwrap_or(0),
    })
}

fn parse_local(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").ok()
}

/// The rounds of the schedule's check: only the newest round's answer is
/// taken, and Save waits from the edit itself, not from when the pause ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CheckRound {
    newest: u64,
    /// An edit waits for a round not started yet.
    edit_waits: bool,
    /// The newest round's answer is in.
    answered: bool,
}

impl CheckRound {
    /// An edit of the schedule: the check waits from now.
    pub fn edited(&mut self) {
        self.edit_waits = true;
    }

    /// The pause ended: a round starts; its number.
    pub fn start(&mut self) -> u64 {
        self.newest += 1;
        self.edit_waits = false;
        self.answered = false;
        self.newest
    }

    /// Round `number` answered: whether it is the newest, whose answer is
    /// taken.
    pub fn take(&mut self, number: u64) -> bool {
        let newest = number == self.newest && !self.edit_waits;
        if newest {
            self.answered = true;
        }
        newest
    }

    /// An edit with no round yet, or the newest round unanswered.
    pub fn waiting(&self) -> bool {
        self.edit_waits || (self.newest > 0 && !self.answered)
    }
}
