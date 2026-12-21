//! Headless checks of the sheet that sets what a monitor runs when it
//! alerts, opened by `When it alerts…` on a monitor's row in the Alerts
//! entry: it reads what the monitor runs first and never writes over what it
//! could not read, lists the operations that apply, those that make an intent
//! too (and the one read, whatever it is, checked), sends only a change, and
//! says what came of it. Nothing is offered or sent while what applies is not
//! known or the link is down.
//!
//! Every shell here is offline and connected: its operation and monitor
//! commands are fakes, its daemon lists GitHub, its runtime is `build box`,
//! and it holds the operations `triage` (one record, a chat), `make` (one
//! record, an intent) and `sum` (a view's records, a chat), the person's
//! monitor `m1` (`Stale issues`) and GitHub's monitor `p1`, each over GitHub's
//! issues and of kind `each`.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::FakeMonitors;
use common::operations::{
    caps, container_defaults, defaults_with, follow_up, issue_monitor, operation, FakeOperations,
    OpCommand,
};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::label::Label;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, Bounds, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Role, TestAppContext,
    WindowHandle,
};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::layout_store::{
    BottomPaneLayout, MAX_LEFT_PANE_WIDTH, MIN_CENTER_WIDTH, MIN_WINDOW_SIZE,
};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::monitors::MonitorsAction;
use helmsmith_desktop_app::app::on_alert_vm::{
    removed_text, saved_text, unread_text, CONTAINER_TEXT, ON_ALERT_SILENT_TEXT, ON_ALERT_TEXT,
    PLUGINS_UNREAD_TEXT, UNLISTED_TEXT,
};
use helmsmith_desktop_app::app::operation_form_vm::ceiling_text;
use helmsmith_desktop_app::app::operations::{OperationsAction, OperationsModel, OperationsRead};
use helmsmith_desktop_app::app::operations_vm::OPERATIONS_UNREAD_TEXT;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::sheet_vm::CLOSE_LABEL;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{ShellServices, ShellState};
use helmsmith_desktop_app::app::table_vm::LOADING_TEXT;
use helmsmith_desktop_app::app::view_models::{
    LeftPaneMode, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use helmsmith_desktop_app::app::views::alerts::{
    monitor_delete_id, monitor_edit_id, monitor_enable_id, monitor_follow_up_line_id,
    monitor_mute_id, monitor_on_alert_id, monitor_row_id,
};
use helmsmith_desktop_app::app::views::alerts_watch::REREAD_GAP;
use helmsmith_desktop_app::app::views::on_alert_sheet::{
    on_alert_choice_id, ON_ALERT_CANCEL_ID, ON_ALERT_CEILING_ID, ON_ALERT_CONTAINER_ID,
    ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAID_ID, ON_ALERT_SAVE_ID,
    ON_ALERT_SHEET_ID, ON_ALERT_TEXT_ID, ON_ALERT_TITLE_ID, ON_ALERT_TRY_AGAIN_ID,
};
use helmsmith_desktop_app::app::views::rail::{RailEntry, RAIL_ALERTS_ID};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::monitor::{Monitor, MonitorKind, MonitorOrigin};
use helmsmith_protocol::prompt_operation::{
    CapSetting, MonitorFollowUp, OnAlert, OperationOutcome, OperationScope, PromptOperation,
};

const TIMEOUT: Duration = Duration::from_secs(5);
const RUNTIME: &str = "build box";
/// A dialog opened over the sheet: a `Label` with this id.
const OVER_ID: &str = "over-dialog";
/// The daemon's fixed sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";
/// Where `10` is in the `Run cap` menu: after `Default (5)`, `No limit`, 1, 2, 3 and 5.
const RUN_CAP_TEN: usize = 6;

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("the window's closure did not run"))
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
fn text(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether the control `id` is drawn and not disabled.
fn enabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.disabled() != Some(true))
    })
}

/// Whether the element `id` has the keyboard.
fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
}

/// Chooses entry `index` of the sheet's menu `menu`.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, menu: &'static str, index: usize) {
    click(cx, window, menu);
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(on_alert_choice_id(menu, index), cx)
    });
    frame(cx, window);
}

/// The texts of the entries of the sheet's menu `menu`, in order, read with
/// the menu open; Escape closes it again.
fn entries(cx: &mut TestAppContext, window: WindowHandle<Root>, menu: &'static str) -> Vec<String> {
    click(cx, window, menu);
    let texts = with_window(cx, window, |window, _| {
        let open = window.within("popup-menu");
        (0..)
            .map_while(|index| {
                open.try_find(on_alert_choice_id(menu, index))
                    .map(|entry| entry.label().unwrap_or_default().to_owned())
            })
            .collect()
    });
    press(cx, window, "escape");
    texts
}

/// A left click at `at` on the frame as last drawn.
fn click_at(window: &mut gpui_kit::Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
    let modifiers = Modifiers::default();
    window.dispatch_event(
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
        }
        .to_platform_input(),
        cx,
    );
}

