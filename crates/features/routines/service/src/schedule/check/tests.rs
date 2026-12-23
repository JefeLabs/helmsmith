use chrono::{DateTime, Utc};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{
    ClockTime, DayOfWeek, MissedRuns, RoutineField, RoutineSchedule, ScheduleCheck, SchedulePreset,
    WarningCode,
};

use super::*;
use crate::schedule::cron::CronLine;
use crate::schedule::preset::preset_of;

const NOW: &str = "2027-01-10T00:00:00Z";

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn sched(zone: &str, lines: &[&str]) -> RoutineSchedule {
    RoutineSchedule {
        zone: zone.to_owned(),
        times: lines.iter().map(|l| (*l).to_owned()).collect(),
        missed: MissedRuns::Once,
    }
}

fn check_at(zone: &str, lines: &[&str], now: &str) -> ScheduleCheck {
    check_schedule(CheckInput {
        schedule: &sched(zone, lines),
        runs_a_day: &CapSetting::Default,
        app_zone: None,
        others_a_day: 0,
        now: t(now),
    })
}

fn check(zone: &str, lines: &[&str]) -> ScheduleCheck {
    check_at(zone, lines, NOW)
}

/// The problem's sentence, which must be on the field `Times`.
fn refused(zone: &str, lines: &[&str]) -> String {
    refused_at(zone, lines, NOW)
}

fn refused_at(zone: &str, lines: &[&str], now: &str) -> String {
    let answer = check_at(zone, lines, now);
    let problem = answer
        .problem
        .unwrap_or_else(|| panic!("{zone} {lines:?} was accepted at {now}"));
    assert_eq!(problem.field, RoutineField::Times, "{}", problem.message);
    problem.message
}

fn accepted(zone: &str, lines: &[&str]) {
    accepted_at(zone, lines, NOW);
}

fn accepted_at(zone: &str, lines: &[&str], now: &str) {
    let answer = check_at(zone, lines, now);
    assert_eq!(
        answer.problem, None,
        "{zone} {lines:?} was refused at {now}"
    );
}

fn lines(texts: &[&str]) -> Vec<CronLine> {
    texts
        .iter()
        .map(|l| CronLine::parse(l).unwrap_or_else(|e| panic!("{l}: {}", e.message)))
        .collect()
}

fn at(hour: u8, minute: u8) -> ClockTime {
    ClockTime { hour, minute }
}

#[test]
fn runs_closer_than_15_minutes_are_refused() {
    assert!(refused("UTC", &["*/10 * * * *"]).contains("10 minutes apart"));
    accepted("UTC", &["*/15 * * * *"]);
}

#[test]
fn spacing_is_checked_on_daylight_saving_days() {
    let message = refused("America/New_York", &["55 1 * * *", "5 3 * * *"]);
    assert!(message.contains("2027-03-14"), "{message}");
    assert!(message.contains("10 minutes apart"), "{message}");
    accepted("Asia/Tokyo", &["55 1 * * *", "5 3 * * *"]);
}

#[test]
fn a_gap_joins_due_times_without_refusing() {
    accepted("America/New_York", &["*/15 2 * * *"]);
    accepted("America/New_York", &["30 2 * * *", "0 3 * * *"]);
}

#[test]
fn spacing_counts_a_day_of_month_line() {
    refused("UTC", &["*/5 * 1 * *"]);
}

#[test]
fn spacing_counts_every_date_and_weekday() {
    let february = refused("UTC", &["*/5 * */29 2 2"]);
    assert!(february.contains("2028-02-01"), "{february}");
    let march = refused("UTC", &["0 9 31 3 *", "5 9 * 3 2"]);
    assert!(march.contains("2037-03-31"), "{march}");
}

#[test]
fn civil_and_real_times_are_never_compared() {
    accepted("Europe/London", &["50 8 * * *", "0 10 * * *"]);
    accepted("America/New_York", &["0 9 * * *", "10 14 * * *"]);
    accepted("Australia/Adelaide", &["*/20 * * * *"]);
}

#[test]
fn spacing_crosses_midnight() {
    assert_eq!(
        refused("UTC", &["55 23 * * *", "5 0 * * *"]),
        "Two runs would come 10 minutes apart, on 2027-01-10 at 23:55 and 2027-01-11 at 00:05; \
         runs must be at least 15 minutes apart."
    );
}

#[test]
fn a_half_hour_shift_counts_its_real_gap() {
    assert_eq!(
        refused("Australia/Lord_Howe", &["*/20 * * * *"]),
        "Two runs would come 10 minutes apart, on 2027-10-03 at 02:30 and 02:40; \
         runs must be at least 15 minutes apart."
    );
}

