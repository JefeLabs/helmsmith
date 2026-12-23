//! A routine's schedule in its form: the zone from this computer's (or UTC,
//! said), the check sent after a pause, only the newest round's answer
//! taken, Save waiting for it from the key, a failed check that lets Save
//! through, a problem under its field, the next runs and warnings, an edit
//! opened on the daemon's preset, and On demand dropping the schedule.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::routines::{
    api_error, at, routine, spec, studio_with_laptop, FakeRoutines, RoutineCommand,
};
use common::steps::{click, disabled, drawn, frame, label_of, name_of, with_window};
use common::ui::{open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::views::routine_form::{problem_id, RoutineForm, SAVE_ID};
use helmsmith_desktop_app::app::views::routines_view::{
    RoutinesView, DETAIL_EDIT_ID, NEW_ROUTINE_ID, ROUTINES_VIEW,
};
use helmsmith_desktop_app::app::views::schedule_fields::{
    due_id, warning_id, CHECK_FAILED_ID, CUSTOM_ID, WHEN_ID, ZONE_FALLBACK_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::routine::{
    ClockTime, DueTime, Routine, RoutineField, RoutineProblem, ScheduleCheck, SchedulePreset,
    ScheduleWarning, WarningCode,
};
use helmsmith_routines_desktop::app_zone::AppZone;
use helmsmith_routines_model::schedule_form::{CHECK_FAILED_TEXT, ZONE_FALLBACK_TEXT};

const BUTTON: &str = "full-view-routines";
const TIMEOUT: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(300);
/// When's choices, by their place.
const EVERY_DAY: usize = 1;
const CUSTOM: usize = 7;
const ON_DEMAND: usize = 0;

/// A zone this test names.
struct FixedZone(Option<&'static str>);

impl AppZone for FixedZone {
    fn name(&self) -> Option<String> {
        self.0.map(str::to_owned)
    }
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: FakeRoutines,
}

fn open_in(cx: &mut TestAppContext, routines: Vec<Routine>, zone: Option<&'static str>) -> Opened {
    let fake = FakeRoutines::listing(routines, "2027-01-10T09:00:00Z");
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        app_zone: Some(Rc::new(FixedZone(zone))),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1600.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    click(cx, window, BUTTON);
    Opened {
        window,
        shell,
        fake,
    }
}

fn open(cx: &mut TestAppContext, routines: Vec<Routine>) -> Opened {
    open_in(cx, routines, Some("America/New_York"))
}

fn form(cx: &mut TestAppContext, opened: &Opened) -> Entity<RoutineForm> {
    let made = opened
        .shell
        .read_with(cx, |shell, _| shell.full_view_made(ROUTINES_VIEW));
    let view = made
        .and_then(|view| view.downcast::<RoutinesView>().ok())
        .unwrap_or_else(|| panic!("the Routines view was made"));
    view.read_with(cx, |view, _| view.form().cloned())
        .unwrap_or_else(|| panic!("the form is shown"))
}

fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, menu: &'static str, index: usize) {
    click(cx, window, menu);
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(
            helmsmith_desktop::views::sheet_menu::choice_id(menu, index),
            cx,
        );
    });
    frame(cx, window);
}

fn advance(cx: &mut TestAppContext, window: WindowHandle<Root>, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, window);
}

fn checks(opened: &Opened) -> usize {
    opened.fake.count(|c| matches!(c, RoutineCommand::Check(_)))
}

/// A check that found nothing: `next` due times and no warning.
fn fine(next: usize) -> ScheduleCheck {
    let due = |ix: usize| DueTime {
        at: at("2026-12-29T13:50:00Z") + chrono::TimeDelta::days(i64::try_from(ix).unwrap_or(0)),
        local: format!("2026-12-{}T08:50", 29 + ix),
        app_local: None,
    };
    ScheduleCheck {
        problem: None,
        preset: None,
        next: (0..next).map(due).collect(),
        runs_a_day: 1,
        warnings: Vec::new(),
    }
}

/// New routine, Custom chosen, the keyboard in its lines' box.
fn custom(cx: &mut TestAppContext, opened: &Opened) {
    click(cx, opened.window, NEW_ROUTINE_ID);
    choose(cx, opened.window, WHEN_ID, CUSTOM);
    click(cx, opened.window, CUSTOM_ID);
}

fn key(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| window.input(text, cx));
    frame(cx, window);
}

#[gpui_kit::test]
fn the_zone_defaults_to_this_computer_s(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    click(cx, opened.window, NEW_ROUTINE_ID);
    choose(cx, opened.window, WHEN_ID, EVERY_DAY);
    let form = form(cx, &opened);
    assert_eq!(
        form.read_with(cx, |form, cx| form.zone_text(cx)),
        "America/New_York"
    );
    assert!(!drawn(cx, opened.window, ZONE_FALLBACK_ID));
}

