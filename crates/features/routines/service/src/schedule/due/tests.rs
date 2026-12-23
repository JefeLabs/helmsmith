use chrono::{DateTime, Duration, Utc};
use helmsmith_protocol::routine::{MissedRuns, RoutineField, RoutineSchedule};

use super::*;
use crate::schedule::zones::{database, zone};

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn schedule(zone_name: &str, lines: &[&str]) -> Schedule {
    Schedule::parse(&RoutineSchedule {
        zone: zone_name.to_owned(),
        times: lines.iter().map(|l| (*l).to_owned()).collect(),
        missed: MissedRuns::Once,
    })
    .unwrap_or_else(|p| panic!("{zone_name} {lines:?}: {}", p.message))
}

fn between(s: &Schedule, after: &str, until: &str) -> Vec<DateTime<Utc>> {
    s.due_between(t(after), t(until)).collect()
}

/// The local day `date` (YYYY-MM-DD) in the schedule's zone, as the span
/// (its first instant minus a second, the next day's first instant minus a
/// second].
fn local_day(zone_name: &str, date: &str) -> (DateTime<Utc>, DateTime<Utc>) {
    let (tz, _) = zone(zone_name).unwrap_or_else(|| panic!("{zone_name}"));
    let day: jiff::civil::Date = date.parse().unwrap_or_else(|e| panic!("{date}: {e}"));
    let start = |d: jiff::civil::Date| {
        let ts = d
            .to_zoned_datetime(tz.clone())
            .unwrap_or_else(|e| panic!("{e}"))
            .timestamp();
        DateTime::from_timestamp(ts.as_second(), 0).unwrap_or_else(|| panic!("{ts}"))
            - Duration::seconds(1)
    };
    let next = day.tomorrow().unwrap_or_else(|e| panic!("{e}"));
    (start(day), start(next))
}

fn on_local_day(zone_name: &str, lines: &[&str], date: &str) -> Vec<DateTime<Utc>> {
    let s = schedule(zone_name, lines);
    let (after, until) = local_day(zone_name, date);
    s.due_between(after, until).collect()
}

#[test]
fn a_skipped_time_fires_once_when_the_gap_ends() {
    let s = schedule("America/New_York", &["30 2 * * *"]);
    assert_eq!(
        s.next_after(t("2027-03-13T12:00:00Z")),
        Some(t("2027-03-14T07:00:00Z"))
    );
    assert_eq!(
        s.next_after(t("2027-03-14T07:00:00Z")),
        Some(t("2027-03-15T06:30:00Z"))
    );
    assert_eq!(
        s.next_after(t("2027-03-12T12:00:00Z")),
        Some(t("2027-03-13T07:30:00Z"))
    );
}

#[test]
fn two_due_times_in_a_gap_are_one() {
    let after = "2027-03-14T00:00:00Z";
    let until = "2027-03-15T00:00:00Z";
    let two = schedule("America/New_York", &["30 2 * * *", "0 3 * * *"]);
    assert_eq!(between(&two, after, until), [t("2027-03-14T07:00:00Z")]);
    let stepped = schedule("America/New_York", &["*/15 2 * * *"]);
    assert_eq!(between(&stepped, after, until), [t("2027-03-14T07:00:00Z")]);
}

#[test]
fn a_time_twice_at_fall_back_fires_at_the_first() {
    assert_eq!(
        on_local_day("America/New_York", &["30 1 * * *"], "2027-11-07"),
        [t("2027-11-07T05:30:00Z")]
    );
}

#[test]
fn the_second_pass_of_a_fold_fires_nothing() {
    let s = schedule("America/New_York", &["*/15 1 * * *"]);
    assert_eq!(
        s.next_after(t("2027-11-07T06:10:00Z")),
        Some(t("2027-11-08T06:00:00Z"))
    );
}

#[test]
fn london_follows_its_own_days() {
    assert_eq!(
        on_local_day("Europe/London", &["30 1 * * *"], "2027-03-28"),
        [t("2027-03-28T01:00:00Z")]
    );
    assert_eq!(
        on_local_day("Europe/London", &["30 1 * * *"], "2027-10-31"),
        [t("2027-10-31T00:30:00Z")]
    );
}

#[test]
fn a_half_hour_shift_gap_and_fold() {
    assert_eq!(
        on_local_day("Australia/Lord_Howe", &["15 2 * * *"], "2027-10-03"),
        [t("2027-10-02T15:30:00Z")]
    );
    assert_eq!(
        on_local_day("Australia/Lord_Howe", &["45 1 * * *"], "2027-04-04"),
        [t("2027-04-03T14:45:00Z")]
    );
}

#[test]
fn a_midnight_gap_fires_when_the_day_starts() {
    assert_eq!(
        on_local_day(
            "America/Santiago",
            &["0 0 * * *", "30 0 * * *"],
            "2027-09-05"
        ),
        [t("2027-09-05T04:00:00Z")]
    );
}

