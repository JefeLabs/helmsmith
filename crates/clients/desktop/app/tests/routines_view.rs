//! The Routines button and the list of the shown runtime's routines: where
//! the button sits, the header, the list's reading, empty and failed lines,
//! the switch, the button's mark, a newer routine, and the keyboard.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::page::current_shell;
use common::root::{offline_shells, open_root};
use common::routines::{at, routine, spec, studio_with_laptop, FakeRoutines, RoutineCommand};
use common::steps::{click, disabled, drawn, frame, label_of, with_window};
use common::ui::{open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, ElementId, Pixels, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::app_root::AppRootOptions;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::views::agents::LEFT_PANE_CONTENT_ID;
use helmsmith_desktop_app::app::views::routine_row::{row_next_id, row_switch_id};
use helmsmith_desktop_app::app::views::routines_view::{
    DETAIL_DELETE_ID, DETAIL_EDIT_ID, DETAIL_LABEL_ID, DETAIL_PAUSE_ID, DETAIL_RUN_NOW_ID,
    HEADER_TITLE_ID, LIST_ID, LIST_STATUS_ID, MODE_CALENDAR_ID, MODE_LIST_ID, NEW_ROUTINE_ID,
    TRY_AGAIN_ID,
};
use helmsmith_desktop_app::app::views::routines_watch::REREAD_GAP;
use helmsmith_desktop_app::app::views::workspaces::CARD_ID;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::routine::{ClockTime, Routine, SchedulePreset};
use helmsmith_routines_model::list_vm::{EMPTY_TEXT, READING_TEXT, READ_FAILED_TEXT};

const BUTTON: &str = "full-view-routines";
const MARK: &str = "full-view-routines-mark";

struct Opened {
    window: WindowHandle<Root>,
    fake: FakeRoutines,
}

/// A connected shell showing Studio at Laptop, its routine commands `fake`.
fn open(cx: &mut TestAppContext, fake: FakeRoutines) -> Opened {
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    Opened { window, fake }
}

/// Opens the view by its button.
fn open_view(cx: &mut TestAppContext, opened: &Opened) {
    click(cx, opened.window, BUTTON);
}

fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, window, |window, _| window.find(id).bounds())
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|e| e.focused() == Some(true))
    })
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Weekdays at 8:50 in UTC, due next on Jan 11.
fn weekdays(label: &str) -> Routine {
    let mut made = routine(label);
    made.spec = spec(serde_json::json!({
        "label": label, "prompt": "Plan the day",
        "schedule": {"zone": "UTC", "times": ["50 8 * * 1-5"]}
    }));
    made.preset = Some(SchedulePreset::Weekdays {
        at: ClockTime {
            hour: 8,
            minute: 50,
        },
    });
    made.next_due_at = Some(at("2027-01-11T08:50:00Z"));
    made
}

#[gpui_kit::test]
fn the_routines_button_sits_between_the_card_and_the_agents(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let (shells, _) = offline_shells(home.path(), |_| Vec::new());
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.path().to_owned(),
            tab_host: None,
            shells,
            list_read_only: false,
            remote: common::root::no_remote(home.path()),
        },
    );
    frame(cx, window);
    let _ = current_shell(cx, &root);
    let card = bounds(cx, window, CARD_ID);
    let button = bounds(cx, window, BUTTON);
    let agents = bounds(cx, window, LEFT_PANE_CONTENT_ID);
    assert!(
        card.bottom() <= button.top() + gpui_kit::px(0.5),
        "{card:?} over {button:?}"
    );
    assert!(
        button.bottom() <= agents.top() + gpui_kit::px(0.5),
        "{button:?} over {agents:?}"
    );
}