#[gpui_kit::test]
fn an_unreadable_zone_falls_back_to_utc_and_says_so(cx: &mut TestAppContext) {
    let opened = open_in(cx, vec![], None);
    click(cx, opened.window, NEW_ROUTINE_ID);
    choose(cx, opened.window, WHEN_ID, EVERY_DAY);
    let form = form(cx, &opened);
    assert_eq!(form.read_with(cx, |form, cx| form.zone_text(cx)), "UTC");
    assert_eq!(
        label_of(cx, opened.window, ZONE_FALLBACK_ID).as_deref(),
        Some(ZONE_FALLBACK_TEXT)
    );
}

#[gpui_kit::test]
fn typing_a_custom_line_checks_it_after_a_pause(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    opened.fake.answer_check(Ok(fine(5)));
    custom(cx, &opened);
    for typed in ["0", " ", "9", " ", "*"] {
        key(cx, opened.window, typed);
        advance(cx, opened.window, Duration::from_millis(50));
    }
    assert_eq!(checks(&opened), 0, "not while typing");
    advance(cx, opened.window, PAUSE);
    assert_eq!(
        checks(&opened),
        1,
        "five keys inside the pause are one check"
    );
    let sent = opened.fake.sent();
    let Some(RoutineCommand::Check(req)) =
        sent.iter().find(|c| matches!(c, RoutineCommand::Check(_)))
    else {
        panic!("a check");
    };
    assert_eq!(req.schedule.times, ["0 9 *"]);
    assert_eq!(req.app_zone.as_deref(), Some("America/New_York"));
}

#[gpui_kit::test]
fn a_late_check_never_replaces_a_newer_one(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    custom(cx, &opened);
    opened.fake.hold_answers();
    key(cx, opened.window, "0 9 * * *");
    advance(cx, opened.window, PAUSE);
    key(cx, opened.window, "\n*/10 * * * *");
    advance(cx, opened.window, PAUSE);
    assert_eq!(checks(&opened), 2);
    let sentence = "Runs every 10 minutes; a routine runs at most every 15 minutes.";
    opened.fake.answer_check(Ok(ScheduleCheck {
        problem: Some(RoutineProblem {
            field: RoutineField::Times,
            message: sentence.into(),
        }),
        ..fine(0)
    }));
    opened.fake.answer_check(Ok(fine(5)));
    opened.fake.release_last();
    frame(cx, opened.window);
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        label_of(cx, opened.window, problem_id(RoutineField::Times)).as_deref(),
        Some(sentence),
        "the older round's answer came last and was not taken"
    );
    assert!(!drawn(cx, opened.window, due_id(0)));
    assert!(disabled(cx, opened.window, SAVE_ID));
}

#[gpui_kit::test]
fn save_waits_for_the_newest_check(cx: &mut TestAppContext) {
    let mut start = routine("Start of day");
    start.spec = spec(serde_json::json!({
        "label": "Start of day", "prompt": "Plan the day",
        "schedule": {"zone": "UTC", "times": ["0 9 * * *"]},
        "repository": helmsmith_protocol::ids::RepoId::new()
    }));
    let opened = open(cx, vec![start.clone()]);
    opened.fake.answer_check(Ok(fine(1)));
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert!(
        !disabled(cx, opened.window, SAVE_ID),
        "the opening's check answered"
    );
    click(cx, opened.window, CUSTOM_ID);
    key(cx, opened.window, "1");
    advance(cx, opened.window, Duration::from_millis(100));
    assert!(
        disabled(cx, opened.window, SAVE_ID),
        "from the key, before the pause ends"
    );
    click(cx, opened.window, SAVE_ID);
    assert!(
        !opened
            .fake
            .sent()
            .iter()
            .any(|c| matches!(c, RoutineCommand::Update(..))),
        "no save is sent"
    );
    opened.fake.answer_check(Ok(fine(1)));
    advance(cx, opened.window, PAUSE);
    assert!(
        !disabled(cx, opened.window, SAVE_ID),
        "the newest round answered"
    );
    opened.fake.answer_routine(Ok(start));
    click(cx, opened.window, SAVE_ID);
    assert!(opened
        .fake
        .sent()
        .iter()
        .any(|c| matches!(c, RoutineCommand::Update(..))));
}