/// Presses Tab until `id` has the keyboard, at most 32 times; whether it took it.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    (0..32).any(|_| {
        let has = focused(cx, window, id.clone());
        if !has {
            press(cx, window, "tab");
        }
        has
    })
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    services: ShellServices,
    fake: FakeOperations,
    monitors: Rc<FakeMonitors>,
}

/// The GitHub plugin, loaded with no tools.
fn github_loaded() -> Action {
    Action::feature(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: Vec::new(),
    })
}

/// The person's monitor `m1` (`Stale issues`) and GitHub's `p1`.
fn both_monitors() -> Vec<Monitor> {
    vec![
        issue_monitor("m1", "Stale issues", MonitorKind::Each),
        plugin_monitor(),
    ]
}

/// `triage` (a chat on one record), `make` (an intent on one record) and
/// `sum` (a chat on a view's records), each over GitHub's issues.
fn operations() -> Vec<PromptOperation> {
    let mut make = operation("make", OperationScope::Row);
    make.outcome = OperationOutcome::Intent;
    vec![
        operation("triage", OperationScope::Row),
        make,
        operation("sum", OperationScope::Dataset),
    ]
}

/// GitHub's own monitor `p1`, `Plugin issues`.
fn plugin_monitor() -> Monitor {
    Monitor {
        origin: MonitorOrigin::Plugin {
            plugin_id: "github".into(),
        },
        ..issue_monitor("p1", "Plugin issues", MonitorKind::Each)
    }
}

fn open(cx: &mut TestAppContext) -> Opened {
    open_with(cx, Vec::new())
}

/// The shell, its connect's reads answered with [`operations`],
/// `follow_ups`, the caps 2000 and 5 and no call, and the monitors `m1` and
/// `p1`; the Alerts entry open, the bottom pane closed so the rows have room.
fn open_with(cx: &mut TestAppContext, follow_ups: Vec<MonitorFollowUp>) -> Opened {
    open_sized(cx, follow_ups, both_monitors(), WINDOW)
}

/// The window of [`open_with`].
const WINDOW: (f32, f32) = (1200., 1600.);

/// [`open_with`] with the monitors `held`, in a window `size` wide and high.
fn open_sized(
    cx: &mut TestAppContext,
    follow_ups: Vec<MonitorFollowUp>,
    held: Vec<Monitor>,
    size: (f32, f32),
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = FakeOperations::default();
    fake.answer_operations(Ok(operations()));
    fake.answer_follow_ups(Ok(follow_ups));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let monitors = Rc::new(FakeMonitors::default());
    monitors.answer_monitors(Ok(held));
    monitors.answer_open_alerts(Ok(Vec::new()));
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        monitor_commands: Some(monitors.clone()),
        command_timeout: Some(TIMEOUT),
        runtime_name: Some(RUNTIME.to_owned()),
        actions: vec![github_loaded()],
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, size);
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    services.chrome.update(cx, |chrome, cx| {
        chrome.set_bottom_layout(
            BottomPaneLayout {
                open: false,
                height: px(700.),
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, RAIL_ALERTS_ID);
    Opened {
        window,
        shell,
        state,
        services,
        fake,
        monitors,
    }
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// `When it alerts…` on monitor `id`'s row, its read answered with `read`.
fn open_sheet(cx: &mut TestAppContext, opened: &Opened, id: &str, read: Option<MonitorFollowUp>) {
    opened.fake.answer_on_alert(Ok(read));
    click(cx, opened.window, monitor_on_alert_id(id));
}

fn model(cx: &mut TestAppContext, opened: &Opened) -> OperationsModel {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().plugins().read(cx).operations().clone()
    })
}

fn status_text(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    opened
        .services
        .chrome
        .read_with(cx, |chrome, _| chrome.status().map(|s| s.text.clone()))
}

/// The commands that would change what a monitor runs.
fn writes(fake: &FakeOperations) -> Vec<OpCommand> {
    fake.sent()
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                OpCommand::SetOnAlert { .. } | OpCommand::RemoveOnAlert(_)
            )
        })
        .collect()
}

/// How many reads of every monitor's follow-up were sent.
fn follow_up_reads(fake: &FakeOperations) -> usize {
    fake.sent()
        .iter()
        .filter(|command| **command == OpCommand::FollowUps)
        .count()
}

/// The operations are known and current.
fn current(cx: &mut TestAppContext, opened: &Opened) -> bool {
    let held = model(cx, opened);
    held.known() && held.operations_current()
}