#[test]
fn the_verdict_does_not_depend_on_now() {
    let refusals: [(&str, &[&str]); 6] = [
        ("UTC", &["*/10 * * * *"]),
        ("America/New_York", &["55 1 * * *", "5 3 * * *"]),
        ("UTC", &["*/5 * 1 * *"]),
        ("UTC", &["*/5 * */29 2 2"]),
        ("UTC", &["55 23 * * *", "5 0 * * *"]),
        ("Australia/Lord_Howe", &["*/20 * * * *"]),
    ];
    let acceptances: [(&str, &[&str]); 7] = [
        ("UTC", &["*/15 * * * *"]),
        ("Asia/Tokyo", &["55 1 * * *", "5 3 * * *"]),
        ("America/New_York", &["*/15 2 * * *"]),
        ("America/New_York", &["30 2 * * *", "0 3 * * *"]),
        ("Europe/London", &["50 8 * * *", "0 10 * * *"]),
        ("America/New_York", &["0 9 * * *", "10 14 * * *"]),
        ("Australia/Adelaide", &["*/20 * * * *"]),
    ];
    for now in [NOW, "2028-06-01T00:00:00Z"] {
        for (zone, times) in refusals {
            refused_at(zone, times, now);
        }
        for (zone, times) in acceptances {
            accepted_at(zone, times, now);
        }
    }
    let first = refused_at("America/New_York", &["55 1 * * *", "5 3 * * *"], NOW);
    assert!(first.contains("2027-03-14 at 01:55 and 03:05"), "{first}");
    let later = refused_at(
        "America/New_York",
        &["55 1 * * *", "5 3 * * *"],
        "2028-06-01T00:00:00Z",
    );
    assert!(later.contains("2029-03-11"), "{later}");
}

#[test]
fn a_schedule_has_one_to_eight_lines() {
    assert_eq!(refused("UTC", &[]), "A schedule has 1 to 8 lines.");
    let nine: Vec<String> = (0..9).map(|h| format!("0 {h} * * *")).collect();
    let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
    assert_eq!(refused("UTC", &nine), "A schedule has 1 to 8 lines.");
    accepted("UTC", &nine[..8]);
}

#[test]
fn a_line_that_never_runs_is_refused() {
    assert_eq!(refused("UTC", &["0 0 31 2 *"]), "This schedule never runs.");
    assert_eq!(
        refused("UTC", &["0 9 * * *", "0 0 30 2 *"]),
        "Line 2 never runs."
    );
}

#[test]
fn runs_a_day_is_the_busiest_day() {
    assert_eq!(runs_a_day(&lines(&["0 9 * * 1-5"])), 1);
    assert_eq!(runs_a_day(&lines(&["*/15 * * * *"])), 96);
    assert_eq!(runs_a_day(&lines(&["0 9 * * *", "0 9 1 * *"])), 1);
    assert_eq!(runs_a_day(&lines(&["0 9,10 * * 1", "0 11 * * 1"])), 3);
    let every = lines(&["*/15 * * * *"]);
    assert_eq!(counted_a_day(&every, &CapSetting::Default), 24);
    assert_eq!(counted_a_day(&every, &CapSetting::Limit(10)), 10);
    assert_eq!(counted_a_day(&every, &CapSetting::NoLimit), 96);
    assert_eq!(
        counted_a_day(&lines(&["0 9 * * *"]), &CapSetting::Default),
        1
    );
}

#[test]
fn over_the_routine_cap_warns() {
    let answer = check("UTC", &["*/15 * * * *"]);
    assert_eq!(answer.runs_a_day, 96);
    let warning = answer
        .warnings
        .iter()
        .find(|w| w.code == WarningCode::OverRoutineCap)
        .unwrap_or_else(|| panic!("{answer:?}"));
    assert_eq!(
        warning.message,
        "Runs 96 times a day, but its cap is 24 a day: on such a day it stops at 06:00."
    );
    let no_limit = check_schedule(CheckInput {
        schedule: &sched("UTC", &["*/15 * * * *"]),
        runs_a_day: &CapSetting::NoLimit,
        app_zone: None,
        others_a_day: 0,
        now: t(NOW),
    });
    assert!(!no_limit
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::OverRoutineCap));
}

