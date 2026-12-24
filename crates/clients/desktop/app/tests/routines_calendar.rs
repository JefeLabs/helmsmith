//! The Routines view's calendar: the List | Calendar switch and the
//! keyboard it hands over, and the calendar's reads of its week: when it
//! reads, what it sends, and which answer it keeps.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::time::Duration;

use chrono::Weekday;
use common::calendar::{midnights, open_calendar, Calendar, BUTTON};
use common::routines::{api_error, routine, run, RoutineCommand};
use common::steps::{click, drawn, label_of};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::views::full_view_frame::ids::{add_card_id, card_id, cards_id};
use helmsmith_desktop_app::app::views::routines_calendar::{
    GRID_ID, NEXT_ID, NOW_TICK, STATUS_ID, TITLE_ID, TRY_AGAIN_ID,
};
use helmsmith_desktop_app::app::views::routines_view::{
    ViewMode, MODE_CALENDAR_ID, MODE_LIST_ID, ROUTINES_VIEW,
};
use helmsmith_protocol::routine::{Routine, RunState};
use helmsmith_routines_model::calendar::{CalendarAnswer, CALENDAR_REREAD_GAP, CALENDAR_SETTLE};
use helmsmith_routines_model::calendar_vm::CALENDAR_FAILED_TEXT;

fn two() -> Vec<Routine> {
    vec![routine("Start of day"), routine("Triage")]
}

fn calendar_on(cx: &mut TestAppContext, first: Option<Weekday>) -> Calendar {
    let opened = open_calendar(cx, two(), first);
    click(cx, opened.window, MODE_CALENDAR_ID);
    opened
}

fn mode(cx: &mut TestAppContext, opened: &Calendar) -> ViewMode {
    let view = opened.view(cx);
    view.read_with(cx, |view, _| view.mode())
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A run of `of` due on Tuesday of the week shown.
fn in_week(of: &Routine) -> helmsmith_protocol::routine::RoutineRun {
    run(of.id, RunState::Skipped, "2027-01-12T13:50:00Z")
}

#[gpui_kit::test]
fn the_switch_shows_the_calendar_and_gives_it_the_keyboard(cx: &mut TestAppContext) {
    let opened = open_calendar(cx, two(), None);
    assert!(opened.focused(cx, cards_id(ROUTINES_VIEW)));
    assert!(!drawn(cx, opened.window, GRID_ID));
    click(cx, opened.window, MODE_CALENDAR_ID);
    assert_eq!(mode(cx, &opened), ViewMode::Calendar);
    assert!(drawn(cx, opened.window, GRID_ID));
    assert!(!drawn(cx, opened.window, cards_id(ROUTINES_VIEW)));
    assert!(opened.focused(cx, GRID_ID));
}

#[gpui_kit::test]
fn the_list_comes_back_with_its_selection(cx: &mut TestAppContext) {
    let routines = two();
    let triage = routines[1].id;
    let opened = open_calendar(cx, routines, None);
    click(
        cx,
        opened.window,
        card_id(ROUTINES_VIEW, &triage.to_string()),
    );
    click(cx, opened.window, MODE_CALENDAR_ID);
    click(cx, opened.window, MODE_LIST_ID);
    assert_eq!(mode(cx, &opened), ViewMode::List);
    assert!(opened.focused(cx, cards_id(ROUTINES_VIEW)));
    let view = opened.view(cx);
    assert_eq!(view.read_with(cx, |view, _| view.selected()), Some(triage));
}

#[gpui_kit::test]
fn the_routines_button_gives_the_calendar_the_keyboard_when_it_shows(cx: &mut TestAppContext) {
    let opened = calendar_on(cx, None);
    opened.leave_view(cx);
    assert!(!drawn(cx, opened.window, GRID_ID));
    click(cx, opened.window, BUTTON);
    assert!(drawn(cx, opened.window, GRID_ID));
    assert!(opened.focused(cx, GRID_ID));
}

#[gpui_kit::test]
fn the_calendar_reads_its_week_when_shown(cx: &mut TestAppContext) {
    let opened = open_calendar(cx, two(), None);
    assert!(opened.reads().is_empty(), "the list reads no week");
    click(cx, opened.window, MODE_CALENDAR_ID);
    assert_eq!(opened.reads(), [midnights("2027-01-11", 8)]);
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("Jan 11 – 17, 2027")
    );
}