/// Queues the answers of one more read of the operations, the follow-ups
/// and the caps, as the connect's.
fn answer_reread(fake: &FakeOperations) {
    fake.answer_operations(Ok(operations()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
}

/// Connected again, the connect's reads answered as the first's.
fn reconnect(cx: &mut TestAppContext, opened: &Opened) {
    answer_reread(&opened.fake);
    opened.fake.answer_calls(Ok(Vec::new()));
    opened.monitors.answer_monitors(Ok(both_monitors()));
    opened.monitors.answer_open_alerts(Ok(Vec::new()));
    dispatch(cx, opened, Action::ConnectionChanged(Connection::Connected));
}

/// The link drops.
fn drop_link(cx: &mut TestAppContext, opened: &Opened) {
    dispatch(
        cx,
        opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
}

#[gpui_kit::test]
fn the_sheet_lists_the_operations_that_apply_and_says_why(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    assert_eq!(
        opened
            .fake
            .sent()
            .iter()
            .filter(|command| matches!(command, OpCommand::OnAlert(_)))
            .collect::<Vec<_>>(),
        [&OpCommand::OnAlert("m1".into())],
        "the sheet reads what m1 runs, once"
    );
    assert_eq!(
        text(cx, window, ON_ALERT_TITLE_ID).as_deref(),
        Some("When Stale issues alerts")
    );
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("None")
    );
    // `make`, which makes an intent, is listed as `triage` is; `sum` takes a view's records.
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage triage", "Triage make"]
    );
    assert_eq!(
        text(cx, window, ON_ALERT_TEXT_ID).as_deref(),
        Some(ON_ALERT_TEXT)
    );
    assert_eq!(
        text(cx, window, ON_ALERT_CONTAINER_ID).as_deref(),
        Some(CONTAINER_TEXT)
    );
    assert_eq!(
        text(cx, window, ON_ALERT_CEILING_ID),
        Some(ceiling_text(RUNTIME))
    );
    // No line says an operation that makes an intent is left out.
    assert!(!drawn(cx, window, "on-alert-no-intent"));
    assert!(
        !enabled(cx, window, ON_ALERT_RUN_CAP_ID),
        "a run cap with no operation"
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "nothing changed");
    // Nothing offers to turn automatic intents on or off: the sheet's controls are
    // its two menus, Cancel and Save, and it holds no tick.
    let (buttons, ticks) = with_window(cx, window, |window, _| {
        let sheet = window.within(ON_ALERT_SHEET_ID);
        (
            sheet.find_all_by_role(Role::Button).len(),
            sheet.find_all_by_role(Role::CheckBox).len(),
        )
    });
    assert_eq!((buttons, ticks), (4, 0));
}

#[gpui_kit::test]
fn an_unread_follow_up_is_never_written_over(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.hold_answers();
    click(cx, window, monitor_on_alert_id("m1"));
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAVE_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    opened.fake.answer_on_alert(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    opened.fake.release();
    frame(cx, window);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some("What this monitor runs could not be read: internal error")
    );
    assert!(drawn(cx, window, ON_ALERT_TRY_AGAIN_ID));
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAVE_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    assert!(writes(&opened.fake).is_empty());
    opened
        .fake
        .answer_on_alert(Ok(Some(follow_up("m1", "triage"))));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage triage")
    );
    assert!(!drawn(cx, window, ON_ALERT_TRY_AGAIN_ID));
    assert!(!drawn(cx, window, ON_ALERT_SAID_ID));
    assert!(
        !enabled(cx, window, ON_ALERT_SAVE_ID),
        "Save is on with nothing changed"
    );
    choose(cx, window, ON_ALERT_RUN_CAP_ID, RUN_CAP_TEN);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    assert!(writes(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn save_sets_and_none_takes_it_off(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    choose(cx, window, ON_ALERT_RUN_CAP_ID, RUN_CAP_TEN);
    assert_eq!(text(cx, window, ON_ALERT_RUN_CAP_ID).as_deref(), Some("10"));
    let mut saved = follow_up("m1", "triage");
    saved.on_alert.run_cap = CapSetting::Limit(10);
    opened.fake.answer_set_on_alert(Ok(saved.clone()));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert_eq!(
        writes(&opened.fake),
        [OpCommand::SetOnAlert {
            monitor: "m1".into(),
            on_alert: OnAlert {
                operation_id: "triage".into(),
                run_cap: CapSetting::Limit(10),
            },
        }]
    );
    assert!(
        !drawn(cx, window, ON_ALERT_SHEET_ID),
        "the answer closes it"
    );
    assert_eq!(model(cx, &opened).follow_up("m1"), Some(&saved));
    assert_eq!(status_text(cx, &opened), Some(saved_text("Stale issues")));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Saved what Stale issues runs when it alerts.")
    );

    open_sheet(cx, &opened, "m1", Some(saved));
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage triage")
    );
    assert_eq!(text(cx, window, ON_ALERT_RUN_CAP_ID).as_deref(), Some("10"));
    choose(cx, window, ON_ALERT_OPERATION_ID, 0);
    assert!(!enabled(cx, window, ON_ALERT_RUN_CAP_ID));
    opened.fake.answer_remove_on_alert(Ok(()));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert_eq!(
        writes(&opened.fake).last(),
        Some(&OpCommand::RemoveOnAlert("m1".into()))
    );
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert_eq!(model(cx, &opened).follow_up("m1"), None);
    assert_eq!(status_text(cx, &opened), Some(removed_text("Stale issues")));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Stale issues runs no operation when it alerts now.")
    );
}

