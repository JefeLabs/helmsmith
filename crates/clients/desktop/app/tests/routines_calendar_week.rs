//! The calendar's week: its blocks in their day and hour, their names,
//! bands, markers and the now line; opening a routine's page from a block
//! or a list; the keyboard; and a disconnected calendar.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::time::Duration;

use common::calendar::{due_at, local, open_calendar, the_week, Calendar};
use common::routines::{routine, run};
use common::steps::{click, drawn, label_of, name_of};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell_state::FullViewAt;
use helmsmith_desktop_app::app::views::calendar_month::{MONTH_ID, WEEK_ID};
use helmsmith_desktop_app::app::views::calendar_week::{
    block_id, busy_id, day_id, limit_id, list_row_id, LIST_ID, NOW_LINE_ID,
};
use helmsmith_desktop_app::app::views::full_view_frame::ids::hide_menu_id;
use helmsmith_desktop_app::app::views::routines_calendar::{
    GRID_ID, NEXT_ID, NOW_TICK, PREVIOUS_ID, TITLE_ID, TODAY_ID,
};
use helmsmith_desktop_app::app::views::routines_view::{
    ViewMode, DETAIL_LABEL_ID, MODE_CALENDAR_ID, MODE_CARDS_ID, ROUTINES_VIEW, ROUTINES_VIEW_ID,
};
use helmsmith_protocol::routine::{
    BusyWindow, DayFacts, Routine, RunReason, RunState, ScheduleSpan,
};

/// Start of day (daily, 8:50 AM and 2:00 PM shown), Triage (every 15
/// minutes on Thursday) and Nightly deps.
fn routines() -> Vec<Routine> {
    vec![
        routine("Start of day"),
        routine("Triage"),
        routine("Nightly deps"),
    ]
}

/// A calendar showing `span`, in Calendar.
fn shown(cx: &mut TestAppContext, routines: Vec<Routine>, span: ScheduleSpan) -> Calendar {
    let opened = open_calendar(cx, routines, None);
    opened.fake.set_span(span);
    click(cx, opened.window, MODE_CALENDAR_ID);
    opened
}

fn mode(cx: &mut TestAppContext, opened: &Calendar) -> ViewMode {
    let view = opened.view(cx);
    view.read_with(cx, |view, _| view.mode())
}

fn due_key(routine: &Routine, at: &str) -> String {
    format!("due-{}-{}", routine.id, local(at).timestamp())
}

fn d(text: &str) -> chrono::NaiveDate {
    text.parse().unwrap_or_else(|e| panic!("{e}"))
}

/// Start of day due Monday 8:50 AM and Wednesday 2:00 PM.
fn two_blocks(start: &Routine) -> ScheduleSpan {
    let mut span = the_week();
    span.due
        .push(due_at(start, &["2027-01-11 08:50", "2027-01-13 14:00"]));
    span
}

#[gpui_kit::test]
fn blocks_are_drawn_in_their_day_and_hour(cx: &mut TestAppContext) {
    let routines = routines();
    let opened = shown(cx, routines.clone(), two_blocks(&routines[0]));
    let monday = opened.bounds(cx, day_id(d("2027-01-11")));
    let early = opened.bounds(cx, block_id(&due_key(&routines[0], "2027-01-11 08:50")));
    let late = opened.bounds(cx, block_id(&due_key(&routines[0], "2027-01-13 14:00")));
    assert!(monday.left() <= early.left() && early.right() <= monday.right());
    assert!(early.top() < late.top(), "8:50 is above 2:00 PM");
    let wednesday = opened.bounds(cx, day_id(d("2027-01-13")));
    assert!(wednesday.left() <= late.left() && late.right() <= wednesday.right());
}

