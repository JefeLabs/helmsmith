//! A schedule in words: the daemon's preset as a sentence, else its lines,
//! with the zone's short name.

use helmsmith_protocol::routine::{
    ClockTime, DayOfWeek, MissedRuns, RoutineSchedule, SchedulePreset,
};
use helmsmith_routines_model::schedule_words::{schedule_text, zone_short};

fn at(hour: u8, minute: u8) -> ClockTime {
    ClockTime { hour, minute }
}

fn in_zone(zone: &str, lines: &[&str]) -> RoutineSchedule {
    RoutineSchedule {
        zone: zone.into(),
        times: lines.iter().map(|line| (*line).to_owned()).collect(),
        missed: MissedRuns::Once,
    }
}

#[test]
fn schedule_sentences() {
    let ny = in_zone("America/New_York", &["50 8 * * 1-5"]);
    let utc = in_zone("UTC", &["30 * * * *"]);
    let cases: Vec<(Option<RoutineSchedule>, Option<SchedulePreset>, &str)> = vec![
        (None, None, "On demand"),
        (
            Some(ny.clone()),
            Some(SchedulePreset::Weekdays { at: at(8, 50) }),
            "Weekdays at 8:50 AM · New York",
        ),
        (
            Some(ny.clone()),
            Some(SchedulePreset::Weekly {
                day: DayOfWeek::Sunday,
                at: at(9, 0),
            }),
            "Every Sunday at 9:00 AM · New York",
        ),
        (
            Some(utc),
            Some(SchedulePreset::EveryHours {
                hours: 1,
                from: at(0, 30),
            }),
            "Every hour at :30 · UTC",
        ),
        (
            Some(ny.clone()),
            Some(SchedulePreset::EveryHours {
                hours: 6,
                from: at(2, 0),
            }),
            "Every 6 hours from 2:00 AM · New York",
        ),
        (
            Some(ny.clone()),
            Some(SchedulePreset::Monthly {
                day: 15,
                at: at(8, 0),
            }),
            "Monthly on day 15 at 8:00 AM · New York",
        ),
        (
            Some(ny.clone()),
            Some(SchedulePreset::TimesOfDay {
                times: vec![at(9, 0), at(13, 0), at(17, 0)],
            }),
            "Every day at 9:00 AM, 1:00 PM and 5:00 PM · New York",
        ),
        (
            Some(in_zone("America/New_York", &["0 9 */2 * *"])),
            None,
            "Custom: 0 9 */2 * * · New York",
        ),
        (
            Some(in_zone("America/New_York", &["0 9 * * 1", "30 17 15 * *"])),
            None,
            "Custom: 2 lines · New York",
        ),
        (
            Some(in_zone("America/New_York", &["0 9 * * MON-FRI"])),
            Some(SchedulePreset::Weekdays { at: at(9, 0) }),
            "Weekdays at 9:00 AM · New York",
        ),
        (
            Some(in_zone("Europe/Lisbon", &["0 0 * * *"])),
            Some(SchedulePreset::Daily { at: at(0, 0) }),
            "Every day at 12:00 AM · Lisbon",
        ),
    ];
    for (schedule, preset, want) in cases {
        assert_eq!(schedule_text(schedule.as_ref(), preset.as_ref()), want);
    }
    assert_eq!(zone_short("America/Argentina/Buenos_Aires"), "Buenos Aires");
    assert_eq!(zone_short("UTC"), "UTC");
}
