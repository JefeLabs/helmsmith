//! The calendar's range in this computer's zone, and its reads.

mod common;

use chrono::{TimeDelta, Weekday};
use helmsmith_routines_model::calendar::{day_start, day_starts, month_grid, week_start};

use common::{d, fall_2026, offset, spring_2027, t, Changing};

#[test]
fn a_week_starts_on_the_first_weekday_given() {
    assert_eq!(week_start(d("2027-01-13"), Weekday::Mon), d("2027-01-11"));
    assert_eq!(week_start(d("2027-01-13"), Weekday::Sun), d("2027-01-10"));
    assert_eq!(week_start(d("2027-01-11"), Weekday::Mon), d("2027-01-11"));
    assert_eq!(week_start(d("2027-01-10"), Weekday::Mon), d("2027-01-04"));
}

#[test]
fn a_month_grid_is_whole_weeks() {
    assert_eq!(month_grid(2027, 2, Weekday::Mon), (d("2027-02-01"), 28));
    assert_eq!(month_grid(2027, 5, Weekday::Mon), (d("2027-04-26"), 42));
    assert_eq!(month_grid(2027, 2, Weekday::Sun), (d("2027-01-31"), 35));
}

#[test]
fn day_start_is_the_first_local_instant_of_the_day() {
    assert_eq!(
        day_start(d("2027-01-13"), &offset(-5)),
        t("2027-01-13T05:00:00Z")
    );
    // A change at 02:00: the day still begins at midnight, and the next at
    // the new offset's midnight.
    assert_eq!(
        day_start(d("2027-03-14"), &spring_2027()),
        t("2027-03-14T05:00:00Z")
    );
    assert_eq!(
        day_start(d("2027-03-15"), &spring_2027()),
        t("2027-03-15T04:00:00Z")
    );
    // A change at midnight, −03:00 to −02:00: midnight never happens, and
    // the day begins at 01:00 local.
    let at_midnight = Changing {
        before: offset(-3),
        after: offset(-2),
        at: t("2027-10-17T03:00:00Z"),
    };
    assert_eq!(
        day_start(d("2027-10-17"), &at_midnight),
        t("2027-10-17T03:00:00Z")
    );
    assert_eq!(
        day_start(d("2027-10-16"), &at_midnight),
        t("2027-10-16T03:00:00Z")
    );
    assert_eq!(
        day_start(d("2027-10-18"), &at_midnight),
        t("2027-10-18T02:00:00Z")
    );
}

#[test]
fn a_week_across_a_clock_change_starts_each_day_at_local_midnight() {
    let zone = spring_2027();
    let starts = day_starts(d("2027-03-08"), 7, &zone);
    assert_eq!(starts.len(), 8);
    for (i, start) in starts.iter().enumerate() {
        let local = chrono_local(&zone, *start);
        assert_eq!(local.format("%H:%M").to_string(), "00:00", "start {i}");
        assert_eq!(
            local.date_naive(),
            d("2027-03-08") + TimeDelta::days(i64::try_from(i).unwrap_or(0))
        );
    }
    assert_eq!(starts[0], t("2027-03-08T05:00:00Z"));
    assert_eq!(starts[6], t("2027-03-14T05:00:00Z"));
    assert_eq!(starts[7], t("2027-03-15T04:00:00Z"));
    assert_eq!(starts[7] - starts[6], TimeDelta::hours(23));
}

#[test]
fn a_month_grid_has_at_most_43_starts() {
    let zone = fall_2026();
    let (first, days) = month_grid(2026, 11, Weekday::Mon);
    assert_eq!((first, days), (d("2026-10-26"), 42));
    let starts = day_starts(first, days, &zone);
    assert_eq!(starts.len(), 43);
    assert_eq!(starts[0], t("2026-10-26T04:00:00Z"));
    assert_eq!(starts[42], t("2026-12-07T05:00:00Z"));
    assert_eq!(
        starts[42] - starts[0],
        TimeDelta::days(42) + TimeDelta::hours(1)
    );
}

fn chrono_local(
    zone: &dyn helmsmith_desktop_model::times::LocalZone,
    at: chrono::DateTime<chrono::Utc>,
) -> chrono::DateTime<chrono::FixedOffset> {
    zone.local(at)
}

use std::time::Duration;