#[gpui_kit::test]
fn the_week_starts_on_this_mac_s_first_day(cx: &mut TestAppContext) {
    let opened = calendar_on(cx, Some(Weekday::Sun));
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("Jan 10 – 16, 2027")
    );
    assert_eq!(opened.reads(), [midnights("2027-01-10", 8)]);
}

#[gpui_kit::test]
fn next_twice_on_a_slow_daemon_shows_only_the_newest_week(cx: &mut TestAppContext) {
    let opened = open_calendar(cx, two(), None);
    opened.fake.hold_answers();
    click(cx, opened.window, MODE_CALENDAR_ID);
    click(cx, opened.window, NEXT_ID);
    click(cx, opened.window, NEXT_ID);
    assert_eq!(opened.reads().len(), 3);
    let held = opened.fake.held();
    // The newest first, then the older ones, whose reads were dropped.
    opened.fake.release_at(held - 1);
    opened.fake.release_at(held - 2);
    opened.fake.release_at(0);
    common::steps::frame(cx, opened.window);
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("Jan 25 – 31, 2027")
    );
    let calendar = opened.calendar(cx);
    let first = calendar.read_with(cx, |calendar, _| match calendar.model().answer() {
        Some(CalendarAnswer::Week(span)) => span.starts.first().copied(),
        Some(CalendarAnswer::Month(_)) | None => None,
    });
    assert_eq!(first, midnights("2027-01-25", 1).first().copied());
}

#[gpui_kit::test]
fn run_updates_read_the_week_again_once(cx: &mut TestAppContext) {
    let routines = two();
    let opened = open_calendar(cx, routines.clone(), None);
    click(cx, opened.window, MODE_CALENDAR_ID);
    opened.pass(cx, secs(20));
    assert_eq!(opened.reads().len(), 1);
    opened.run_updated(cx, &in_week(&routines[0]));
    opened.pass(cx, Duration::from_millis(500));
    opened.run_updated(cx, &in_week(&routines[1]));
    opened.pass(cx, CALENDAR_SETTLE - Duration::from_millis(1));
    assert_eq!(opened.reads().len(), 1, "it settles");
    opened.pass(cx, Duration::from_millis(1));
    assert_eq!(opened.reads().len(), 2, "one read for both");
    opened.pass(cx, secs(2));
    opened.run_updated(cx, &in_week(&routines[0]));
    opened.pass(cx, CALENDAR_REREAD_GAP - secs(2) - Duration::from_millis(1));
    assert_eq!(opened.reads().len(), 2, "it waits for the gap");
    opened.pass(cx, Duration::from_millis(1));
    assert_eq!(opened.reads().len(), 3);
}

#[gpui_kit::test]
fn a_run_outside_the_week_reads_nothing(cx: &mut TestAppContext) {
    let routines = two();
    let opened = open_calendar(cx, routines.clone(), None);
    click(cx, opened.window, MODE_CALENDAR_ID);
    opened.run_updated(
        cx,
        &run(routines[0].id, RunState::Skipped, "2027-02-15T13:50:00Z"),
    );
    opened.pass(cx, secs(30));
    assert_eq!(opened.reads().len(), 1);
}

#[gpui_kit::test]
fn the_minute_reads_this_week_and_not_another(cx: &mut TestAppContext) {
    let opened = calendar_on(cx, None);
    opened.pass(cx, NOW_TICK + CALENDAR_SETTLE);
    assert_eq!(opened.reads().len(), 2, "this week is read again");
    click(cx, opened.window, NEXT_ID);
    assert_eq!(opened.reads().len(), 3);
    opened.pass(cx, NOW_TICK * 3);
    assert_eq!(
        opened.reads().len(),
        3,
        "next week is not read by the clock"
    );
}