#[test]
fn the_first_minute_of_a_gap_is_never_lost() {
    let cases = [
        (
            "America/New_York",
            "0 2 * * *",
            "2027-03-14",
            "2027-03-14T07:00:00Z",
        ),
        (
            "Europe/London",
            "0 1 * * *",
            "2027-03-28",
            "2027-03-28T01:00:00Z",
        ),
        (
            "America/Santiago",
            "0 0 * * *",
            "2027-09-05",
            "2027-09-05T04:00:00Z",
        ),
        (
            "Australia/Lord_Howe",
            "0 2 * * *",
            "2027-10-03",
            "2027-10-02T15:30:00Z",
        ),
    ];
    for (zone_name, line, date, due) in cases {
        assert_eq!(
            on_local_day(zone_name, &[line], date),
            [t(due)],
            "{zone_name} {line} {date}"
        );
        let s = schedule(zone_name, &[line]);
        assert_eq!(
            s.next_after(t(due) - Duration::minutes(1)),
            Some(t(due)),
            "{zone_name} {line}"
        );
    }
}

#[test]
fn due_times_across_a_gap_s_first_minute_ascend() {
    let s = schedule("America/New_York", &["0 2 * * *"]);
    let due = between(&s, "2026-10-01T00:00:00Z", "2027-04-01T00:00:00Z");
    assert!(due.windows(2).all(|w| w[0] < w[1]), "{due:?}");
    // 2026-10-01 to 2027-03-31: one a local day, 182 days.
    assert_eq!(due.len(), 182);
    let fall_back: Vec<_> = due
        .iter()
        .filter(|d| d.date_naive().to_string() == "2026-11-01")
        .collect();
    assert_eq!(fall_back, [&t("2026-11-01T07:00:00Z")]);
    assert!(!due.contains(&t("2026-11-01T06:00:00Z")));
    assert!(due.contains(&t("2027-03-14T07:00:00Z")));
}

#[test]
fn every_n_hours_counts_local_hours() {
    let s = schedule("America/New_York", &["0 0,6,12,18 * * *"]);
    assert_eq!(
        between(&s, "2027-03-14T00:00:00Z", "2027-03-15T00:00:00Z"),
        [
            t("2027-03-14T05:00:00Z"),
            t("2027-03-14T10:00:00Z"),
            t("2027-03-14T16:00:00Z"),
            t("2027-03-14T22:00:00Z"),
        ]
    );
}

#[test]
fn a_schedule_that_never_runs_has_no_next() {
    let never = schedule("UTC", &["0 0 31 2 *"]);
    assert_eq!(never.next_after(t("2027-01-01T00:00:00Z")), None);
    let leap = schedule("America/New_York", &["0 9 29 2 *"]);
    assert_eq!(
        leap.next_after(t("2027-03-01T00:00:00Z")),
        Some(t("2028-02-29T14:00:00Z"))
    );
}

#[test]
fn a_zone_is_saved_as_the_data_spells_it() {
    assert_eq!(
        schedule("america/new_york", &["0 9 * * *"]).zone_name(),
        "America/New_York"
    );
    assert_eq!(schedule("UTC", &["0 9 * * *"]).zone_name(), "UTC");
    for name in ["Mars/Olympus", "Etc/Unknown", "etc/unknown"] {
        let refused = Schedule::parse(&RoutineSchedule {
            zone: name.to_owned(),
            times: vec!["0 9 * * *".to_owned()],
            missed: MissedRuns::Once,
        });
        let problem = refused
            .err()
            .unwrap_or_else(|| panic!("{name} was accepted"));
        assert_eq!(problem.field, RoutineField::Zone, "{name}");
        assert_eq!(
            problem.message,
            format!("{name} is not a time zone this runtime knows.")
        );
    }
}

#[test]
fn a_line_s_problem_names_its_line_among_several() {
    let refused = |times: &[&str]| {
        Schedule::parse(&RoutineSchedule {
            zone: "UTC".to_owned(),
            times: times.iter().map(|l| (*l).to_owned()).collect(),
            missed: MissedRuns::Once,
        })
        .err()
        .unwrap_or_else(|| panic!("{times:?} was accepted"))
    };
    let one = refused(&["60 * * * *"]);
    assert_eq!(one.field, RoutineField::Times);
    assert_eq!(one.message, "The minute field: 60 is out of range (0-59).");
    let two = refused(&["0 9 * * *", "0 24 * * *"]);
    assert_eq!(
        two.message,
        "Line 2: The hour field: 24 is out of range (0-23)."
    );
    for times in [&[][..], &["0 9 * * *"; 9][..]] {
        let count = refused(times);
        assert_eq!(count.field, RoutineField::Times);
        assert_eq!(count.message, "A schedule has 1 to 8 lines.");
    }
}

#[test]
fn zones_come_from_the_bundled_data() {
    assert!(database().available().count() >= 400);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/schedule");
    let forbidden = [
        "tz::db()",
        "TimeZone::get(",
        "TimeZone::system",
        "in_tz(",
        "Zoned::now",
        "Zoned::from_str",
        "parse::<Zoned>",
        "parse::<jiff::Zoned>",
        "ZonedDateTime::now",
        "ZonedDateTime::from_str",
        "parse::<ZonedDateTime>",
        "parse::<jiff::ZonedDateTime>",
    ];
    let mut read = 0;
    let mut pending = vec![root];
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{e}"));
        for entry in entries {
            let path = entry.unwrap_or_else(|e| panic!("{e}")).path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name == "tests.rs" || !name.ends_with(".rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
            read += 1;
            for word in forbidden {
                assert!(!text.contains(word), "{} holds {word}", path.display());
            }
        }
    }
    assert!(read >= 3, "{read}");
}

#[test]
fn local_times_are_written_in_the_zone() {
    let s = schedule("America/New_York", &["0 9 * * *"]);
    assert_eq!(s.local(t("2027-03-14T07:00:00Z")), "2027-03-14T03:00");
}