use helmsmith_routines_model::calendar::{
    CalendarAnswer, CalendarMode, CalendarModel, CALENDAR_REREAD_GAP, CALENDAR_SETTLE,
};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The week's answer for the model's grid shown.
fn week_answer(model: &CalendarModel) -> CalendarAnswer {
    let (first, days) = model.shown();
    CalendarAnswer::Week(common::span(day_starts(first, days, &offset(-5))))
}

fn answered(model: &mut CalendarModel, at: u64) {
    let number = model.begin_read(secs(at));
    let answer = week_answer(model);
    assert!(model.take_answer(number, Ok(answer), secs(at)));
}

#[test]
fn next_and_previous_move_a_week_or_a_month() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    assert_eq!(model.mode(), CalendarMode::Week);
    assert_eq!(model.shown(), (d("2027-01-11"), 7));
    assert_eq!(model.selected_day(), d("2027-01-13"));
    assert!(model.step(true));
    assert_eq!(model.shown(), (d("2027-01-18"), 7));
    assert_eq!(model.selected_day(), d("2027-01-20"));
    assert!(model.step(false));
    assert!(model.step(false));
    assert_eq!(model.shown(), (d("2027-01-04"), 7));

    let mut model = CalendarModel::new(d("2027-01-31"), Weekday::Mon);
    assert!(model.set_mode(CalendarMode::Month));
    assert_eq!(model.selected_day(), d("2027-01-31"));
    assert_eq!(model.shown(), (d("2026-12-28"), 35));
    assert_eq!(model.month(), (2027, 1));
    assert!(model.step(true));
    assert_eq!(model.month(), (2027, 2));
    assert_eq!(model.selected_day(), d("2027-02-28"));
    assert_eq!(model.shown(), (d("2027-02-01"), 28));
    assert!(model.step(false));
    assert_eq!(model.selected_day(), d("2027-01-28"));
    assert!(model.go_today(d("2027-01-13")));
    assert_eq!(model.selected_day(), d("2027-01-13"));
    assert_eq!(model.mode(), CalendarMode::Month);
}

#[test]
fn the_selected_day_moves_the_grid_when_it_leaves_it() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    answered(&mut model, 0);
    assert!(model.move_day(4));
    assert_eq!(model.selected_day(), d("2027-01-17"));
    assert_eq!(model.shown(), (d("2027-01-11"), 7));
    assert_eq!(model.answer_number(), 1, "the same week keeps its answer");
    assert!(model.move_day(1));
    assert_eq!(model.shown(), (d("2027-01-18"), 7));
    assert!(model.answer().is_none(), "another week drops it");
    assert_eq!(model.next_read_at(), Some(Duration::ZERO));

    // In a month, a day of the grid outside the month keeps the month.
    let mut model = CalendarModel::new(d("2027-01-31"), Weekday::Sun);
    model.set_mode(CalendarMode::Month);
    assert_eq!(model.shown(), (d("2026-12-27"), 42));
    assert!(model.move_day(1));
    assert_eq!(model.selected_day(), d("2027-02-01"));
    assert_eq!(model.shown(), (d("2026-12-27"), 42));
    assert!(model.move_day(7));
    assert_eq!(model.shown(), (d("2027-01-31"), 35));
}

#[test]
fn a_day_opens_its_week() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    model.set_mode(CalendarMode::Month);
    assert!(model.open_week(d("2027-01-27")));
    assert_eq!(model.mode(), CalendarMode::Week);
    assert_eq!(model.shown(), (d("2027-01-25"), 7));
    assert_eq!(model.selected_day(), d("2027-01-27"));
    assert_eq!(model.selected_block(), 0);
}

#[test]
fn blocks_are_moved_through_in_the_day() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    assert!(!model.move_block(true, 0));
    assert!(model.move_block(true, 3));
    assert!(model.move_block(true, 3));
    assert!(!model.move_block(true, 3));
    assert_eq!(model.selected_block(), 2);
    assert!(model.move_block(false, 3));
    assert_eq!(model.selected_block(), 1);
    assert!(model.move_day(1));
    assert_eq!(model.selected_block(), 0);
    assert!(model.select_block(d("2027-01-12"), 2));
    assert_eq!(
        (model.selected_day(), model.selected_block()),
        (d("2027-01-12"), 2)
    );
    assert!(!model.select_block(d("2027-01-12"), 2));
}