#[gpui_kit::test]
fn a_check_that_fails_lets_save_through_and_says_so(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    opened
        .fake
        .answer_check(Err(api_error(503, "routines_unavailable", "down")));
    custom(cx, &opened);
    key(cx, opened.window, "0 9 * * *");
    advance(cx, opened.window, PAUSE);
    assert_eq!(
        label_of(cx, opened.window, CHECK_FAILED_ID).as_deref(),
        Some(CHECK_FAILED_TEXT)
    );
    assert!(!disabled(cx, opened.window, SAVE_ID), "a refusal");

    let silent = open(cx, vec![]);
    custom(cx, &silent);
    silent.fake.hold_answers();
    key(cx, silent.window, "0 9 * * *");
    advance(cx, silent.window, PAUSE);
    assert!(disabled(cx, silent.window, SAVE_ID));
    advance(cx, silent.window, TIMEOUT + Duration::from_secs(1));
    assert!(drawn(cx, silent.window, CHECK_FAILED_ID));
    assert!(
        !disabled(cx, silent.window, SAVE_ID),
        "no answer past the timeout"
    );
}

#[gpui_kit::test]
fn an_edit_whose_check_fails_still_opens_on_its_preset(cx: &mut TestAppContext) {
    let mut start = routine("Start of day");
    start.spec = spec(serde_json::json!({
        "label": "Start of day", "prompt": "Plan the day",
        "schedule": {"zone": "UTC", "times": ["0 9 * * MON-FRI"]}
    }));
    start.preset = Some(SchedulePreset::Weekdays {
        at: ClockTime { hour: 9, minute: 0 },
    });
    let opened = open(cx, vec![start]);
    opened
        .fake
        .answer_check(Err(api_error(503, "routines_unavailable", "down")));
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert_eq!(
        name_of(cx, opened.window, WHEN_ID).as_deref(),
        Some("Weekdays")
    );
    assert!(drawn(cx, opened.window, CHECK_FAILED_ID));
}

#[gpui_kit::test]
fn a_problem_is_shown_under_its_field_and_stops_save(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    let sentence = "Runs every 10 minutes; a routine runs at most every 15 minutes.";
    opened.fake.answer_check(Ok(ScheduleCheck {
        problem: Some(RoutineProblem {
            field: RoutineField::Times,
            message: sentence.into(),
        }),
        ..fine(0)
    }));
    custom(cx, &opened);
    key(cx, opened.window, "*/10 * * * *");
    advance(cx, opened.window, PAUSE);
    assert_eq!(
        label_of(cx, opened.window, problem_id(RoutineField::Times)).as_deref(),
        Some(sentence)
    );
    assert!(disabled(cx, opened.window, SAVE_ID));
}

#[gpui_kit::test]
fn the_next_five_and_the_warnings_are_shown(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    let warning =
        "Runs 96 times a day, but its cap is 24 a day: on such a day it stops at 6:00 AM.";
    opened.fake.answer_check(Ok(ScheduleCheck {
        warnings: vec![ScheduleWarning {
            code: WarningCode::OverRoutineCap,
            message: warning.into(),
        }],
        ..fine(5)
    }));
    custom(cx, &opened);
    key(cx, opened.window, "*/15 * * * *");
    advance(cx, opened.window, PAUSE);
    for ix in 0..5 {
        assert!(drawn(cx, opened.window, due_id(ix)), "due {ix}");
    }
    assert!(!drawn(cx, opened.window, due_id(5)));
    assert_eq!(
        label_of(cx, opened.window, warning_id(0)).as_deref(),
        Some(warning)
    );
}

#[gpui_kit::test]
fn choosing_on_demand_drops_the_schedule(cx: &mut TestAppContext) {
    let mut start = routine("Start of day");
    start.spec = spec(serde_json::json!({
        "label": "Start of day", "prompt": "Plan the day",
        "schedule": {"zone": "UTC", "times": ["0 9 * * *"]},
        "repository": helmsmith_protocol::ids::RepoId::new()
    }));
    let opened = open(cx, vec![start.clone()]);
    opened.fake.answer_check(Ok(fine(1)));
    click(cx, opened.window, DETAIL_EDIT_ID);
    choose(cx, opened.window, WHEN_ID, ON_DEMAND);
    opened.fake.answer_routine(Ok(start));
    click(cx, opened.window, SAVE_ID);
    let sent = opened.fake.sent();
    let Some(RoutineCommand::Update(_, save)) = sent
        .iter()
        .find(|c| matches!(c, RoutineCommand::Update(..)))
    else {
        panic!("an update: {sent:?}");
    };
    assert_eq!(save.routine.schedule, None, "on demand");
    assert_eq!(
        serde_json::to_value(&save.routine).unwrap_or_default()["schedule"],
        serde_json::Value::Null
    );
}
