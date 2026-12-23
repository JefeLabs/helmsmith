//! The schedule's part of the form: each preset's lines, a time that does
//! not read, Custom's rows, an edit opened on the daemon's preset, a due time
//! in both zones, and the check's rounds.

use chrono::{DateTime, FixedOffset, Utc};
use helmsmith_protocol::routine::{
    ClockTime, DayOfWeek, DueTime, MissedRuns, RoutineField, RoutineSchedule, SchedulePreset,
};
use helmsmith_routines_model::form_vm::When;
use helmsmith_routines_model::schedule_form::{
    clock_of, due_text, schedule_of, when_of, CheckRound, PresetDraft, PresetKind,
};

fn lines(when: When) -> Vec<String> {
    schedule_of(&when, "UTC", MissedRuns::Once)
        .unwrap_or_else(|e| panic!("{e:?}"))
        .unwrap_or_else(|| panic!("a schedule"))
        .times
}

fn preset(kind: PresetKind) -> PresetDraft {
    PresetDraft::new(kind)
}

#[test]
fn each_preset_writes_its_lines() {
    let at = |hour, minute| ClockTime { hour, minute };
    let mut daily = preset(PresetKind::Daily);
    daily.at = "8:50".into();
    assert_eq!(
        lines(When::Preset(daily)),
        SchedulePreset::Daily { at: at(8, 50) }
            .lines()
            .unwrap_or_default()
    );
    let mut weekly = preset(PresetKind::Weekly);
    weekly.day = DayOfWeek::Sunday;
    assert_eq!(
        lines(When::Preset(weekly)),
        SchedulePreset::Weekly {
            day: DayOfWeek::Sunday,
            at: at(9, 0)
        }
        .lines()
        .unwrap_or_default()
    );
    let mut hours = preset(PresetKind::EveryHours);
    hours.at = "02:00".into();
    assert_eq!(lines(When::Preset(hours)), ["0 2,8,14,20 * * *"]);
    let mut monthly = preset(PresetKind::Monthly);
    monthly.month_day = 15;
    assert_eq!(lines(When::Preset(monthly)), ["0 9 15 * *"]);
    assert_eq!(
        lines(When::Preset(preset(PresetKind::Weekdays))),
        ["0 9 * * 1-5"]
    );
    assert_eq!(
        lines(When::Preset(preset(PresetKind::TimesOfDay))),
        ["0 9 * * *", "0 17 * * *"]
    );
}

#[test]
fn a_time_that_does_not_read_is_a_times_problem() {
    for typed in ["24:00", "9.50", "", "9:5", "12:60"] {
        let mut daily = preset(PresetKind::Daily);
        daily.at = typed.into();
        let problems = schedule_of(&When::Preset(daily), "UTC", MissedRuns::Once)
            .err()
            .unwrap_or_default();
        assert_eq!(problems.len(), 1, "{typed:?}");
        assert_eq!(problems[0].field, RoutineField::Times);
    }
    assert_eq!(
        clock_of("08:50"),
        Some(ClockTime {
            hour: 8,
            minute: 50
        })
    );
    assert_eq!(
        clock_of("8:50"),
        Some(ClockTime {
            hour: 8,
            minute: 50
        })
    );
    assert_eq!(
        clock_of("23:59"),
        Some(ClockTime {
            hour: 23,
            minute: 59
        })
    );
}

#[test]
fn custom_text_is_one_line_per_row() {
    assert_eq!(
        lines(When::Custom("  0 9 * * 1-5 \n\n30 17 15 * *\n  ".into())),
        ["0 9 * * 1-5", "30 17 15 * *"]
    );
}

#[test]
fn an_edit_opens_on_the_preset_the_daemon_found() {
    let schedule = RoutineSchedule {
        zone: "UTC".into(),
        times: vec!["0 9 * * MON-FRI".into()],
        missed: MissedRuns::Once,
    };
    let when = when_of(
        Some(&schedule),
        Some(&SchedulePreset::Weekdays {
            at: ClockTime { hour: 9, minute: 0 },
        }),
    );
    let When::Preset(draft) = when else {
        panic!("a preset: {when:?}");
    };
    assert_eq!(
        (draft.kind, draft.at.as_str()),
        (PresetKind::Weekdays, "09:00")
    );
}

#[test]
fn without_a_preset_an_edit_opens_on_custom() {
    let schedule = RoutineSchedule {
        zone: "UTC".into(),
        times: vec!["0 9 */2 * *".into(), "30 17 * * 0".into()],
        missed: MissedRuns::Skip,
    };
    assert_eq!(
        when_of(Some(&schedule), None),
        When::Custom("0 9 */2 * *\n30 17 * * 0".into())
    );
    assert_eq!(when_of(None, None), When::OnDemand);
}

/// A due time at `at`, read in the routine's zone (`zone` hours off UTC) and
/// in this computer's (`here` hours).
fn due(at: DateTime<Utc>, zone: i32, here: i32) -> DueTime {
    let local = |hours: i32| {
        let offset = FixedOffset::east_opt(hours * 3600).unwrap_or_else(|| panic!("an offset"));
        at.with_timezone(&offset)
            .format("%Y-%m-%dT%H:%M")
            .to_string()
    };
    DueTime {
        at,
        local: local(zone),
        app_local: Some(local(here)),
    }
}

#[test]
fn due_times_are_said_in_both_zones() {
    // 08:50 in New York (UTC-5 in December) on Tuesday 2026-12-29.
    let ny = "2026-12-29T13:50:00Z"
        .parse::<DateTime<Utc>>()
        .unwrap_or_else(|e| panic!("{e}"));
    let day = ny
        .with_timezone(&FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("NY")))
        .format("%a")
        .to_string();
    assert_eq!(
        due_text(&due(ny, -5, 0)),
        format!("{day}, Dec 29 at 8:50 AM (1:50 PM here)"),
        "Lisbon"
    );
    // 08:50 in Tokyo (UTC+9) on Tuesday is Monday 6:50 PM in New York.
    let tokyo = "2026-12-28T23:50:00Z"
        .parse::<DateTime<Utc>>()
        .unwrap_or_else(|e| panic!("{e}"));
    let there =
        tokyo.with_timezone(&FixedOffset::east_opt(9 * 3600).unwrap_or_else(|| panic!("Tokyo")));
    let here =
        tokyo.with_timezone(&FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("NY")));
    assert_eq!(
        due_text(&due(tokyo, 9, -5)),
        format!(
            "{}, Dec 29 at 8:50 AM ({} 6:50 PM here)",
            there.format("%a"),
            here.format("%a")
        )
    );
    assert_eq!(
        due_text(&due(ny, -5, -5)),
        format!("{day}, Dec 29 at 8:50 AM"),
        "the same zone"
    );
}

#[test]
fn only_the_newest_round_is_taken() {
    let mut round = CheckRound::default();
    round.edited();
    let first = round.start();
    round.edited();
    let second = round.start();
    assert!(!round.take(first), "an older round's answer");
    assert!(round.waiting());
    assert!(round.take(second));
    assert!(!round.waiting());
}

#[test]
fn an_edit_waits_before_the_pause_ends() {
    let mut round = CheckRound::default();
    assert!(!round.waiting());
    round.edited();
    assert!(round.waiting(), "from the key, before any round");
    let n = round.start();
    round.edited();
    assert!(
        !round.take(n),
        "a newer edit waits: the answer is not taken"
    );
    assert!(round.waiting());
}
