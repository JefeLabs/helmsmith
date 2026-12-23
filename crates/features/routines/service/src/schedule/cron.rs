//! The five-field cron grammar: minute, hour, day of month, month and day
//! of week. A hand-written matcher with no time zones in it.
//!
//! An item is `*`, `n`, `a-b`, `*/s` or `a-b/s`, and a field is items
//! joined by `,`. Three-letter English month and day names, in any case,
//! may stand for a number or a range's end, and day of week 7 is Sunday.
//! When both day fields begin with something other than `*`, a date matches
//! if either does; otherwise both must (classic cron's rule).

use std::fmt;

/// One of a line's five fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CronField {
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
}

impl CronField {
    const ALL: [CronField; 5] = [
        CronField::Minute,
        CronField::Hour,
        CronField::DayOfMonth,
        CronField::Month,
        CronField::DayOfWeek,
    ];

    /// The field's name in a sentence.
    pub fn name(self) -> &'static str {
        match self {
            CronField::Minute => "minute",
            CronField::Hour => "hour",
            CronField::DayOfMonth => "day of month",
            CronField::Month => "month",
            CronField::DayOfWeek => "day of week",
        }
    }

    /// The numbers the field takes as written: day of week's 7 is Sunday.
    fn range(self) -> (u8, u8) {
        match self {
            CronField::Minute => (0, 59),
            CronField::Hour => (0, 23),
            CronField::DayOfMonth => (1, 31),
            CronField::Month => (1, 12),
            CronField::DayOfWeek => (0, 7),
        }
    }

    /// The numbers `*` stands for.
    fn star(self) -> (u8, u8) {
        match self {
            CronField::DayOfWeek => (0, 6),
            other => other.range(),
        }
    }

    /// The names the field takes, the first standing for its lowest number.
    fn names(self) -> &'static [&'static str] {
        match self {
            CronField::Month => &[
                "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
            ],
            CronField::DayOfWeek => &["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
            CronField::Minute | CronField::Hour | CronField::DayOfMonth => &[],
        }
    }
}

/// Why a line was refused: the field, when one is to blame, and a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronError {
    pub field: Option<CronField>,
    pub message: String,
}

impl fmt::Display for CronError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

const FIVE_FIELDS: &str =
    "A line has five fields: minute, hour, day of month, month and day of week.";
const UNSUPPORTED: &str = "L, W, # and ? are not supported.";
const SHORTCUTS: &str = "Shortcuts such as @daily are not supported: write five fields.";

/// A parsed line: each field as a set of bits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronLine {
    /// Bits 0-59.
    minutes: u64,
    /// Bits 0-23.
    hours: u32,
    /// Bits 1-31.
    days: u32,
    /// Bits 1-12.
    months: u16,
    /// Bits 0-6, Sunday 0.
    weekdays: u8,
    /// The day of month field's text begins with `*`.
    days_star: bool,
    /// The day of week field's text begins with `*`.
    weekdays_star: bool,
}

impl CronLine {
    /// Reads one line.
    ///
    /// # Errors
    ///
    /// A [`CronError`] whose sentence says what is wrong: the count of
    /// fields, a shortcut, a form not supported, or a field's item.
    pub fn parse(line: &str) -> Result<CronLine, CronError> {
        let trimmed = line.trim();
        if trimmed.starts_with('@') {
            return Err(CronError {
                field: None,
                message: SHORTCUTS.to_owned(),
            });
        }
        let fields: Vec<&str> = trimmed
            .split([' ', '\t'])
            .filter(|f| !f.is_empty())
            .collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err(CronError {
                field: None,
                message: FIVE_FIELDS.to_owned(),
            });
        };
        let texts = [minute, hour, day, month, weekday];
        let mut sets = [0u64; 5];
        for (set, (field, text)) in sets.iter_mut().zip(CronField::ALL.into_iter().zip(texts)) {
            *set = parse_field(field, text)?;
        }
        let [minutes, hours, days, months, weekdays] = sets;
        // Day of week 7 is Sunday.
        let weekdays = (weekdays | (weekdays >> 7)) & 0x7f;
        Ok(CronLine {
            minutes,
            hours: narrow(hours),
            days: narrow(days),
            months: narrow(months),
            weekdays: narrow(weekdays),
            days_star: day.starts_with('*'),
            weekdays_star: weekday.starts_with('*'),
        })
    }

    /// Whether the line runs on this date, its weekday counted from Sunday
    /// (0) to Saturday (6).
    pub fn matches_date(&self, month: u8, day: u8, weekday_from_sunday: u8) -> bool {
        if !has(u64::from(self.months), month) {
            return false;
        }
        let by_day = has(u64::from(self.days), day);
        let by_weekday = has(u64::from(self.weekdays), weekday_from_sunday);
        if self.days_star || self.weekdays_star {
            by_day && by_weekday
        } else {
            by_day || by_weekday
        }
    }

    /// The hours the line runs at, ascending.
    pub fn hours(&self) -> impl Iterator<Item = u8> + '_ {
        (0..24).filter(|h| has(u64::from(self.hours), *h))
    }

    /// The minutes the line runs at, ascending.
    pub fn minutes(&self) -> impl Iterator<Item = u8> + '_ {
        (0..60).filter(|m| has(self.minutes, *m))
    }

    /// The minute field's bits, 0-59.
    pub fn minute_set(&self) -> u64 {
        self.minutes
    }

    /// The hour field's bits, 0-23.
    pub fn hour_set(&self) -> u32 {
        self.hours
    }

    /// The day of month field's bits, 1-31.
    pub fn day_set(&self) -> u32 {
        self.days
    }

    /// The month field's bits, 1-12.
    pub fn month_set(&self) -> u16 {
        self.months
    }

    /// The day of week field's bits, 0-6 with Sunday 0.
    pub fn weekday_set(&self) -> u8 {
        self.weekdays
    }

    /// Whether the day of month field's text begins with `*`.
    pub fn days_star(&self) -> bool {
        self.days_star
    }

    /// Whether the day of week field's text begins with `*`.
    pub fn weekdays_star(&self) -> bool {
        self.weekdays_star
    }
}

