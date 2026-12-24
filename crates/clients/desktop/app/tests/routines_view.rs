//! The Routines button and the cards of the shown runtime's routines: where
//! the button sits, the heading, the reading, empty and failed lines, a
//! routine's page and its Pause, the button's mark, a newer routine, the
//! form's place among the cards and pages, and the keyboard.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::page::current_shell;
use common::root::{offline_shells, open_root};
use common::routines::{
    at, new_routine, open_routine, routine, routines_at, spec, studio_with_laptop, FakeRoutines,
    RoutineCommand, ROUTINES,
};
use common::steps::{click, disabled, drawn, frame, label_of, with_window};
use common::ui::{open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, Pixels, TestAppContext, WindowHandle};
use helmsmith_desktop::left_menu_state::CONFIGS_ORDER;
use helmsmith_desktop_app::app::app_root::AppRootOptions;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::{NextItem, PreviousItem, Shell};
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, card_id, crumb_id, explainer_id, heading_id, notes_id, switcher_id, try_again_id,
};
use helmsmith_desktop_app::app::views::left_menu::LEFT_MENU_CONFIGS_TOGGLE_ID;
use helmsmith_desktop_app::app::views::routine_form::FORM_ID;
use helmsmith_desktop_app::app::views::routines_view::{
    RoutinesView, DETAIL_DELETE_ID, DETAIL_EDIT_ID, DETAIL_LABEL_ID, DETAIL_PAUSE_ID,
    DETAIL_RUN_NOW_ID, ROUTINES_VIEW, ROUTINES_VIEW_ID,
};
use helmsmith_desktop_app::app::views::routines_watch::REREAD_GAP;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::routine::{ClockTime, Routine, SchedulePreset};
use helmsmith_routines_model::card_vm::ROUTINES_EXPLAINER;
use helmsmith_routines_model::list_vm::{READING_TEXT, READ_FAILED_TEXT};

const BUTTON: &str = "full-view-routines";
const MARK: &str = "full-view-routines-mark";

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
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
    Opened {
        window,
        shell,
        fake,
    }
}