#[gpui_kit::test]
fn a_refusal_stays_in_the_sheet(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    choose(cx, window, ON_ALERT_RUN_CAP_ID, RUN_CAP_TEN);
    opened
        .fake
        .answer_set_on_alert(Err(FakeOperations::api_error(
            400,
            "invalid_on_alert",
            "an each monitor runs an operation on one record",
        )));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some("an each monitor runs an operation on one record")
    );
    assert!(drawn(cx, window, ON_ALERT_SHEET_ID));
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage triage")
    );
    assert_eq!(text(cx, window, ON_ALERT_RUN_CAP_ID).as_deref(), Some("10"));
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    assert_eq!(model(cx, &opened).follow_up("m1"), None);
}

#[gpui_kit::test]
fn a_silent_save_says_to_look_and_reads_the_follow_ups_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    let reads = follow_up_reads(&opened.fake);
    opened.fake.hold_answers();
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "a second save");
    assert!(!enabled(cx, window, ON_ALERT_CANCEL_ID));
    press(cx, window, "escape");
    assert!(
        drawn(cx, window, ON_ALERT_SHEET_ID),
        "Escape closed it while the save was out"
    );
    answer_reread(&opened.fake);
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(ON_ALERT_SILENT_TEXT)
    );
    assert!(
        enabled(cx, window, ON_ALERT_SAVE_ID),
        "Save may be sent again"
    );
    assert!(
        current(cx, &opened),
        "the operations were marked not current"
    );
    opened.fake.release();
    frame(cx, window);
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(
        follow_up_reads(&opened.fake),
        reads + 1,
        "the follow-ups were not read again"
    );
    assert!(
        current(cx, &opened),
        "the operations were marked not current"
    );
    assert!(drawn(cx, window, ON_ALERT_SHEET_ID));
}

#[gpui_kit::test]
fn a_plugin_s_monitor_takes_an_operation_too(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    assert!(drawn(cx, window, monitor_on_alert_id("p1")));
    assert!(!drawn(cx, window, monitor_edit_id("p1")), "p1 has Edit…");
    open_sheet(cx, &opened, "p1", None);
    assert_eq!(
        text(cx, window, ON_ALERT_TITLE_ID).as_deref(),
        Some("When Plugin issues alerts")
    );
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    opened
        .fake
        .answer_set_on_alert(Ok(follow_up("p1", "triage")));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert_eq!(
        writes(&opened.fake),
        [OpCommand::SetOnAlert {
            monitor: "p1".into(),
            on_alert: OnAlert {
                operation_id: "triage".into(),
                run_cap: CapSetting::Default,
            },
        }]
    );
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert_eq!(status_text(cx, &opened), Some(saved_text("Plugin issues")));
}

#[gpui_kit::test]
fn the_sheet_s_read_brings_the_row_up_to_date(cx: &mut TestAppContext) {
    let mut held = follow_up("m1", "triage");
    held.runs_last_day = 4;
    let opened = open_with(cx, vec![held.clone()]);
    let window = opened.window;
    assert_eq!(
        text(cx, window, monitor_follow_up_line_id("m1", 1)).as_deref(),
        Some("Run cap: Default (5). Automatic runs in the last 24 hours: 4.")
    );
    let mut now = held;
    now.runs_last_day = 1;
    open_sheet(cx, &opened, "m1", Some(now));
    click(cx, window, ON_ALERT_CANCEL_ID);
    assert_eq!(
        text(cx, window, monitor_follow_up_line_id("m1", 1)).as_deref(),
        Some("Run cap: Default (5). Automatic runs in the last 24 hours: 1.")
    );
    open_sheet(cx, &opened, "m1", None);
    click(cx, window, ON_ALERT_CANCEL_ID);
    assert!(!drawn(cx, window, monitor_follow_up_line_id("m1", 0)));
}

#[gpui_kit::test]
fn an_intent_operation_is_offered_and_saved_as_a_chat_one_is(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage triage", "Triage make"]
    );
    choose(cx, window, ON_ALERT_OPERATION_ID, 2);
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage make")
    );
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    opened.fake.answer_set_on_alert(Ok(follow_up("m1", "make")));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert_eq!(
        writes(&opened.fake),
        [OpCommand::SetOnAlert {
            monitor: "m1".into(),
            on_alert: OnAlert {
                operation_id: "make".into(),
                run_cap: CapSetting::Default,
            },
        }]
    );
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert_eq!(status_text(cx, &opened), Some(saved_text("Stale issues")));
    // Read again, it is checked among the others, and stays so.
    open_sheet(cx, &opened, "m1", Some(follow_up("m1", "make")));
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage make")
    );
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage triage", "Triage make"]
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID));
}

