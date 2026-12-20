//! An open alert's row of buttons, read from the frame: its Mute and each of
//! its operation buttons are siblings of one row that wraps, so at every
//! width each button follows the one before it on its line, a gap apart, and
//! starts a new line only when it would not fit at the end of the last. The
//! operation buttons take the keyboard in their order, and a press opens the
//! call sheet on the alert, the keyboard coming back to the button.
//!
//! Every shell here is offline and connected: its operation and monitor
//! commands are fakes, and its daemon lists GitHub.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{alert_id, FakeMonitors};
use common::operations::{
    caps, issue_alert, issue_monitor, operation, preview, FakeOperations, OpCommand,
};
use common::tools::github_status;
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext, WindowHandle,
};
use helmsmith_desktop_app::app::layout_store::BottomPaneLayout;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell_state::{ShellServices, ShellState};
use helmsmith_desktop_app::app::views::alerts::{alert_mute_id, alert_row_id};
use helmsmith_desktop_app::app::views::call_sheet::{CALL_ON_ID, CALL_SHEET_ID};
use helmsmith_desktop_app::app::views::operation_buttons::{
    more_operations_id, operation_button_id, Place,
};
use helmsmith_desktop_app::app::views::rail::RAIL_ALERTS_ID;
use helmsmith_protocol::monitor::MonitorKind;
use helmsmith_protocol::prompt_operation::{CallTarget, OperationScope, PromptOperation};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The gap between two buttons of a row (`gap_2`).
const GAP: f32 = 8.;
/// A row's padding on each side (`px_3`).
const PADDING: f32 = 12.;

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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    services: ShellServices,
    fake: FakeOperations,
}

/// A connected offline shell in a window `width` wide, its operation commands
/// answering with `operations`, its monitor `m1` (a person's, on, over
/// GitHub's issues) with its alert 1 on issue 42, its daemon listing GitHub,
/// and the Alerts entry open in a bottom pane 700 px high.
fn open(cx: &mut TestAppContext, operations: Vec<PromptOperation>, width: f32) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = FakeOperations::default();
    fake.answer_operations(Ok(operations));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let monitors = Rc::new(FakeMonitors::default());
    monitors.answer_monitors(Ok(vec![issue_monitor(
        "m1",
        "Stale issues",
        MonitorKind::Each,
    )]));
    monitors.answer_open_alerts(Ok(vec![issue_alert(1, "m1", "42")]));
    let mut options = helmsmith_desktop_app::ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        monitor_commands: Some(monitors),
        command_timeout: Some(TIMEOUT),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (width, 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    frame(cx, window);
    let opened = Opened {
        window,
        state,
        services,
        fake,
    };
    let plugin = github_status();
    let tools = plugin.tools.clone();
    opened.state.update(cx, |state, cx| {
        state.dispatch(
            Action::feature(PluginsAction::Loaded {
                plugins: vec![plugin],
                tools,
            }),
            cx,
        )
    });
    frame(cx, opened.window);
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

/// `n` operations on a record, `row-1` to `row-<n>`.
fn row_operations(n: usize) -> Vec<PromptOperation> {
    (1..=n)
        .map(|k| operation(&format!("row-{k}"), OperationScope::Row))
        .collect()
}

/// The alert's buttons in their order: Mute, the three operation buttons,
/// then `More operations`.
fn buttons() -> Vec<ElementId> {
    let id = alert_id(1);
    let mut buttons = vec![alert_mute_id(id)];
    buttons.extend((1..=3).map(|k| operation_button_id(Place::Alert(id), &format!("row-{k}"))));
    buttons.push(more_operations_id(Place::Alert(id)));
    buttons
}

/// Whether `a` and `b` overlap in height: they are on one line of a row.
fn same_line(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    b.top() < a.bottom() && b.bottom() > a.top()
}

#[gpui_kit::test]
fn an_alert_s_mute_and_operation_buttons_fill_one_wrapping_row(cx: &mut TestAppContext) {
    for width in [1200., 760., 640., 560., 520., 480., 440.] {
        let opened = open(cx, row_operations(4), width);
        let window = opened.window;
        let row = bounds_of(cx, window, alert_row_id(alert_id(1)));
        let right = row.right() - px(PADDING);
        let parts: Vec<_> = buttons()
            .into_iter()
            .map(|id| bounds_of(cx, window, id))
            .collect();
        assert!(
            (parts[0].left() - (row.left() + px(PADDING))).abs() < px(0.5),
            "at {width}: Mute does not start the row: {row:?} {parts:?}"
        );
        for pair in parts.windows(2) {
            let (last, next) = (pair[0], pair[1]);
            if same_line(last, next) {
                assert!(
                    (next.left() - (last.right() + px(GAP))).abs() < px(0.5),
                    "at {width}: not a gap after the last: {parts:?}"
                );
            } else {
                assert!(
                    next.top() >= last.bottom(),
                    "at {width}: a line above: {parts:?}"
                );
                assert!(
                    last.right() + px(GAP) + next.size.width > right,
                    "at {width}: wrapped though it fits after the last: {row:?} {parts:?}"
                );
                assert!(
                    (next.left() - (row.left() + px(PADDING))).abs() < px(0.5),
                    "at {width}: a new line does not start at the row's edge: {parts:?}"
                );
            }
        }
    }
}

#[gpui_kit::test]
fn an_alert_s_operation_buttons_take_the_keyboard_in_their_order(cx: &mut TestAppContext) {
    let opened = open(cx, row_operations(4), 1200.);
    let window = opened.window;
    let parts = buttons();
    // A press, then Escape: the keyboard is on the first operation button.
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, window, parts[1].clone());
    assert!(drawn(cx, window, CALL_SHEET_ID));
    press(cx, window, "escape");
    assert!(!drawn(cx, window, CALL_SHEET_ID));
    assert!(focused(cx, window, parts[1].clone()), "on row-1");
    for next in &parts[2..] {
        press(cx, window, "tab");
        assert!(focused(cx, window, next.clone()), "not on {next:?}");
    }
}

#[gpui_kit::test]
fn a_press_on_an_alert_s_operation_opens_its_call_on_the_alert(cx: &mut TestAppContext) {
    let opened = open(cx, row_operations(4), 1200.);
    let window = opened.window;
    let id = alert_id(1);
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, window, operation_button_id(Place::Alert(id), "row-2"));
    assert!(drawn(cx, window, CALL_SHEET_ID));
    let previewed: Vec<_> = opened
        .fake
        .sent()
        .into_iter()
        .filter_map(|command| match command {
            OpCommand::Preview { id, target, .. } => Some((id, target)),
            _ => None,
        })
        .collect();
    assert_eq!(
        previewed,
        [("row-2".to_owned(), CallTarget::Alert { alert_id: id })]
    );
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On this alert of Stale issues")
    );
}