/// Opens the view by its button.
fn open_view(cx: &mut TestAppContext, opened: &Opened) {
    click(cx, opened.window, BUTTON);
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

fn view(cx: &mut TestAppContext, opened: &Opened) -> Entity<RoutinesView> {
    let made = opened
        .shell
        .read_with(cx, |shell, _| shell.full_view_made(ROUTINES_VIEW));
    made.and_then(|view| view.downcast::<RoutinesView>().ok())
        .unwrap_or_else(|| panic!("the Routines view was made"))
}

/// The texts drawn inside `id`.
fn texts(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) -> Vec<String> {
    with_window(cx, window, |window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

/// The page's title, as the header's switcher names it.
fn page_title(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    label_of(cx, opened.window, switcher_id(ROUTINES)).and_then(|label| {
        label
            .strip_suffix(", choose another routine")
            .map(str::to_owned)
    })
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
fn the_routines_button_is_in_the_configs_list_after_flows(cx: &mut TestAppContext) {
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
    assert!(
        !drawn(cx, window, BUTTON),
        "the button waits for the Configs toggle"
    );
    click(cx, window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    // The Configs list's rows drawn, top to bottom.
    let mut rows: Vec<(Pixels, &str)> = CONFIGS_ORDER
        .iter()
        .filter_map(|id| {
            let element = ElementId::Name(format!("full-view-{id}").into());
            with_window(cx, window, |window, _| {
                window.try_find(element).map(|e| (e.bounds().top(), *id))
            })
        })
        .collect();
    rows.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    let drawn_ids: Vec<&str> = rows.iter().map(|(_, id)| *id).collect();
    let in_order: Vec<&str> = CONFIGS_ORDER
        .iter()
        .copied()
        .filter(|id| drawn_ids.contains(id))
        .collect();
    assert_eq!(drawn_ids, in_order, "the Configs list's own order");
    let flows = drawn_ids.iter().position(|id| *id == "flows");
    let routines = drawn_ids.iter().position(|id| *id == "routines");
    assert_eq!(
        routines,
        flows.map(|at| at + 1),
        "Routines right after Flows: {drawn_ids:?}"
    );
    let shell = current_shell(cx, &root);
    let opened = Opened {
        window,
        shell,
        fake: FakeRoutines::default(),
    };
    open_view(cx, &opened);
    assert!(
        drawn(cx, window, add_card_id(ROUTINES)),
        "the button opens the view"
    );
}

#[gpui_kit::test]
fn the_button_opens_the_shown_runtime_s_routines(cx: &mut TestAppContext) {
    let start = weekdays("Start of day");
    let opened = open(
        cx,
        FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    assert_eq!(
        label_of(cx, opened.window, heading_id(ROUTINES)).as_deref(),
        Some("Routines on Laptop")
    );
    assert!(drawn(cx, opened.window, add_card_id(ROUTINES)));
    assert_eq!(
        label_of(cx, opened.window, card_id(ROUTINES, &start.id.to_string())).as_deref(),
        Some("Start of day")
    );
    let first = opened
        .fake
        .sent()
        .iter()
        .filter(|c| **c == RoutineCommand::Routines)
        .count();
    assert_eq!(first, 1, "the connect's read; opening reads nothing more");
}

#[gpui_kit::test]
fn the_view_opens_on_its_cards_and_selects_nothing(cx: &mut TestAppContext) {
    let opened = open(
        cx,
        FakeRoutines::listing(
            vec![weekdays("Triage"), weekdays("Nightly deps")],
            "2027-01-10T09:00:00Z",
        ),
    );
    open_view(cx, &opened);
    assert_eq!(routines_at(cx, &opened.shell), (true, false), "the cards");
    assert_eq!(
        view(cx, &opened).read_with(cx, |view, _| view.selected()),
        None
    );
    assert!(!drawn(cx, opened.window, DETAIL_LABEL_ID));
    assert_eq!(
        opened.fake.count(|c| matches!(c, RoutineCommand::Runs(..))),
        0,
        "no routine's History is read"
    );
}

#[gpui_kit::test]
fn before_the_first_answer_it_says_reading(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![], "2027-01-10T09:00:00Z");
    fake.hold_answers();
    let opened = open(cx, fake);
    open_view(cx, &opened);
    assert_eq!(texts(cx, opened.window, notes_id(ROUTINES)), [READING_TEXT]);
}

#[gpui_kit::test]
fn with_no_routines_it_says_so(cx: &mut TestAppContext) {
    let opened = open(cx, FakeRoutines::listing(vec![], "2027-01-10T09:00:00Z"));
    open_view(cx, &opened);
    assert_eq!(
        texts(cx, opened.window, explainer_id(ROUTINES)),
        [ROUTINES_EXPLAINER]
    );
    assert!(drawn(cx, opened.window, add_card_id(ROUTINES)));
}

#[gpui_kit::test]
fn a_failed_read_offers_try_again(cx: &mut TestAppContext) {
    let start = weekdays("Start of day");
    let fake = FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z");
    fake.answer_list(Err(common::routines::api_error(
        503,
        "routines_unavailable",
        "down",
    )));
    let opened = open(cx, fake);
    open_view(cx, &opened);
    assert_eq!(
        texts(cx, opened.window, notes_id(ROUTINES)),
        [READ_FAILED_TEXT]
    );
    cx.executor().advance_clock(REREAD_GAP);
    click(cx, opened.window, try_again_id(ROUTINES));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, opened.window);
    assert_eq!(opened.fake.count(|c| *c == RoutineCommand::Routines), 2);
    assert!(
        drawn(cx, opened.window, card_id(ROUTINES, &start.id.to_string())),
        "the routines are listed"
    );
}

#[gpui_kit::test]
fn pause_is_off_until_its_answer_and_the_card_says_paused(cx: &mut TestAppContext) {
    let start = weekdays("Start of day");
    let id = start.id;
    let opened = open(
        cx,
        FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, id);
    opened.fake.hold_answers();
    let mut paused = start.clone();
    paused.enabled = false;
    paused.next_due_at = None;
    opened.fake.answer_routine(Ok(paused));
    click(cx, opened.window, DETAIL_PAUSE_ID);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Enabled(id, false)),
        1
    );
    assert!(
        disabled(cx, opened.window, DETAIL_PAUSE_ID),
        "off until the answer"
    );
    opened.fake.release();
    frame(cx, opened.window);
    assert!(!disabled(cx, opened.window, DETAIL_PAUSE_ID));
    click(cx, opened.window, crumb_id(ROUTINES));
    assert!(
        texts(cx, opened.window, card_id(ROUTINES, &id.to_string())).contains(&"Paused".to_owned())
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
    open_routine(cx, opened.window, id);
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
    click(cx, opened.window, DETAIL_PAUSE_ID);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Enabled(id, false)),
        1
    );
}

#[gpui_kit::test]
fn tab_goes_from_the_page_through_run_now_pause_edit_and_delete(cx: &mut TestAppContext) {
    let start = weekdays("Start of day");
    let opened = open(
        cx,
        FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, start.id);
    assert!(
        focused(cx, opened.window, ROUTINES_VIEW_ID),
        "a card gives the page the keyboard"
    );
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
    assert!(
        focused(cx, opened.window, ROUTINES_VIEW_ID),
        "back to the page"
    );
}

#[gpui_kit::test]
fn opening_another_routine_hides_a_shown_form_as_escape_does(cx: &mut TestAppContext) {
    let (triage, start) = (weekdays("Triage"), weekdays("Start of day"));
    let opened = open(
        cx,
        FakeRoutines::listing(vec![triage.clone(), start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, start.id);
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert!(drawn(cx, opened.window, FORM_ID), "the form shows");
    click(cx, opened.window, switcher_id(ROUTINES));
    click(
        cx,
        opened.window,
        helmsmith_desktop_app::app::views::full_view_frame::ids::switcher_item_id(
            ROUTINES,
            &triage.id.to_string(),
        ),
    );
    assert!(!drawn(cx, opened.window, FORM_ID), "the form is hidden");
    assert_eq!(page_title(cx, &opened).as_deref(), Some("Triage"));
    open_routine_again(cx, &opened, start.id);
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert!(
        drawn(cx, opened.window, FORM_ID),
        "Edit shows the kept form"
    );
}

/// Back to the cards, then routine `id`'s card.
fn open_routine_again(
    cx: &mut TestAppContext,
    opened: &Opened,
    id: helmsmith_protocol::ids::RoutineId,
) {
    click(cx, opened.window, crumb_id(ROUTINES));
    open_routine(cx, opened.window, id);
}

#[gpui_kit::test]
fn the_add_card_opens_the_form_and_escape_returns_to_the_cards(cx: &mut TestAppContext) {
    let start = weekdays("Start of day");
    let opened = open(
        cx,
        FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, start.id);
    new_routine(cx, opened.window);
    assert!(drawn(cx, opened.window, FORM_ID), "the form shows");
    assert_eq!(page_title(cx, &opened).as_deref(), Some("New routine"));
    press(cx, opened.window, "escape");
    assert_eq!(
        routines_at(cx, &opened.shell),
        (true, false),
        "the cards, not the routine's page"
    );
    assert!(
        focused(
            cx,
            opened.window,
            helmsmith_desktop_app::app::views::full_view_frame::ids::cards_id(ROUTINES)
        ),
        "the grid has the keyboard"
    );
}

#[gpui_kit::test]
fn cmd_brackets_in_the_form_do_nothing(cx: &mut TestAppContext) {
    let (triage, start) = (weekdays("Triage"), weekdays("Start of day"));
    let opened = open(
        cx,
        FakeRoutines::listing(vec![triage, start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, start.id);
    click(cx, opened.window, DETAIL_EDIT_ID);
    let form = view(cx, &opened)
        .read_with(cx, |view, _| view.form().cloned())
        .unwrap_or_else(|| panic!("the form shows"));
    let fields = with_window(cx, opened.window, |_, cx| {
        let form = form.read(cx);
        (form.label_focus(cx), form.prompt_focus(cx))
    });
    for field in [fields.0, fields.1] {
        with_window(cx, opened.window, |window, cx| field.focus(window, cx));
        frame(cx, opened.window);
        press(cx, opened.window, "cmd-]");
        // As the View menu's item does: the action itself, on the focus path.
        with_window(cx, opened.window, |window, cx| {
            window.dispatch_action(Box::new(NextItem), cx);
            window.dispatch_action(Box::new(PreviousItem), cx);
        });
        frame(cx, opened.window);
        assert!(drawn(cx, opened.window, FORM_ID), "the form still shows");
        assert_eq!(
            view(cx, &opened).read_with(cx, |view, _| view.selected()),
            Some(start.id),
            "and the routine stays"
        );
    }
}

#[gpui_kit::test]
fn cmd_brackets_step_through_the_routines_by_label(cx: &mut TestAppContext) {
    let (triage, nightly, start) = (
        weekdays("Triage"),
        weekdays("Nightly deps"),
        weekdays("Start of day"),
    );
    let opened = open(
        cx,
        FakeRoutines::listing(vec![triage, nightly.clone(), start], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, nightly.id);
    let mut titles = Vec::new();
    for _ in 0..3 {
        press(cx, opened.window, "cmd-]");
        titles.push(page_title(cx, &opened).unwrap_or_default());
    }
    assert_eq!(titles, ["Start of day", "Triage", "Nightly deps"]);
    press(cx, opened.window, "cmd-[");
    assert_eq!(page_title(cx, &opened).as_deref(), Some("Triage"));
    assert_eq!(
        label_of(cx, opened.window, DETAIL_LABEL_ID).as_deref(),
        Some("Triage")
    );
}

#[gpui_kit::test]
fn a_routine_deleted_elsewhere_returns_to_the_cards(cx: &mut TestAppContext) {
    let (triage, start) = (weekdays("Triage"), weekdays("Start of day"));
    let opened = open(
        cx,
        FakeRoutines::listing(vec![triage.clone(), start.clone()], "2027-01-10T09:00:00Z"),
    );
    open_view(cx, &opened);
    open_routine(cx, opened.window, start.id);
    assert_eq!(routines_at(cx, &opened.shell), (true, true));
    let state = opened.shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::feature(
                helmsmith_desktop_app::app::routines::RoutinesAction::Removed(start.id),
            ),
            cx,
        );
    });
    frame(cx, opened.window);
    assert_eq!(routines_at(cx, &opened.shell), (true, false), "the cards");
    assert!(!drawn(
        cx,
        opened.window,
        card_id(ROUTINES, &start.id.to_string())
    ));
    assert!(
        focused(
            cx,
            opened.window,
            helmsmith_desktop_app::app::views::full_view_frame::ids::cards_id(ROUTINES)
        ),
        "the grid has the keyboard"
    );
}