#[gpui_kit::test]
fn nothing_is_read_while_the_list_shows_or_the_view_is_closed(cx: &mut TestAppContext) {
    let routines = two();
    let opened = open_calendar(cx, routines.clone(), None);
    opened.run_updated(cx, &in_week(&routines[0]));
    opened.pass(cx, secs(30));
    assert!(opened.reads().is_empty(), "the list shows");
    click(cx, opened.window, MODE_CALENDAR_ID);
    assert_eq!(opened.reads().len(), 1);
    opened.leave_view(cx);
    opened.run_updated(cx, &in_week(&routines[1]));
    opened.pass(cx, secs(30));
    assert_eq!(opened.reads().len(), 1, "the view is closed");
    click(cx, opened.window, BUTTON);
    opened.pass(cx, CALENDAR_SETTLE);
    assert_eq!(opened.reads().len(), 2, "reopened, it reads once");
    opened.pass(cx, secs(30));
    assert_eq!(opened.reads().len(), 2);
}

#[gpui_kit::test]
fn nothing_is_read_while_disconnected_and_a_reconnect_reads(cx: &mut TestAppContext) {
    let opened = open_calendar(cx, two(), None);
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    click(cx, opened.window, MODE_CALENDAR_ID);
    opened.pass(cx, secs(30));
    assert!(opened.reads().is_empty());
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    opened.pass(cx, CALENDAR_SETTLE);
    assert_eq!(opened.reads().len(), 1);
}

#[gpui_kit::test]
fn a_failed_read_is_read_again_only_after_its_wait(cx: &mut TestAppContext) {
    let routines = two();
    let opened = open_calendar(cx, routines.clone(), None);
    for _ in 0..3 {
        opened
            .fake
            .answer_span(Err(api_error(503, "routines_unavailable", "slow")));
    }
    click(cx, opened.window, MODE_CALENDAR_ID);
    assert_eq!(opened.reads().len(), 1);
    opened.pass(cx, secs(9));
    opened.run_updated(cx, &in_week(&routines[0]));
    opened.pass(cx, Duration::from_millis(999));
    assert_eq!(opened.reads().len(), 1, "a trigger never brings it sooner");
    opened.pass(cx, Duration::from_millis(1));
    assert_eq!(opened.reads().len(), 2, "10 s after the first failure");
    opened.pass(cx, secs(19));
    assert_eq!(opened.reads().len(), 2);
    opened.pass(cx, secs(1));
    assert_eq!(opened.reads().len(), 3, "20 s after the second");
    click(cx, opened.window, TRY_AGAIN_ID);
    assert_eq!(opened.reads().len(), 4, "Try again reads at once");
}

#[gpui_kit::test]
fn a_failed_read_offers_try_again(cx: &mut TestAppContext) {
    let opened = open_calendar(cx, two(), None);
    opened
        .fake
        .answer_span(Err(api_error(503, "routines_unavailable", "slow")));
    click(cx, opened.window, MODE_CALENDAR_ID);
    assert_eq!(
        label_of(cx, opened.window, STATUS_ID).as_deref(),
        Some(CALENDAR_FAILED_TEXT)
    );
    click(cx, opened.window, TRY_AGAIN_ID);
    assert_eq!(opened.reads().len(), 2);
    assert!(!drawn(cx, opened.window, TRY_AGAIN_ID));
}

#[gpui_kit::test]
fn new_routine_in_the_calendar_opens_the_form_in_the_list(cx: &mut TestAppContext) {
    let opened = calendar_on(cx, None);
    assert!(drawn(cx, opened.window, GRID_ID));
    click(cx, opened.window, add_card_id(ROUTINES_VIEW));
    assert_eq!(mode(cx, &opened), ViewMode::List);
    let view = opened.view(cx);
    assert!(view.read_with(cx, |view, _| view.form().is_some()));
    assert!(!drawn(cx, opened.window, GRID_ID));
    assert!(opened
        .fake
        .sent()
        .iter()
        .all(|c| !matches!(c, RoutineCommand::Create(_))));
}