#[test]
fn an_older_read_s_answer_is_dropped() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    assert_eq!(model.next_read_at(), Some(Duration::ZERO));
    let one = model.begin_read(secs(0));
    let one_answer = week_answer(&model);
    assert!(model.read_out());
    assert_eq!(model.next_read_at(), None);
    model.step(true);
    assert!(
        !model.read_out(),
        "the old week's read is no longer waited for"
    );
    let two = model.begin_read(secs(1));
    assert!(two > one);
    assert!(!model.take_answer(one, Ok(one_answer), secs(2)));
    assert!(model.answer().is_none());
    assert!(model.read_out());
    let two_answer = week_answer(&model);
    assert!(model.take_answer(two, Ok(two_answer.clone()), secs(3)));
    assert_eq!(model.answer(), Some(&two_answer));
    assert_eq!(model.answer_number(), two);
}

#[test]
fn a_reread_keeps_the_answer_shown_until_it_lands() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    answered(&mut model, 0);
    model.mark_stale(secs(20));
    let two = model.begin_read(secs(21));
    assert_eq!(model.answer_number(), 1);
    assert!(model.answer().is_some());
    let answer = week_answer(&model);
    assert!(model.take_answer(two, Ok(answer), secs(22)));
    assert_eq!(model.answer_number(), two);
}

#[test]
fn a_trigger_waits_to_settle_and_for_the_gap() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    answered(&mut model, 0);
    assert_eq!(model.next_read_at(), None);
    model.mark_stale(secs(3));
    assert_eq!(model.next_read_at(), Some(CALENDAR_REREAD_GAP));
    answered(&mut model, 10);
    assert_eq!(model.next_read_at(), None);
    model.mark_stale(secs(20));
    assert_eq!(model.next_read_at(), Some(secs(20) + CALENDAR_SETTLE));
    // A trigger while a read is out reads again after it.
    let number = model.begin_read(secs(21));
    model.mark_stale(secs(22));
    assert_eq!(model.next_read_at(), None);
    let answer = week_answer(&model);
    model.take_answer(number, Ok(answer), secs(23));
    assert_eq!(model.next_read_at(), Some(secs(33)));
}

#[test]
fn a_failed_read_waits_longer_each_time() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    let mut at = 0;
    for wait in [10, 20, 40, 80, 160, 300, 300] {
        assert_eq!(model.next_read_at().map(|w| w <= secs(at)), Some(true));
        let number = model.begin_read(secs(at));
        assert!(model.take_answer(number, Err("refused".into()), secs(at)));
        assert_eq!(model.failure(), Some("refused"));
        model.mark_stale(secs(at + 1));
        assert_eq!(model.next_read_at(), Some(secs(at + wait)), "after {at} s");
        at += wait;
    }
    model.try_again();
    assert_eq!(model.next_read_at(), Some(Duration::ZERO));
    answered(&mut model, at);
    assert_eq!(model.failure(), None);
    model.mark_stale(secs(at + 20));
    assert_eq!(model.next_read_at(), Some(secs(at + 21)));
}

#[test]
fn debug_prints_counts_only() {
    let mut model = CalendarModel::new(d("2027-01-13"), Weekday::Mon);
    let number = model.begin_read(secs(0));
    let (first, days) = model.shown();
    let mut span = common::span(day_starts(first, days, &offset(-5)));
    let routine = helmsmith_protocol::ids::RoutineId::new();
    span.runs.push(common::run(
        routine,
        "private-label",
        helmsmith_protocol::routine::RunState::Skipped,
        "2027-01-12T14:00:00Z",
        None,
    ));
    span.runs[0].reason = Some("private-reason".into());
    span.due.push(common::due(
        routine,
        "private-label",
        &["2027-01-13T14:00:00Z"],
    ));
    model.take_answer(number, Ok(CalendarAnswer::Week(span)), secs(0));
    let failed = model.begin_read(secs(1));
    model.take_answer(failed, Err("private-failure".into()), secs(1));
    let printed = format!("{model:?}");
    for word in ["private-label", "private-reason", "private-failure"] {
        assert!(!printed.contains(word), "{printed}");
    }
    assert!(printed.contains("runs: 1"), "{printed}");
}