#[gpui_kit::test]
fn an_operation_that_no_longer_applies_stays_until_another_is_picked(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    // `sum` takes a view's records: an `each` monitor no longer takes it.
    open_sheet(cx, &opened, "m1", Some(follow_up("m1", "sum")));
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage sum")
    );
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage triage", "Triage make", "Triage sum"]
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID));
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage triage", "Triage make", "Triage sum"],
        "the operation read is no longer offered"
    );
    choose(cx, window, ON_ALERT_OPERATION_ID, 3);
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID));
    click(cx, window, ON_ALERT_CANCEL_ID);
    // One the model does not hold.
    open_sheet(cx, &opened, "m1", Some(follow_up("m1", "gone")));
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some(UNLISTED_TEXT)
    );
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage triage", "Triage make", UNLISTED_TEXT]
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID));
    assert!(writes(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn nothing_is_offered_while_what_applies_is_not_known(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", Some(follow_up("m1", "triage")));
    choose(cx, window, ON_ALERT_RUN_CAP_ID, RUN_CAP_TEN);
    assert!(enabled(cx, window, ON_ALERT_OPERATION_ID));
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    // The plugins are not known: what applies is not known.
    dispatch(cx, &opened, Action::feature(PluginsAction::Unknown));
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAVE_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(PLUGINS_UNREAD_TEXT),
        "a failed read of the plugins is said to load"
    );
    assert!(!drawn(cx, window, ON_ALERT_TRY_AGAIN_ID), "a new control");
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage triage"),
        "the operation read is still named"
    );
    dispatch(cx, &opened, github_loaded());
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    // The operations are not known.
    dispatch(
        cx,
        &opened,
        Action::feature(OperationsAction::Read(OperationsRead {
            number: 50,
            operations: None,
            follow_ups: Some(Vec::new()),
            caps: Some(caps(Some(2000), Some(5))),
            calls: None,
            failure: Some(STORE_SENTENCE.into()),
        })),
    );
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAVE_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID),
        Some(format!("{OPERATIONS_UNREAD_TEXT}{STORE_SENTENCE}"))
    );
    assert_eq!(
        text(cx, window, ON_ALERT_OPERATION_ID).as_deref(),
        Some("Triage triage"),
        "the operation read is named from a list that is not known"
    );
    assert!(writes(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn nothing_is_sent_while_the_link_is_down(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "Save is on");
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(writes(&opened.fake).is_empty());
    assert!(drawn(cx, window, ON_ALERT_SHEET_ID));
    click(cx, window, ON_ALERT_CANCEL_ID);
    assert!(
        !drawn(cx, window, monitor_on_alert_id("m1")),
        "When it alerts… is offered while the link is down"
    );
    // Connected again and read, the button and Save are back.
    reconnect(cx, &opened);
    assert!(drawn(cx, window, monitor_on_alert_id("m1")));
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
}

#[gpui_kit::test]
fn cancel_has_the_keyboard_and_only_escape_and_cancel_close(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    assert!(
        focused(cx, window, ON_ALERT_CANCEL_ID),
        "Cancel has the keyboard"
    );
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    press(cx, window, "enter");
    assert!(writes(&opened.fake).is_empty(), "Enter saved");
    assert!(drawn(cx, window, ON_ALERT_SHEET_ID), "Enter closed it");
    with_window(cx, window, |window, cx| {
        let sheet = window.find(ON_ALERT_SHEET_ID).bounds();
        assert!(sheet.left() > px(120.), "the dialog is centred");
        click_at(window, Point::new(px(100.), sheet.center().y), cx);
    });
    frame(cx, window);
    assert!(drawn(cx, window, ON_ALERT_SHEET_ID), "the click closed it");
    press(cx, window, "escape");
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert!(writes(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn the_keyboard_stays_in_the_sheet_when_try_again_goes(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.answer_on_alert(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    click(cx, window, monitor_on_alert_id("m1"));
    opened.fake.answer_on_alert(Ok(None));
    assert!(
        tab_to(cx, window, ON_ALERT_TRY_AGAIN_ID),
        "Try again never took the keyboard"
    );
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert!(!drawn(cx, window, ON_ALERT_TRY_AGAIN_ID));
    assert!(
        focused(cx, window, ON_ALERT_SHEET_ID),
        "the keyboard left the sheet"
    );
    with_window(cx, window, |window, _| {
        let sheet = window.find(ON_ALERT_SHEET_ID);
        assert_eq!(
            (sheet.role(), sheet.label()),
            (Some(Role::Group), Some("When Stale issues alerts"))
        );
    });
    press(cx, window, "escape");
    assert!(
        !drawn(cx, window, ON_ALERT_SHEET_ID),
        "Escape stopped working"
    );
}

#[gpui_kit::test]
fn a_save_answered_under_another_dialog_closes_no_dialog(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    opened
        .fake
        .answer_set_on_alert(Ok(follow_up("m1", "triage")));
    opened.fake.hold_answers();
    click(cx, window, ON_ALERT_SAVE_ID);
    with_window(cx, window, |window, cx| {
        window.open_dialog(cx, |dialog, _, _| {
            dialog.child(Label::new("Over the sheet").id(OVER_ID))
        });
    });
    frame(cx, window);
    opened.fake.release();
    frame(cx, window);
    assert!(drawn(cx, window, OVER_ID), "the other dialog stays open");
    assert!(
        drawn(cx, window, ON_ALERT_SHEET_ID),
        "and so does the sheet"
    );
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID),
        Some(saved_text("Stale issues"))
    );
    assert!(!drawn(cx, window, ON_ALERT_SAVE_ID), "Save is gone");
    assert!(!enabled(cx, window, ON_ALERT_OPERATION_ID));
    assert_eq!(
        text(cx, window, ON_ALERT_CANCEL_ID).as_deref(),
        Some(CLOSE_LABEL)
    );
    with_window(cx, window, |window, cx| window.close_dialog(cx));
    frame(cx, window);
    assert!(!drawn(cx, window, OVER_ID));
    click(cx, window, ON_ALERT_CANCEL_ID);
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert_eq!(writes(&opened.fake).len(), 1, "one save");
}

#[gpui_kit::test]
fn a_press_after_the_monitor_went_opens_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.answer_on_alert(Ok(None));
    let state = opened.state.clone();
    with_window(cx, window, |window, cx| {
        let at = window.find(monitor_on_alert_id("m1")).bounds().center();
        state.update(cx, |state, cx| {
            let removed = MonitorsAction::MonitorRemoved("m1".into());
            state.dispatch(Action::feature(removed), cx)
        });
        click_at(window, at, cx);
    });
    frame(cx, window);
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert!(opened
        .fake
        .sent()
        .iter()
        .all(|command| !matches!(command, OpCommand::OnAlert(_))));
}

#[gpui_kit::test]
fn a_press_after_the_link_dropped_opens_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let state = opened.state.clone();
    with_window(cx, window, |window, cx| {
        let at = window.find(monitor_on_alert_id("m1")).bounds().center();
        state.update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
        });
        click_at(window, at, cx);
    });
    frame(cx, window);
    assert!(
        !drawn(cx, window, ON_ALERT_SHEET_ID),
        "a press drawn before the drop opened the sheet"
    );
}