#[gpui_kit::test]
fn a_block_s_name_says_its_routine_time_state_and_reason(cx: &mut TestAppContext) {
    let routines = routines();
    let mut span = the_week();
    let mut not_run = run(routines[0].id, RunState::NotRun, "2027-01-12T14:00:00Z");
    not_run.label = "Start of day".into();
    not_run.reason_code = Some(RunReason::ProgramHeld);
    not_run.reason = Some(RunReason::ProgramHeld.sentence().into());
    span.runs.push(not_run.clone());
    let opened = shown(cx, routines, span);
    assert_eq!(
        name_of(cx, opened.window, block_id(&format!("run-{}", not_run.id))).as_deref(),
        Some("Start of day, 9:00 AM: Not run: this routine's program is held on this runtime")
    );
}

/// Triage every 15 minutes on Thursday from 9:00 AM, the second time
/// skipped.
fn band_week(triage: &Routine) -> ScheduleSpan {
    let mut span = the_week();
    let times: Vec<String> = (0..33)
        .filter(|i| *i != 1)
        .map(|i| {
            let minutes = 9 * 60 + 15 * i;
            format!("2027-01-14 {:02}:{:02}", minutes / 60, minutes % 60)
        })
        .collect();
    let times: Vec<&str> = times.iter().map(String::as_str).collect();
    span.due.push(due_at(triage, &times));
    let mut skipped = run(triage.id, RunState::Skipped, "2027-01-14T14:15:00Z");
    skipped.label = "Triage".into();
    skipped.reason_code = Some(RunReason::LastRunWorking);
    skipped.reason = Some(RunReason::LastRunWorking.sentence().into());
    span.runs.push(skipped);
    span
}

fn band_key(triage: &Routine) -> String {
    format!(
        "band-{}-{}",
        triage.id,
        local("2027-01-14 09:00").timestamp()
    )
}

#[gpui_kit::test]
fn a_band_is_drawn_once_in_the_strip_with_its_count_and_reasons(cx: &mut TestAppContext) {
    let routines = routines();
    let opened = shown(cx, routines.clone(), band_week(&routines[1]));
    let name = name_of(cx, opened.window, block_id(&band_key(&routines[1])))
        .unwrap_or_else(|| panic!("the band is drawn"));
    assert_eq!(
        name,
        "Triage, 9:00 AM – 5:00 PM: 33 times (32 due, 1 skipped). \
         9:15 AM: Skipped: the last run is still working."
    );
    assert!(!drawn(
        cx,
        opened.window,
        block_id(&due_key(&routines[1], "2027-01-14 09:30"))
    ));
}

#[gpui_kit::test]
fn busy_hours_and_the_day_limit_are_marked(cx: &mut TestAppContext) {
    let mut span = the_week();
    span.days[4] = DayFacts {
        busy: vec![BusyWindow {
            from: local("2027-01-15 09:50"),
            to: local("2027-01-15 10:50"),
            routines: 4,
        }],
        starts: 45,
        complete: true,
        ..DayFacts::default()
    };
    let opened = shown(cx, routines(), span);
    assert_eq!(
        name_of(cx, opened.window, busy_id(d("2027-01-15"), 590)).as_deref(),
        Some("4 routines are due between 9:50 AM and 10:50 AM. This runtime starts at most 3 automatic runs at once, so some wait.")
    );
    assert_eq!(
        name_of(cx, opened.window, limit_id(d("2027-01-15"))).as_deref(),
        Some("About 45 routine runs on this day, near the 50 this runtime starts in any 24 hours.")
    );
    assert!(!drawn(cx, opened.window, limit_id(d("2027-01-14"))));
}

#[gpui_kit::test]
fn the_now_line_is_this_computer_s(cx: &mut TestAppContext) {
    let opened = shown(cx, routines(), the_week());
    let line = opened.bounds(cx, NOW_LINE_ID);
    let wednesday = opened.bounds(cx, day_id(d("2027-01-13")));
    let hour = 40.;
    let top = f32::from(line.top() - wednesday.top());
    assert!((14. * hour..15. * hour).contains(&top), "{top}");
    assert!(wednesday.left() <= line.left() && line.right() <= wednesday.right());
}

#[gpui_kit::test]
fn the_grid_is_scrolled_to_the_now_line_when_shown(cx: &mut TestAppContext) {
    let opened = shown(cx, routines(), the_week());
    let grid = opened.bounds(cx, GRID_ID);
    let line = opened.bounds(cx, NOW_LINE_ID);
    assert!(grid.top() <= line.top() && line.bottom() <= grid.bottom());
}

