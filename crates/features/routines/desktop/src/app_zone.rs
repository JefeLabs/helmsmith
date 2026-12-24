//! This computer's time zone, by its IANA name, for a new routine's zone
//! and the schedule check's "here", and its first day of the week, for the
//! calendar: a port, so no test reads the machine's.

/// This computer's IANA zone name.
pub trait AppZone {
    /// The name ("America/New_York"); `None` when it cannot be read.
    fn name(&self) -> Option<String>;
    /// This Mac's first day of the week (System Settings → General →
    /// Language & Region); `None` when it cannot be read.
    fn first_weekday(&self) -> Option<chrono::Weekday> {
        None
    }
}

/// The operating system's zone, as `iana-time-zone` reads it.
pub struct SystemZone;

impl AppZone for SystemZone {
    fn name(&self) -> Option<String> {
        match iana_time_zone::get_timezone() {
            Ok(name) => Some(name),
            Err(error) => {
                tracing::warn!(error = %error, "this computer's time zone could not be read");
                None
            }
        }
    }

    fn first_weekday(&self) -> Option<chrono::Weekday> {
        system_first_weekday()
    }
}

/// The current calendar's first weekday, which follows the person's
/// Language & Region setting: 1 is Sunday … 7 is Saturday.
#[cfg(target_os = "macos")]
fn system_first_weekday() -> Option<chrono::Weekday> {
    let calendar = objc2_core_foundation::CFCalendar::current()?;
    weekday_of(calendar.first_weekday())
}

#[cfg(not(target_os = "macos"))]
fn system_first_weekday() -> Option<chrono::Weekday> {
    None
}

/// A calendar's weekday number (1 is Sunday … 7 is Saturday).
pub fn weekday_of(number: isize) -> Option<chrono::Weekday> {
    use chrono::Weekday;
    match number {
        1 => Some(Weekday::Sun),
        2 => Some(Weekday::Mon),
        3 => Some(Weekday::Tue),
        4 => Some(Weekday::Wed),
        5 => Some(Weekday::Thu),
        6 => Some(Weekday::Fri),
        7 => Some(Weekday::Sat),
        _ => None,
    }
}