#[gpui_kit::test]
fn a_change_of_the_agent_defaults_reads_the_follow_ups_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let reads = follow_up_reads(&opened.fake);
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(defaults_with(AgentProgram::ClaudeCode)),
    );
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(
        follow_up_reads(&opened.fake),
        reads,
        "the first load of the defaults read the follow-ups"
    );
    answer_reread(&opened.fake);
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(container_defaults()),
    );
    assert!(
        current(cx, &opened),
        "the operations were marked not current"
    );
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(follow_up_reads(&opened.fake), reads + 1);
    assert!(current(cx, &opened));
    // The same defaults again read nothing.
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(container_defaults()),
    );
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(follow_up_reads(&opened.fake), reads + 1);
}

/// The reads of what a monitor runs that were sent.
fn on_alert_reads(fake: &FakeOperations) -> usize {
    fake.sent()
        .iter()
        .filter(|command| matches!(command, OpCommand::OnAlert(_)))
        .count()
}

#[gpui_kit::test]
fn try_again_is_not_offered_while_the_link_is_down(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.answer_on_alert(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    click(cx, window, monitor_on_alert_id("m1"));
    assert!(drawn(cx, window, ON_ALERT_TRY_AGAIN_ID));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(
        !drawn(cx, window, ON_ALERT_TRY_AGAIN_ID),
        "Try again is offered while the link is down"
    );
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert_eq!(on_alert_reads(&opened.fake), 1);
    // Connected again, `Try again` is back and reads.
    reconnect(cx, &opened);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some("What this monitor runs could not be read: internal error")
    );
    opened.fake.answer_on_alert(Ok(None));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert_eq!(on_alert_reads(&opened.fake), 2);
    assert!(!drawn(cx, window, ON_ALERT_SAID_ID));
}