#[gpui_kit::test]
fn the_week_is_built_once_per_answer_and_minute(cx: &mut TestAppContext) {
    let routines = routines();
    let opened = shown(cx, routines.clone(), two_blocks(&routines[0]));
    let calendar = opened.calendar(cx);
    let builds = |cx: &mut TestAppContext| calendar.read_with(cx, |c, _| c.week_builds());
    assert_eq!(builds(cx), 1);
    let view = opened.view(cx);
    for _ in 0..3 {
        view.update(cx, |_, cx| cx.notify());
        calendar.update(cx, |_, cx| cx.notify());
        common::steps::frame(cx, opened.window);
    }
    assert_eq!(builds(cx), 1);
    opened.pass(cx, NOW_TICK);
    assert_eq!(builds(cx), 2, "the minute moved");
}

#[gpui_kit::test]
fn the_calendar_shows_in_the_cards_place_and_a_block_opens_the_routine_s_page(
    cx: &mut TestAppContext,
) {
    let routines = routines();
    let opened = shown(cx, routines.clone(), two_blocks(&routines[0]));
    click(
        cx,
        opened.window,
        block_id(&due_key(&routines[0], "2027-01-13 14:00")),
    );
    assert_eq!(opened.at(cx), (Some(ROUTINES_VIEW), FullViewAt::Page));
    assert_eq!(
        mode(cx, &opened),
        ViewMode::Calendar,
        "the switch keeps its side"
    );
    let view = opened.view(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected()),
        Some(routines[0].id)
    );
    assert_eq!(
        label_of(cx, opened.window, DETAIL_LABEL_ID).as_deref(),
        Some("Start of day")
    );
    assert!(
        opened.focused(cx, ROUTINES_VIEW_ID),
        "the page has the keyboard"
    );
    assert!(!drawn(cx, opened.window, GRID_ID));
    opened.back(cx);
    assert!(drawn(cx, opened.window, GRID_ID), "back to the calendar");
    assert!(opened.focused(cx, GRID_ID));
}

/// Five routines due Tuesday 9:00 AM: two blocks and a More of three, the
/// last two not run.
fn crowded(routines: &[Routine]) -> ScheduleSpan {
    let mut span = the_week();
    for routine in &routines[..3] {
        span.due.push(due_at(routine, &["2027-01-12 09:00"]));
    }
    for routine in &routines[3..] {
        let mut not_run = run(routine.id, RunState::NotRun, "2027-01-12T14:00:00Z");
        not_run.label = routine.spec.label.clone();
        not_run.reason_code = Some(RunReason::AtOnce);
        not_run.reason = Some(RunReason::AtOnce.sentence().into());
        span.runs.push(not_run);
    }
    span
}

fn five() -> Vec<Routine> {
    ["Alpha", "Beta", "Gamma", "Delta", "Echo"]
        .map(routine)
        .into()
}

#[gpui_kit::test]
fn enter_on_more_lists_its_blocks_and_a_row_opens_its_routine(cx: &mut TestAppContext) {
    let routines = five();
    let opened = shown(cx, routines.clone(), crowded(&routines));
    let more = "more-2027-01-12-540".to_owned();
    assert!(drawn(cx, opened.window, block_id(&more)));
    opened.press(cx, "left");
    opened.press(cx, "down");
    opened.press(cx, "down");
    assert!(opened.selected(cx, block_id(&more)));
    opened.press(cx, "enter");
    assert!(drawn(cx, opened.window, LIST_ID));
    let calendar = opened.calendar(cx);
    let open = calendar.read_with(cx, |c, _| c.list_open().map(str::to_owned));
    assert_eq!(open.as_deref(), Some(more.as_str()));
    let gamma = due_key(&routines[2], "2027-01-12 09:00");
    assert_eq!(
        name_of(cx, opened.window, list_row_id(&gamma)).as_deref(),
        Some("Gamma, 9:00 AM: Due")
    );
    opened.press(cx, "down");
    opened.press(cx, "enter");
    assert_eq!(opened.at(cx), (Some(ROUTINES_VIEW), FullViewAt::Page));
    let view = opened.view(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected()),
        Some(routines[4].id),
        "the second row: Delta, Echo and Gamma fold, by label"
    );
}

