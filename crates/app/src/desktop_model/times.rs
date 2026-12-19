//! How the app says a time: a moment in the local zone, a date, an age.

use chrono::{DateTime, FixedOffset, NaiveTime, Utc};

/// When an intent was created, in the given zone: "Nov 26, 2026, 6:15 AM".
pub fn created_text(at: DateTime<Utc>, offset: FixedOffset) -> String {
    at.with_timezone(&offset)
        .format("%b %-d, %Y, %-I:%M %p")
        .to_string()
}

/// How long ago `since` was: "now", "5m", "4h" or "3d".
pub fn age_text(since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - since).num_seconds();
    match seconds {
        s if s < 60 => "now".to_owned(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}

/// The local time of an instant, in the zone the app shows times in: with
/// the offset the zone has at that instant, so a time on the other side of
/// a clock change reads its own hour. The app gives [`chrono::Local`]; a
/// test gives a zone of its own, never the machine's.
pub trait LocalZone {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset>;
}

/// The machine's zone, with its clock changes.
impl LocalZone for chrono::Local {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        at.with_timezone(self).fixed_offset()
    }
}

/// A zone with one offset all year.
impl LocalZone for FixedOffset {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        at.with_timezone(self)
    }
}

/// `at` in `zone`: "12:40 PM" when it is still to come today
/// ([`is_later_today`]); "Nov 30 at 12:00 AM" on any other day, and for a
/// moment that has passed, also earlier today ("Nov 28 at 9:00 AM").
pub fn moment_text(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let local = zone.local(at);
    let time = local.format("%-I:%M %p");
    if is_later_today(at, now, zone) {
        time.to_string()
    } else {
        format!("{} at {time}", local.format("%b %-d"))
    }
}

/// "at 12:40 PM", or "on Nov 30 at 12:00 AM", as [`moment_text`] reads `at`.
pub fn at_text(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let preposition = if is_later_today(at, now, zone) {
        "at"
    } else {
        "on"
    };
    format!("{preposition} {}", moment_text(at, now, zone))
}

/// Whether `at` is still to come today: not before `now`, and on the day
/// `now` is on in `zone` or exactly the midnight that ends it.
///
/// A moment that has passed reads with its date. A queued intent's reason
/// reads the last status the app has, also while it is not connected, so a
/// hold's time can be past: a day budget read on Sunday morning that ended
/// at the midnight that began Sunday must not read "at 12:00 AM", which says
/// tonight.
fn is_later_today(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> bool {
    if at < now {
        return false;
    }
    let at = zone.local(at).naive_local();
    let today = zone.local(now).date_naive();
    at.date() == today
        || today
            .succ_opt()
            .is_some_and(|tomorrow| at == tomorrow.and_time(NaiveTime::MIN))
}