#[gpui_kit::test]
fn a_drop_during_a_save_says_to_look_and_lets_the_sheet_close(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    opened.fake.hold_answers();
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(!enabled(cx, window, ON_ALERT_CANCEL_ID), "Cancel is on");
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(ON_ALERT_SILENT_TEXT)
    );
    assert!(
        enabled(cx, window, ON_ALERT_CANCEL_ID),
        "the save's wait outlived the drop"
    );
    assert!(
        !enabled(cx, window, ON_ALERT_SAVE_ID),
        "Save is on while the link is down"
    );
    // Connected again, the read is unread too: `Try again` reads what the
    // save did, and what was said of it goes.
    opened.fake.release();
    reconnect(cx, &opened);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(ON_ALERT_SILENT_TEXT)
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "Save is on unread");
    assert!(
        drawn(cx, window, ON_ALERT_TRY_AGAIN_ID),
        "no Try again beside the silence"
    );
    // The read speaks for itself from its start: loading, then its refusal.
    opened.fake.hold_answers();
    opened.fake.answer_on_alert(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(LOADING_TEXT),
        "the silence is said over the read that is out"
    );
    opened.fake.release();
    frame(cx, window);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID),
        Some(unread_text("internal error")),
        "the silence is said over the read's refusal"
    );
    opened
        .fake
        .answer_on_alert(Ok(Some(follow_up("m1", "triage"))));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert!(
        !drawn(cx, window, ON_ALERT_SAID_ID),
        "the silence is still said"
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "nothing changed");
    click(cx, window, ON_ALERT_CANCEL_ID);
    assert!(!drawn(cx, window, ON_ALERT_SHEET_ID));
    assert_eq!(writes(&opened.fake).len(), 1, "one save");
}

/// What the sheet says of a read that got no answer.
fn unanswered() -> String {
    unread_text(DAEMON_SILENT_TEXT)
}

#[gpui_kit::test]
fn a_read_taken_before_a_drop_is_read_again_before_anything_is_saved(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", Some(follow_up("m1", "triage")));
    choose(cx, window, ON_ALERT_RUN_CAP_ID, RUN_CAP_TEN);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    drop_link(cx, &opened);
    reconnect(cx, &opened);
    assert!(
        !enabled(cx, window, ON_ALERT_SAVE_ID),
        "Save is on with a read taken before the drop"
    );
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    assert_eq!(text(cx, window, ON_ALERT_SAID_ID), Some(unanswered()));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(writes(&opened.fake).is_empty(), "a save was sent unread");
    // Read again, what the monitor runs now is chosen, and a change may be saved.
    let mut now = follow_up("m1", "triage");
    now.on_alert.run_cap = CapSetting::NoLimit;
    opened.fake.answer_on_alert(Ok(Some(now)));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert_eq!(
        text(cx, window, ON_ALERT_RUN_CAP_ID).as_deref(),
        Some("No limit")
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "nothing changed");
    choose(cx, window, ON_ALERT_RUN_CAP_ID, RUN_CAP_TEN);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    assert!(writes(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn a_drop_while_the_read_is_out_offers_try_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.hold_answers();
    click(cx, window, monitor_on_alert_id("m1"));
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    drop_link(cx, &opened);
    reconnect(cx, &opened);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID),
        Some(unanswered()),
        "the read that the drop ended is still out"
    );
    assert!(drawn(cx, window, ON_ALERT_TRY_AGAIN_ID));
    opened.fake.release();
    frame(cx, window);
    opened.fake.answer_on_alert(Ok(None));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert!(!drawn(cx, window, ON_ALERT_SAID_ID));
}

#[gpui_kit::test]
fn a_read_whose_answer_came_as_the_link_dropped_stays_unread(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.hold_answers();
    opened
        .fake
        .answer_on_alert(Ok(Some(follow_up("m1", "triage"))));
    click(cx, window, monitor_on_alert_id("m1"));
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    // The read's answer is on its way when the drop is handled: no frame
    // runs between the two.
    opened.fake.release();
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    reconnect(cx, &opened);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID),
        Some(unanswered()),
        "a read taken before the drop landed as answered"
    );
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAVE_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    assert!(drawn(cx, window, ON_ALERT_TRY_AGAIN_ID));
}

#[gpui_kit::test]
fn a_read_after_a_drop_says_no_earlier_refusal(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    opened
        .fake
        .answer_set_on_alert(Err(FakeOperations::api_error(
            400,
            "invalid_on_alert",
            "an each monitor runs an operation on one record",
        )));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some("an each monitor runs an operation on one record")
    );
    drop_link(cx, &opened);
    reconnect(cx, &opened);
    assert_eq!(text(cx, window, ON_ALERT_SAID_ID), Some(unanswered()));
    // Read again: what it read is all the sheet says.
    opened.fake.answer_on_alert(Ok(None));
    click(cx, window, ON_ALERT_TRY_AGAIN_ID);
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID),
        None,
        "the refusal of a save before the drop is still said"
    );
    assert!(!enabled(cx, window, ON_ALERT_SAVE_ID), "nothing changed");
}

/// Where `id` is drawn, while it is.
fn drawn_at(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).map(|found| found.bounds())
    })
}

/// Whether `inner` lies within `outer`.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