#[gpui_kit::test]
fn a_band_s_list_names_each_time_with_its_reason(cx: &mut TestAppContext) {
    let routines = routines();
    let span = band_week(&routines[1]);
    let skipped = format!("run-{}", span.runs[0].id);
    let opened = shown(cx, routines.clone(), span);
    click(cx, opened.window, block_id(&band_key(&routines[1])));
    assert_eq!(
        name_of(cx, opened.window, LIST_ID).as_deref(),
        Some("Triage")
    );
    assert_eq!(
        name_of(
            cx,
            opened.window,
            list_row_id(&due_key(&routines[1], "2027-01-14 09:00"))
        )
        .as_deref(),
        Some("Triage, 9:00 AM: Due")
    );
    assert_eq!(
        name_of(cx, opened.window, list_row_id(&skipped)).as_deref(),
        Some("Triage, 9:15 AM: Skipped: the last run is still working")
    );
}

#[gpui_kit::test]
fn escape_closes_the_list_and_selects_the_band(cx: &mut TestAppContext) {
    let routines = routines();
    let opened = shown(cx, routines.clone(), band_week(&routines[1]));
    let band = block_id(&band_key(&routines[1]));
    click(cx, opened.window, band.clone());
    assert!(drawn(cx, opened.window, LIST_ID));
    opened.press(cx, "escape");
    assert!(!drawn(cx, opened.window, LIST_ID));
    assert!(opened.selected(cx, band.clone()));
    assert_eq!(mode(cx, &opened), ViewMode::Calendar);
    opened.press(cx, "enter");
    assert!(drawn(cx, opened.window, LIST_ID), "Enter opens it again");
    opened.press(cx, "enter");
    assert_eq!(
        opened.at(cx),
        (Some(ROUTINES_VIEW), FullViewAt::Page),
        "Enter on its first row opens Triage's page"
    );
}

#[gpui_kit::test]
fn arrows_move_through_days_and_blocks_and_enter_opens(cx: &mut TestAppContext) {
    let routines = routines();
    let mut span = the_week();
    span.due.push(due_at(&routines[0], &["2027-01-13 00:30"]));
    span.due.push(due_at(&routines[2], &["2027-01-13 14:00"]));
    span.due.push(due_at(&routines[1], &["2027-01-12 10:00"]));
    let opened = shown(cx, routines.clone(), span);
    let early = block_id(&due_key(&routines[0], "2027-01-13 00:30"));
    let grid = opened.bounds(cx, GRID_ID);
    assert!(
        opened.bounds(cx, early.clone()).top() < grid.top(),
        "12:30 AM is above the grid scrolled to now"
    );
    opened.press(cx, "down");
    assert!(opened.selected(cx, block_id(&due_key(&routines[2], "2027-01-13 14:00"))));
    opened.press(cx, "up");
    assert!(opened.selected(cx, early.clone()));
    let block = opened.bounds(cx, early);
    assert!(
        grid.top() <= block.top() && block.bottom() <= grid.bottom(),
        "scrolled in"
    );
    opened.press(cx, "left");
    assert!(opened.selected(cx, block_id(&due_key(&routines[1], "2027-01-12 10:00"))));
    opened.press(cx, "enter");
    let view = opened.view(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected()),
        Some(routines[1].id)
    );
}

#[gpui_kit::test]
fn left_from_monday_shows_the_week_before(cx: &mut TestAppContext) {
    let opened = shown(cx, routines(), the_week());
    opened.press(cx, "left");
    opened.press(cx, "left");
    assert_eq!(opened.reads().len(), 1, "Monday is in the week");
    opened.press(cx, "left");
    assert_eq!(
        label_of(cx, opened.window, TITLE_ID).as_deref(),
        Some("Jan 4 – 10, 2027")
    );
    assert_eq!(opened.reads().len(), 2);
}