fn has(set: u64, bit: u8) -> bool {
    bit < 64 && set & (1 << bit) != 0
}

/// A field's bits in its own width; each field's bits fit it by its range.
fn narrow<T: TryFrom<u64> + Default>(bits: u64) -> T {
    T::try_from(bits).unwrap_or_default()
}

fn field_error(field: CronField, message: String) -> CronError {
    CronError {
        field: Some(field),
        message: format!("The {} field: {message}", field.name()),
    }
}

fn unsupported(field: CronField) -> CronError {
    CronError {
        field: Some(field),
        message: UNSUPPORTED.to_owned(),
    }
}

/// One field's bits.
fn parse_field(field: CronField, text: &str) -> Result<u64, CronError> {
    let mut bits = 0u64;
    for item in text.split(',') {
        bits |= parse_item(field, item)?;
    }
    Ok(bits)
}

/// One item's bits: `*`, `n`, `a-b`, `*/s` or `a-b/s`.
fn parse_item(field: CronField, item: &str) -> Result<u64, CronError> {
    if item.contains(['#', '?']) {
        return Err(unsupported(field));
    }
    let (span, step) = match item.split_once('/') {
        Some((span, step)) => (span, Some(step)),
        None => (item, None),
    };
    let (low, high) = if span == "*" {
        field.star()
    } else if let Some((a, b)) = span.split_once('-') {
        let low = value(field, a, item)?;
        let high = value(field, b, item)?;
        if low > high {
            return Err(field_error(field, format!("{span} runs backwards.")));
        }
        (low, high)
    } else {
        let at = value(field, span, item)?;
        if step.is_some() {
            return Err(field_error(
                field,
                "a step needs * or a range before it.".to_owned(),
            ));
        }
        (at, at)
    };
    let step = match step {
        None => 1,
        Some(text) => match text.parse::<u8>() {
            Ok(0) => {
                return Err(field_error(field, "a step is 1 or more.".to_owned()));
            }
            Ok(step) => step,
            Err(_) if text.chars().all(|c| c.is_ascii_digit()) && !text.is_empty() => u8::MAX,
            Err(_) => {
                return Err(field_error(
                    field,
                    format!("{item} is not a number, a name, * or a range."),
                ));
            }
        },
    };
    let mut bits = 0u64;
    let mut at = low;
    loop {
        bits |= 1 << at;
        match at.checked_add(step) {
            Some(next) if next <= high => at = next,
            _ => break,
        }
    }
    Ok(bits)
}

/// One number or name of a field, checked against its range.
fn value(field: CronField, text: &str, item: &str) -> Result<u8, CronError> {
    let (min, max) = field.range();
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) {
        let shown = match text.trim_start_matches('0') {
            "" => "0",
            digits => digits,
        };
        return match shown.parse::<u8>() {
            Ok(n) if (min..=max).contains(&n) => Ok(n),
            _ => Err(field_error(
                field,
                format!("{shown} is out of range ({min}-{max})."),
            )),
        };
    }
    let upper = text.to_ascii_uppercase();
    if let Some(at) = field.names().iter().position(|name| *name == upper) {
        return Ok(min + u8::try_from(at).unwrap_or(0));
    }
    if is_last_or_weekday(&upper) {
        return Err(unsupported(field));
    }
    Err(field_error(
        field,
        format!("{item} is not a number, a name, * or a range."),
    ))
}

/// Quartz's `L`, `LW`, `15W` and `5L`.
fn is_last_or_weekday(upper: &str) -> bool {
    if upper == "L" || upper == "LW" {
        return true;
    }
    let Some(digits) = upper.strip_suffix(['L', 'W']) else {
        return false;
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests;