#[gpui_kit::test]
fn a_monitor_s_buttons_fit_its_row_in_the_narrowest_window(cx: &mut TestAppContext) {
    let width = f32::from(MIN_WINDOW_SIZE.width);
    let opened = open_sized(cx, Vec::new(), both_monitors(), (width, 1600.));
    let window = opened.window;
    // The right dock closed (the rail's Settings, shown) and the left pane
    // as wide as the window lets it be: the bottom pane, under the center at
    // its minimum, at its narrowest.
    click(cx, window, RailEntry::Settings.element_id());
    opened.state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Expanded, cx);
        state.set_left_expanded_width(MAX_LEFT_PANE_WIDTH, cx);
    });
    frame(cx, window);
    let row = drawn_at(cx, window, monitor_row_id("m1"))
        .unwrap_or_else(|| panic!("the monitor's row is not drawn"));
    assert!(
        row.size.width <= MIN_CENTER_WIDTH,
        "the row is {:?} wide",
        row.size.width
    );
    let ids = [
        monitor_mute_id("m1"),
        monitor_enable_id("m1"),
        monitor_on_alert_id("m1"),
        monitor_edit_id("m1"),
        monitor_delete_id("m1"),
    ];
    let buttons: Vec<(ElementId, Bounds<Pixels>)> = ids
        .into_iter()
        .map(|id| {
            let at =
                drawn_at(cx, window, id.clone()).unwrap_or_else(|| panic!("{id:?} is not drawn"));
            (id, at)
        })
        .collect();
    for (n, (id, at)) in buttons.iter().enumerate() {
        assert!(inside(*at, row), "{id:?} at {at:?} is past the row {row:?}");
        for (other, there) in &buttons[n + 1..] {
            assert!(!at.intersects(there), "{id:?} overlaps {other:?}");
        }
    }
    opened.fake.answer_on_alert(Ok(None));
    click(cx, window, monitor_on_alert_id("m1"));
    assert!(drawn(cx, window, ON_ALERT_SHEET_ID));
}

#[gpui_kit::test]
fn a_count_monitor_is_offered_nothing_while_the_plugins_are_unknown(cx: &mut TestAppContext) {
    let mut held = both_monitors();
    held.push(issue_monitor("c1", "Open issues", MonitorKind::Count));
    // The count runs `sum`, and its read says so.
    let runs = follow_up("c1", "sum");
    let opened = open_sized(cx, vec![runs.clone()], held, WINDOW);
    let window = opened.window;
    dispatch(cx, &opened, Action::feature(PluginsAction::Unknown));
    open_sheet(cx, &opened, "c1", Some(runs));
    for control in [ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAVE_ID] {
        assert!(!enabled(cx, window, control), "{control} is on");
    }
    assert_eq!(
        text(cx, window, ON_ALERT_SAID_ID).as_deref(),
        Some(PLUGINS_UNREAD_TEXT)
    );
    click(cx, window, ON_ALERT_OPERATION_ID);
    assert!(
        !drawn(cx, window, on_alert_choice_id(ON_ALERT_OPERATION_ID, 0)),
        "an operation is offered"
    );
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(writes(&opened.fake).is_empty());
    // The row says what the daemon holds, and only that: it reads the
    // follow-ups and the operations, never the plugins.
    let row: Vec<Option<String>> = (0..3)
        .map(|n| text(cx, window, monitor_follow_up_line_id("c1", n)))
        .collect();
    assert_eq!(
        row,
        [
            Some("When it alerts: Triage sum".to_owned()),
            Some("Run cap: Default (5). Automatic runs in the last 24 hours: 0.".to_owned()),
            None,
        ],
        "the row does not say what the count runs"
    );
    // The plugins read, the count's own operations are offered.
    dispatch(cx, &opened, github_loaded());
    assert!(!drawn(cx, window, ON_ALERT_SAID_ID));
    assert_eq!(
        entries(cx, window, ON_ALERT_OPERATION_ID),
        ["None", "Triage sum"]
    );
}

#[gpui_kit::test]
fn enter_on_a_focused_save_sends_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    open_sheet(cx, &opened, "m1", None);
    choose(cx, window, ON_ALERT_OPERATION_ID, 1);
    assert!(enabled(cx, window, ON_ALERT_SAVE_ID));
    assert!(tab_to(cx, window, ON_ALERT_SAVE_ID), "Save takes no focus");
    press(cx, window, "enter");
    assert!(writes(&opened.fake).is_empty(), "Enter saved");
    assert!(
        drawn(cx, window, ON_ALERT_SHEET_ID),
        "Enter closed the sheet"
    );
    // Space on it saves.
    opened
        .fake
        .answer_set_on_alert(Ok(follow_up("m1", "triage")));
    assert!(focused(cx, window, ON_ALERT_SAVE_ID));
    press(cx, window, "space");
    assert_eq!(writes(&opened.fake).len(), 1);
}