#[gpui_kit::test]
fn tab_goes_from_the_switch_through_the_toolbar_to_the_grid(cx: &mut TestAppContext) {
    let opened = shown(cx, routines(), the_week());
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

#[gpui_kit::test]
fn escape_without_a_list_does_nothing_in_the_calendar(cx: &mut TestAppContext) {
    let opened = shown(cx, routines(), the_week());
    opened.press(cx, "escape");
    assert_eq!(mode(cx, &opened), ViewMode::Calendar);
    assert!(drawn(cx, opened.window, GRID_ID));
    assert!(opened.focused(cx, GRID_ID));
}

#[gpui_kit::test]
fn a_disconnected_calendar_is_greyed_and_still_opens_routines(cx: &mut TestAppContext) {
    let routines = routines();
    let opened = shown(cx, routines.clone(), two_blocks(&routines[0]));
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    opened.pass(cx, Duration::from_secs(1));
    let block = block_id(&due_key(&routines[0], "2027-01-13 14:00"));
    assert!(
        drawn(cx, opened.window, block.clone()),
        "the last answer stays"
    );
    click(cx, opened.window, block);
    let view = opened.view(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected()),
        Some(routines[0].id)
    );
    assert_eq!(opened.at(cx), (Some(ROUTINES_VIEW), FullViewAt::Page));
}

#[gpui_kit::test]
fn the_intro_and_the_legend_say_what_each_mark_means(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::calendar_legend::{legend_id, INTRO_ID, NOTE_ID};
    use helmsmith_routines_model::calendar_vm::{legend_text, INTRO_TEXT, LEGEND, NOTE_TEXT};
    let opened = shown(cx, routines(), the_week());
    assert_eq!(
        name_of(cx, opened.window, INTRO_ID).as_deref(),
        Some(INTRO_TEXT)
    );
    assert_eq!(
        name_of(cx, opened.window, NOTE_ID).as_deref(),
        Some(NOTE_TEXT)
    );
    for key in &LEGEND {
        assert_eq!(
            name_of(cx, opened.window, legend_id(key)),
            Some(legend_text(key)),
            "{}",
            key.label
        );
    }
}

#[gpui_kit::test]
fn with_no_routines_the_calendar_says_how_to_start(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::routines_calendar::EMPTY_ID;
    use helmsmith_routines_model::calendar_vm::NO_ROUTINES_TEXT;
    let opened = shown(cx, Vec::new(), the_week());
    assert_eq!(
        name_of(cx, opened.window, EMPTY_ID).as_deref(),
        Some(NO_ROUTINES_TEXT)
    );
}

#[gpui_kit::test]
fn an_empty_week_says_so(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::routines_calendar::EMPTY_ID;
    use helmsmith_routines_model::calendar_vm::EMPTY_WEEK_TEXT;
    let opened = shown(cx, routines(), the_week());
    assert_eq!(
        name_of(cx, opened.window, EMPTY_ID).as_deref(),
        Some(EMPTY_WEEK_TEXT)
    );
    let routines = routines();
    let opened = shown(cx, routines.clone(), two_blocks(&routines[0]));
    assert!(!drawn(cx, opened.window, EMPTY_ID));
}

#[gpui_kit::test]
fn a_cut_week_says_where_and_why(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::routines_calendar::CUT_ID;
    use helmsmith_protocol::routine::{CutWhy, ScheduleCut};
    for (why, said) in [
        (CutWhy::Full, "Too many times to show after Thu, Jan 14 at 9:00 AM."),
        (
            CutWhy::Late,
            "This runtime was slow to read the times after Thu, Jan 14 at 9:00 AM. Try again in a moment.",
        ),
    ] {
        let mut span = the_week();
        span.cut = Some(ScheduleCut {
            at: local("2027-01-14 09:00"),
            why,
        });
        let opened = shown(cx, routines(), span);
        assert_eq!(name_of(cx, opened.window, CUT_ID).as_deref(), Some(said));
    }
}
