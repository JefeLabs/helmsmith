//! The calendar's month: one read for its whole grid, a day opens its week,
//! the keyboard, Next, and the Tab order through Week and Month.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::calendar::{midnights, open_calendar, Calendar};
use common::routines::{routine, RoutineCommand};
use common::steps::{click, label_of, name_of};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::views::calendar_month::{cell_id, MONTH_ID, WEEK_ID};
use helmsmith_desktop_app::app::views::full_view_frame::ids::hide_menu_id;
use helmsmith_desktop_app::app::views::routines_calendar::{
    GRID_ID, NEXT_ID, PREVIOUS_ID, TITLE_ID, TODAY_ID,
};
use helmsmith_desktop_app::app::views::routines_view::{
    MODE_CALENDAR_ID, MODE_CARDS_ID, ROUTINES_VIEW,
};
use helmsmith_routines_model::calendar::CalendarMode;

fn d(text: &str) -> chrono::NaiveDate {
    text.parse().unwrap_or_else(|e| panic!("{e}"))
}

/// The calendar in Month, on January 2027 from Monday.
fn in_month(cx: &mut TestAppContext) -> Calendar {
    let opened = open_calendar(cx, vec![routine("Start of day")], None);
    click(cx, opened.window, MODE_CALENDAR_ID);
    click(cx, opened.window, MONTH_ID);
    opened
}

fn month_reads(opened: &Calendar) -> Vec<Vec<chrono::DateTime<chrono::Utc>>> {
    opened
        .fake
        .sent()
        .into_iter()
        .filter_map(|command| match command {
            RoutineCommand::ScheduleDays { starts } => Some(starts),
            _ => None,
        })
        .collect()
}

fn mode(cx: &mut TestAppContext, opened: &Calendar) -> CalendarMode {
    let calendar = opened.calendar(cx);
    calendar.read_with(cx, |calendar, _| calendar.model().mode())
}

#[gpui_kit::test]
fn month_reads_its_whole_grid_once(cx: &mut TestAppContext) {
    let opened = in_month(cx);
    assert_eq!(month_reads(&opened), [midnights("2026-12-28", 36)]);
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("January 2027")
    );
    assert_eq!(
        name_of(cx, opened.window, cell_id(d("2027-01-13"))).as_deref(),
        Some("Wed, Jan 13: nothing")
    );
    assert_eq!(
        name_of(cx, opened.window, PREVIOUS_ID).as_deref(),
        Some("Previous month")
    );
}

#[gpui_kit::test]
fn clicking_a_day_opens_its_week(cx: &mut TestAppContext) {
    let opened = in_month(cx);
    click(cx, opened.window, cell_id(d("2027-01-20")));
    assert_eq!(mode(cx, &opened), CalendarMode::Week);
    assert_eq!(
        opened.reads().last().cloned(),
        Some(midnights("2027-01-18", 8)),
        "that week is read"
    );
    let calendar = opened.calendar(cx);
    assert_eq!(
        calendar.read_with(cx, |c, _| c.model().selected_day()),
        d("2027-01-20")
    );
    assert!(opened.focused(cx, GRID_ID));
}

#[gpui_kit::test]
fn arrows_move_by_day_and_week_and_enter_opens_the_week(cx: &mut TestAppContext) {
    let opened = in_month(cx);
    let calendar = opened.calendar(cx);
    let selected =
        |cx: &mut TestAppContext| calendar.read_with(cx, |c, _| c.model().selected_day());
    opened.press(cx, "right");
    assert_eq!(selected(cx), d("2027-01-14"));
    opened.press(cx, "down");
    assert_eq!(selected(cx), d("2027-01-21"));
    assert!(opened.selected(cx, cell_id(d("2027-01-21"))));
    opened.press(cx, "up");
    opened.press(cx, "up");
    opened.press(cx, "left");
    assert_eq!(selected(cx), d("2027-01-06"));
    opened.press(cx, "enter");
    assert_eq!(mode(cx, &opened), CalendarMode::Week);
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("Jan 4 – 10, 2027")
    );
}

#[gpui_kit::test]
fn next_moves_a_month(cx: &mut TestAppContext) {
    let opened = in_month(cx);
    click(cx, opened.window, NEXT_ID);
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("February 2027")
    );
    assert_eq!(
        month_reads(&opened).last().cloned(),
        Some(midnights("2027-02-01", 29))
    );
    // Past the grid's last week, the keyboard moves the month too.
    for _ in 0..4 {
        opened.press(cx, "down");
    }
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("March 2027")
    );
}

#[gpui_kit::test]
fn tab_goes_through_week_month_and_the_toolbar(cx: &mut TestAppContext) {
    let opened = in_month(cx);
    // The Month button has the keyboard; give it to the grid, as the
    // Routines button does.
    let body = opened
        .view(cx)
        .read_with(cx, |view, _| view.calendar_focus().clone());
    common::steps::with_window(cx, opened.window, |window, cx| body.focus(window, cx));
    assert!(opened.focused(cx, GRID_ID));
    let order = [
        MODE_CARDS_ID.into(),
        MODE_CALENDAR_ID.into(),
        hide_menu_id(ROUTINES_VIEW),
        WEEK_ID.into(),
        MONTH_ID.into(),
        PREVIOUS_ID.into(),
        TODAY_ID.into(),
        NEXT_ID.into(),
    ];
    for back in order.iter().rev() {
        opened.press(cx, "shift-tab");
        assert!(
            opened.focused(cx, back.clone()),
            "Shift-Tab reaches {back:?}"
        );
    }
    for next in order.iter().skip(1) {
        opened.press(cx, "tab");
        assert!(opened.focused(cx, next.clone()), "Tab reaches {next:?}");
    }
    opened.press(cx, "tab");
    assert!(opened.focused(cx, GRID_ID), "then the grid");
}