#[test]
fn over_the_daemon_ceiling_warns() {
    let with_others = |others: u32| {
        check_schedule(CheckInput {
            schedule: &sched("UTC", &["0 */2 * * *"]),
            runs_a_day: &CapSetting::Default,
            app_zone: None,
            others_a_day: others,
            now: t(NOW),
        })
    };
    let over = with_others(40);
    let warning = over
        .warnings
        .iter()
        .find(|w| w.code == WarningCode::OverDaemonCeiling)
        .unwrap_or_else(|| panic!("{over:?}"));
    assert_eq!(
        warning.message,
        "Enabled routines are scheduled for 52 runs a day together, more than the 50 this \
         runtime starts in a day. Alert operations share those 50."
    );
    assert!(with_others(38).warnings.is_empty());
}

#[test]
fn presets_read_back() {
    let presets = [
        SchedulePreset::EveryHours {
            hours: 6,
            from: at(8, 0),
        },
        SchedulePreset::EveryHours {
            hours: 1,
            from: at(0, 30),
        },
        SchedulePreset::Weekdays { at: at(8, 50) },
        SchedulePreset::Weekly {
            day: DayOfWeek::Sunday,
            at: at(9, 0),
        },
        SchedulePreset::Monthly {
            day: 15,
            at: at(8, 0),
        },
        SchedulePreset::TimesOfDay {
            times: vec![at(17, 0), at(9, 0), at(9, 0)],
        },
        SchedulePreset::Daily { at: at(9, 5) },
    ];
    for preset in presets {
        let written = preset.lines().unwrap_or_else(|| panic!("{preset:?}"));
        let texts: Vec<&str> = written.iter().map(String::as_str).collect();
        let expected = match &preset {
            SchedulePreset::EveryHours { hours: 6, .. } => SchedulePreset::EveryHours {
                hours: 6,
                from: at(2, 0),
            },
            SchedulePreset::TimesOfDay { .. } => SchedulePreset::TimesOfDay {
                times: vec![at(9, 0), at(17, 0)],
            },
            other => other.clone(),
        };
        assert_eq!(preset_of(&lines(&texts)), Some(expected), "{texts:?}");
    }
    assert_eq!(
        preset_of(&lines(&["0 8,20 * * *"])),
        Some(SchedulePreset::EveryHours {
            hours: 12,
            from: at(8, 0)
        })
    );
    assert_eq!(
        preset_of(&lines(&["0 9 * * 7"])),
        Some(SchedulePreset::Weekly {
            day: DayOfWeek::Sunday,
            at: at(9, 0)
        })
    );
    for texts in [
        &["0 8 29 * *"][..],
        &["0 9 * * 1,3"],
        &["0 8,9 * * *"],
        &["0 9 */2 * *"],
        &["0 9 * 1-6 *"],
    ] {
        assert_eq!(preset_of(&lines(texts)), None, "{texts:?}");
    }
}

#[test]
fn a_preset_is_read_by_the_days_a_line_runs() {
    // Neither day field begins with `*`, so either matching runs: both run
    // every day.
    for text in ["0 9 15 * 0-6", "0 9 1-31 * 5"] {
        assert_eq!(
            preset_of(&lines(&[text])),
            Some(SchedulePreset::Daily { at: at(9, 0) }),
            "{text}"
        );
    }
}

#[test]
fn the_next_five_due_times() {
    let check_in = |app_zone: Option<&str>| {
        check_schedule(CheckInput {
            schedule: &sched("America/New_York", &["50 8 * * 1-5"]),
            runs_a_day: &CapSetting::Default,
            app_zone,
            others_a_day: 0,
            now: t("2027-03-12T14:00:00Z"),
        })
    };
    let answer = check_in(Some("Europe/London"));
    assert_eq!(answer.problem, None);
    assert_eq!(answer.next.len(), 5);
    assert_eq!(answer.next[0].at, t("2027-03-15T12:50:00Z"));
    assert_eq!(answer.next[0].local, "2027-03-15T08:50");
    assert_eq!(
        answer.next[0].app_local.as_deref(),
        Some("2027-03-15T12:50")
    );
    let rest: Vec<_> = answer.next[1..].iter().map(|d| d.at).collect();
    assert_eq!(
        rest,
        [
            t("2027-03-16T12:50:00Z"),
            t("2027-03-17T12:50:00Z"),
            t("2027-03-18T12:50:00Z"),
            t("2027-03-19T12:50:00Z"),
        ]
    );
    assert_eq!(
        answer.preset,
        Some(SchedulePreset::Weekdays { at: at(8, 50) })
    );
    assert_eq!(answer.runs_a_day, 1);
    let same = check_in(Some("America/New_York"));
    assert_eq!(same.next[0].app_local, None);
}