#[gpui_kit::test]
fn the_button_opens_the_shown_runtime_s_routines(cx: &mut TestAppContext) {
    let opened = open(
        cx,
        FakeRoutines::listing(vec![weekdays("Start of day")], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    assert_eq!(
        label_of(cx, opened.window, HEADER_TITLE_ID).as_deref(),
        Some("Routines on Laptop")
    );
    assert!(drawn(cx, opened.window, NEW_ROUTINE_ID));
    let first = opened
        .fake
        .sent()
        .iter()
        .filter(|c| **c == RoutineCommand::Routines)
        .count();
    assert_eq!(first, 1, "the connect's read; opening reads nothing more");
}

#[gpui_kit::test]
fn before_the_first_answer_it_says_reading(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![], "2027-01-10T09:00:00Z");
    fake.hold_answers();
    let opened = open(cx, fake);
    open_view(cx, &opened);
    assert_eq!(
        label_of(cx, opened.window, LIST_STATUS_ID).as_deref(),
        Some(READING_TEXT)
    );
}

#[gpui_kit::test]
fn with_no_routines_it_says_so(cx: &mut TestAppContext) {
    let opened = open(cx, FakeRoutines::listing(vec![], "2027-01-10T09:00:00Z"));
    open_view(cx, &opened);
    assert_eq!(
        label_of(cx, opened.window, LIST_STATUS_ID).as_deref(),
        Some(EMPTY_TEXT)
    );
}

#[gpui_kit::test]
fn a_failed_read_offers_try_again(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![weekdays("Start of day")], "2027-01-10T09:00:00Z");
    fake.answer_list(Err(common::routines::api_error(
        503,
        "routines_unavailable",
        "down",
    )));
    let opened = open(cx, fake);
    open_view(cx, &opened);
    assert_eq!(
        label_of(cx, opened.window, LIST_STATUS_ID).as_deref(),
        Some(READ_FAILED_TEXT)
    );
    cx.executor().advance_clock(REREAD_GAP);
    click(cx, opened.window, TRY_AGAIN_ID);
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, opened.window);
    assert_eq!(opened.fake.count(|c| *c == RoutineCommand::Routines), 2);
    assert!(
        !drawn(cx, opened.window, LIST_STATUS_ID),
        "the routines are listed"
    );
}

#[gpui_kit::test]
fn the_switch_sends_enabled_and_shows_the_answer(cx: &mut TestAppContext) {
    let start = weekdays("Start of day");
    let id = start.id;
    let opened = open(
        cx,
        FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    opened.fake.hold_answers();
    let mut paused = start.clone();
    paused.enabled = false;
    paused.next_due_at = None;
    opened.fake.answer_routine(Ok(paused));
    click(cx, opened.window, row_switch_id(id));
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Enabled(id, false)),
        1
    );
    assert!(
        disabled(cx, opened.window, row_switch_id(id)),
        "off until the answer"
    );
    opened.fake.release();
    frame(cx, opened.window);
    assert!(!disabled(cx, opened.window, row_switch_id(id)));
    assert_eq!(
        label_of(cx, opened.window, row_next_id(id)).as_deref(),
        Some("Paused")
    );
}

#[gpui_kit::test]
fn the_button_shows_runs_that_need_you(cx: &mut TestAppContext) {
    let mut start = weekdays("Start of day");
    start.runs_need_you = 3;
    let opened = open(
        cx,
        FakeRoutines::listing(vec![start], "2027-01-10T09:00:00Z"),
    );
    assert_eq!(
        label_of(cx, opened.window, BUTTON).as_deref(),
        Some("Routines, 3 runs need you")
    );
    assert!(drawn(cx, opened.window, MARK));
}

