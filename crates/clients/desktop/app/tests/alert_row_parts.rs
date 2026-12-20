//! Where the Alerts entry's rows draw what prompt-based operations add to
//! them, read from the frame: an open alert's line of what its newest call
//! did sits under its facts and over its mute line and its buttons; its
//! operation buttons follow its Mute in one row that wraps button by button;
//! an alert with nothing to press draws no row of buttons at all. A
//! monitor's lines of what it runs when it alerts sit under its notes and
//! over its buttons, and `When it alerts…` sits between `Turn off` and
//! `Edit…`.
//!
//! Every shell here is offline and connected: its operation and monitor
//! commands are fakes, and its daemon lists GitHub.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{alert_id, event, FakeMonitors};
use common::operations::{
    automatic, call, caps, follow_up, issue_alert, issue_monitor, operation, FakeOperations,
};
use common::tools::github_status;
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext, WindowHandle,
};
use helmsmith_desktop_app::app::layout_store::BottomPaneLayout;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell_state::{ShellServices, ShellState};
use helmsmith_desktop_app::app::views::alerts::{
    alert_mute_id, alert_mute_line_id, alert_operation_line_id, alert_row_id, monitor_delete_id,
    monitor_edit_id, monitor_enable_id, monitor_follow_up_line_id, monitor_mute_id,
    monitor_on_alert_id,
};
use helmsmith_desktop_app::app::views::operation_buttons::{
    more_operations_id, operation_button_id, Place,
};
use helmsmith_desktop_app::app::views::rail::RAIL_ALERTS_ID;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::monitor::{Alert, Monitor, MonitorKind};
use helmsmith_protocol::prompt_operation::{
    CallState, MonitorFollowUp, OperationScope, PromptOperation,
};

const TIMEOUT: Duration = Duration::from_secs(5);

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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

fn bounds_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    let bounds = with_window(cx, window, |window, _| {
        window.try_find(id).map(|found| found.bounds())
    });
    bounds.unwrap_or_else(|| panic!("a part the test reads is not drawn"))
}

/// Whether `first` reads before `then`: on a line above it, or on the same
/// line (the two overlap in height) and to its left.
fn reads_before(first: Bounds<Pixels>, then: Bounds<Pixels>) -> bool {
    then.top() >= first.bottom() || (same_line(first, then) && then.left() >= first.right())
}

/// Whether `a` and `b` overlap in height: they are on one line of a row.
fn same_line(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    b.top() < a.bottom() && b.bottom() > a.top()
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    services: ShellServices,
}

/// What a shell is opened with: its operation commands' answers, the
/// monitors and open alerts its monitor commands answer, and the window's
/// width.
struct Given {
    operations: Result<Vec<PromptOperation>, LinkError>,
    follow_ups: Vec<MonitorFollowUp>,
    monitors: Vec<Monitor>,
    alerts: Vec<Alert>,
    width: f32,
}

impl Given {
    /// Monitor `m1` (a person's, on, over GitHub's issues) with its alert 1
    /// on issue 42, the operations `operations` known and no follow-up, in a
    /// wide window.
    fn new(operations: Vec<PromptOperation>) -> Self {
        Self {
            operations: Ok(operations),
            follow_ups: Vec::new(),
            monitors: vec![issue_monitor("m1", "Stale issues", MonitorKind::Each)],
            alerts: vec![issue_alert(1, "m1", "42")],
            width: 1200.,
        }
    }
}