#[gpui_kit::test]
fn a_newer_routine_can_be_paused_not_edited(cx: &mut TestAppContext) {
    let mut newer = weekdays("Nightly deps");
    newer.newer = true;
    let id = newer.id;
    let opened = open(
        cx,
        FakeRoutines::listing(vec![newer.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    assert!(
        disabled(cx, opened.window, DETAIL_RUN_NOW_ID),
        "Run now is off"
    );
    assert!(disabled(cx, opened.window, DETAIL_EDIT_ID), "Edit is off");
    assert!(!disabled(cx, opened.window, DETAIL_PAUSE_ID), "Pause works");
    assert!(
        !disabled(cx, opened.window, DETAIL_DELETE_ID),
        "Delete works"
    );
    let mut paused = newer;
    paused.enabled = false;
    opened.fake.answer_routine(Ok(paused));
    click(cx, opened.window, row_switch_id(id));
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Enabled(id, false)),
        1
    );
}

#[gpui_kit::test]
fn arrows_move_the_selection_and_the_detail_follows(cx: &mut TestAppContext) {
    let opened = open(
        cx,
        FakeRoutines::listing(
            vec![
                weekdays("Triage"),
                weekdays("Nightly deps"),
                weekdays("Start of day"),
            ],
            "2027-01-10T09:00:00Z",
        ),
    );
    open_view(cx, &opened);
    assert!(
        focused(cx, opened.window, LIST_ID),
        "the button gives the list the keyboard"
    );
    assert_eq!(
        label_of(cx, opened.window, DETAIL_LABEL_ID).as_deref(),
        Some("Nightly deps")
    );
    press(cx, opened.window, "down");
    press(cx, opened.window, "down");
    assert_eq!(
        label_of(cx, opened.window, DETAIL_LABEL_ID).as_deref(),
        Some("Triage")
    );
    press(cx, opened.window, "up");
    assert_eq!(
        label_of(cx, opened.window, DETAIL_LABEL_ID).as_deref(),
        Some("Start of day")
    );
}

#[gpui_kit::test]
fn tab_goes_through_new_routine_the_list_and_the_detail_in_order(cx: &mut TestAppContext) {
    let opened = open(
        cx,
        FakeRoutines::listing(vec![weekdays("Start of day")], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    assert!(focused(cx, opened.window, LIST_ID));
    let order = [
        DETAIL_RUN_NOW_ID,
        DETAIL_PAUSE_ID,
        DETAIL_EDIT_ID,
        DETAIL_DELETE_ID,
    ];
    for next in order {
        press(cx, opened.window, "tab");
        assert!(focused(cx, opened.window, next), "Tab reaches {next}");
    }
    for back in order.iter().rev().skip(1) {
        press(cx, opened.window, "shift-tab");
        assert!(
            focused(cx, opened.window, *back),
            "Shift-Tab reaches {back}"
        );
    }
    press(cx, opened.window, "shift-tab");
    assert!(focused(cx, opened.window, LIST_ID), "back to the list");
    let header = [MODE_CALENDAR_ID, MODE_LIST_ID, NEW_ROUTINE_ID];
    for back in header {
        press(cx, opened.window, "shift-tab");
        assert!(focused(cx, opened.window, back), "then {back}");
    }
    for next in header.iter().rev().skip(1) {
        press(cx, opened.window, "tab");
        assert!(focused(cx, opened.window, *next), "Tab reaches {next}");
    }
    press(cx, opened.window, "tab");
    assert!(
        focused(cx, opened.window, LIST_ID),
        "the switch, then the list"
    );
}

#[gpui_kit::test]
fn enter_does_nothing_where_run_now_is_off(cx: &mut TestAppContext) {
    let mut newer = weekdays("Nightly deps");
    newer.newer = true;
    let opened = open(
        cx,
        FakeRoutines::listing(vec![newer], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    press(cx, opened.window, "enter");
    assert_eq!(
        opened
            .fake
            .count(|c| matches!(c, RoutineCommand::Preview(_))),
        0
    );

    let ordinary = weekdays("Start of day");
    let id = ordinary.id;
    let opened = open(
        cx,
        FakeRoutines::listing(vec![ordinary], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    press(cx, opened.window, "enter");
    assert_eq!(
        opened.fake.count(|c| *c == RoutineCommand::Preview(id)),
        1,
        "where Run now is on, Enter is its press"
    );
}