/// A connected offline shell opened as `given` says, its daemon listing
/// GitHub, with the Alerts entry open in a bottom pane 700 px high.
fn open(cx: &mut TestAppContext, given: Given) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = FakeOperations::default();
    fake.answer_operations(given.operations);
    fake.answer_follow_ups(Ok(given.follow_ups));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let monitors = Rc::new(FakeMonitors::default());
    monitors.answer_monitors(Ok(given.monitors));
    monitors.answer_open_alerts(Ok(given.alerts));
    let mut options = helmsmith_desktop_app::ShellOptions {
        operation_commands: Some(Rc::new(fake)),
        monitor_commands: Some(monitors),
        command_timeout: Some(TIMEOUT),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (given.width, 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    frame(cx, window);
    let opened = Opened {
        window,
        state,
        services,
    };
    let plugin = github_status();
    let tools = plugin.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::feature(PluginsAction::Loaded {
            plugins: vec![plugin],
            tools,
        }),
    );
    let chrome = opened.services.chrome.clone();
    chrome.update(cx, |chrome, cx| {
        chrome.set_bottom_layout(
            BottomPaneLayout {
                open: false,
                height: px(700.),
            },
            cx,
        )
    });
    frame(cx, opened.window);
    click(cx, opened.window, RAIL_ALERTS_ID);
    opened
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// `n` operations on a record, `row-1` to `row-<n>`.
fn row_operations(n: usize) -> Vec<PromptOperation> {
    (1..=n)
        .map(|k| operation(&format!("row-{k}"), OperationScope::Row))
        .collect()
}

#[gpui_kit::test]
fn a_monitor_s_buttons_read_mute_turn_off_when_it_alerts_edit_then_delete(cx: &mut TestAppContext) {
    let opened = open(cx, Given::new(row_operations(1)));
    let window = opened.window;
    let parts = [
        monitor_mute_id("m1"),
        monitor_enable_id("m1"),
        monitor_on_alert_id("m1"),
        monitor_edit_id("m1"),
        monitor_delete_id("m1"),
    ];
    let bounds: Vec<_> = parts
        .into_iter()
        .map(|id| bounds_of(cx, window, id))
        .collect();
    assert!(
        bounds.windows(2).all(|pair| reads_before(pair[0], pair[1])),
        "out of order: {bounds:?}"
    );
}

#[gpui_kit::test]
fn a_monitor_s_follow_up_lines_sit_under_its_notes_and_over_its_buttons(cx: &mut TestAppContext) {
    let mut given = Given::new(row_operations(1));
    given.monitors[0].notes = vec!["The daemon's note".into()];
    given.follow_ups = vec![follow_up("m1", "row-1")];
    let opened = open(cx, given);
    let window = opened.window;
    let note = bounds_of(
        cx,
        window,
        ElementId::Name("alerts-monitor-m1-note-0".into()),
    );
    let first = bounds_of(cx, window, monitor_follow_up_line_id("m1", 0));
    let second = bounds_of(cx, window, monitor_follow_up_line_id("m1", 1));
    let mute = bounds_of(cx, window, monitor_mute_id("m1"));
    assert!(note.bottom() <= first.top(), "{note:?} then {first:?}");
    assert!(first.bottom() <= second.top(), "{first:?} then {second:?}");
    assert!(second.bottom() <= mute.top(), "{second:?} then {mute:?}");
}

#[gpui_kit::test]
fn an_alert_s_operation_line_sits_over_its_mute_line_and_its_buttons(cx: &mut TestAppContext) {
    let mut given = Given::new(row_operations(1));
    given.alerts[0].muted = true;
    let opened = open(cx, given);
    let window = opened.window;
    let started = call(1, CallState::Started, automatic(1));
    dispatch(
        cx,
        &opened,
        event(1, EventKind::OperationCallUpdated(started)),
    );
    let id = alert_id(1);
    let line = bounds_of(cx, window, alert_operation_line_id(id));
    let muted = bounds_of(cx, window, alert_mute_line_id(id));
    let unmute = bounds_of(cx, window, alert_mute_id(id));
    let operation = bounds_of(cx, window, operation_button_id(Place::Alert(id), "row-1"));
    assert!(line.bottom() <= muted.top(), "{line:?} then {muted:?}");
    assert!(muted.bottom() <= unmute.top(), "{muted:?} then {unmute:?}");
    assert!(
        same_line(unmute, operation) && reads_before(unmute, operation),
        "{unmute:?} then {operation:?}"
    );
}

#[gpui_kit::test]
fn an_alert_s_operation_buttons_wrap_one_by_one_after_its_mute(cx: &mut TestAppContext) {
    let mut given = Given::new(row_operations(4));
    given.width = 520.;
    let opened = open(cx, given);
    let window = opened.window;
    let id = alert_id(1);
    let mute = bounds_of(cx, window, alert_mute_id(id));
    let first = bounds_of(cx, window, operation_button_id(Place::Alert(id), "row-1"));
    let menu = bounds_of(cx, window, more_operations_id(Place::Alert(id)));
    // The row is too narrow for all five: the first operation still shares
    // Mute's line, and the menu goes to a line of its own below.
    assert!(
        same_line(mute, first) && reads_before(mute, first),
        "{mute:?} then {first:?}"
    );
    assert!(menu.top() >= mute.bottom(), "{mute:?} then {menu:?}");
}

#[gpui_kit::test]
fn an_alert_with_nothing_to_press_draws_no_row_of_buttons(cx: &mut TestAppContext) {
    // Its monitor is muted (so it has no Mute of its own) and the operations
    // are not known (so none is offered).
    let mut given = Given::new(Vec::new());
    given.operations = Err(FakeOperations::api_error(500, "internal", "internal error"));
    given.monitors[0].muted = true;
    let opened = open(cx, given);
    let window = opened.window;
    let id = alert_id(1);
    assert!(!drawn(cx, window, alert_mute_id(id)));
    let row = bounds_of(cx, window, alert_row_id(id));
    let muted = bounds_of(cx, window, alert_mute_line_id(id));
    // The row ends with its mute line, its padding (8 px) and its border
    // (1 px): no empty row of buttons, and no gap before one.
    assert_eq!(
        row.bottom() - muted.bottom(),
        px(9.),
        "{row:?} and {muted:?}"
    );
}
