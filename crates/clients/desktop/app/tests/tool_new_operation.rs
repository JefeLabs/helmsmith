//! A tool view's `New prompt-based operation…`, read from the frame: it is
//! the last of the toolbar's buttons, a sibling of the plugin's actions, the
//! view's operations and `Save this filter as a monitor…` in one row that
//! wraps button by button; it alone is enough for the toolbar to be drawn,
//! and without operation commands it is not offered. A press opens the
//! editor of a new operation over the view's resource and sends nothing.
//!
//! Every shell here is offline and connected: its tool, operation and
//! monitor commands are fakes, and its daemon lists GitHub.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::FakeMonitors;
use common::operations::{caps, FakeOperations};
use common::tools::{github_status, github_with_actions, item, page, FakeTools};
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, AppContext as _, Bounds, ElementId, Pixels, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::plugins_elements::tool_button_id;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::views::operation_buttons::{operation_button_id, Place};
use helmsmith_desktop_app::app::views::operation_sheet::{
    OPERATION_SHEET_ID, OPERATION_SHEET_TITLE_ID, OP_APPLIES_TO_ID,
};
use helmsmith_desktop_app::app::views::tool_view::{
    tool_action_id, NEW_OPERATION_ID, SAVE_AS_MONITOR_ID, TOOL_ACTIONS_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::plugin::PluginStatus;
use helmsmith_protocol::prompt_operation::{OperationScope, PromptOperation};
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(5);
/// The gap between two buttons of the toolbar (`gap_2`).
const GAP: f32 = 8.;
/// The toolbar's padding on each side (`px_3`).
const PADDING: f32 = 12.;

const TOOL: &str = "github:issues";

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

/// Whether `a` and `b` overlap in height: they are on one line of a row.
fn same_line(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    b.top() < a.bottom() && b.bottom() > a.top()
}

/// What the shell has besides its tool commands.
struct Commands {
    /// The operations its operation commands list; `None` for a shell
    /// without operation commands.
    operations: Option<Vec<PromptOperation>>,
    /// Whether it has monitor commands (which hold nothing).
    monitors: bool,
}

struct Opened {
    window: WindowHandle<Root>,
    fake: FakeOperations,
}

/// A connected offline shell in a window `width` wide, with `commands`, its
/// daemon listing `plugin`, and GitHub's issues tool shown on three issues.
fn shown(cx: &mut TestAppContext, commands: Commands, plugin: PluginStatus, width: f32) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let fake = FakeOperations::default();
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        command_timeout: Some(TIMEOUT),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    if let Some(operations) = commands.operations {
        fake.answer_operations(Ok(operations));
        options.operation_commands = Some(Rc::new(fake.clone()));
    }
    if commands.monitors {
        let monitors = Rc::new(FakeMonitors::default());
        monitors.answer_monitors(Ok(Vec::new()));
        monitors.answer_open_alerts(Ok(Vec::new()));
        options.monitor_commands = Some(monitors);
    }
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (width, 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let tools_of = plugin.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::feature(PluginsAction::Loaded {
                plugins: vec![plugin],
                tools: tools_of,
            }),
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id(TOOL));
    let issues = (1..=3)
        .map(|n| {
            item(
                &format!("i-{n}"),
                &format!("Issue {n}"),
                json!({"reference": format!("#{n}"), "status": "open"}),
            )
        })
        .collect();
    tools.answer_items(Ok(page(issues, None)));
    frame(cx, window);
    with_window(cx, window, |window, _| window.activate_window());
    Opened { window, fake }
}

/// A `dataset` operation of the shell's own.
fn dataset_operation() -> PromptOperation {
    common::operations::operation("own-dataset", OperationScope::Dataset)
}

#[gpui_kit::test]
fn new_operation_ends_the_toolbar_s_one_wrapping_row(cx: &mut TestAppContext) {
    for width in [1200., 900., 700., 560.] {
        let opened = shown(
            cx,
            Commands {
                operations: Some(vec![dataset_operation()]),
                monitors: true,
            },
            github_with_actions(),
            width,
        );
        let window = opened.window;
        let row = bounds_of(cx, window, TOOL_ACTIONS_ID);
        let right = row.right() - px(PADDING);
        let order: [ElementId; 5] = [
            tool_action_id("refresh"),
            tool_action_id("check"),
            operation_button_id(Place::Toolbar, "own-dataset"),
            SAVE_AS_MONITOR_ID.into(),
            NEW_OPERATION_ID.into(),
        ];
        let parts: Vec<_> = order
            .into_iter()
            .map(|id| bounds_of(cx, window, id))
            .collect();
        assert!(
            (parts[0].left() - (row.left() + px(PADDING))).abs() < px(0.5),
            "at {width}: the first action does not start the row: {row:?} {parts:?}"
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
        let new_operation = parts[4];
        assert!(
            new_operation.bottom() <= row.bottom() && new_operation.right() <= right + px(0.5),
            "at {width}: New prompt-based operation… is outside the toolbar: {row:?} {parts:?}"
        );
    }
}

#[gpui_kit::test]
fn new_operation_alone_is_a_toolbar(cx: &mut TestAppContext) {
    // No action, no operation and no monitor commands.
    let opened = shown(
        cx,
        Commands {
            operations: Some(Vec::new()),
            monitors: false,
        },
        github_status(),
        1200.,
    );
    let window = opened.window;
    assert!(!drawn(cx, window, SAVE_AS_MONITOR_ID));
    let row = bounds_of(cx, window, TOOL_ACTIONS_ID);
    let button = bounds_of(cx, window, NEW_OPERATION_ID);
    assert!(
        (button.left() - (row.left() + px(PADDING))).abs() < px(0.5),
        "New prompt-based operation… does not start the toolbar: {row:?} {button:?}"
    );
    assert!(button.top() >= row.top() && button.bottom() <= row.bottom());
}

#[gpui_kit::test]
fn without_operation_commands_there_is_no_new_operation(cx: &mut TestAppContext) {
    let opened = shown(
        cx,
        Commands {
            operations: None,
            monitors: false,
        },
        github_status(),
        1200.,
    );
    let window = opened.window;
    assert!(!drawn(cx, window, NEW_OPERATION_ID));
    assert!(
        !drawn(cx, window, TOOL_ACTIONS_ID),
        "a toolbar with nothing in it"
    );
    // Control: the plugin's actions alone are a toolbar, still without it.
    let opened = shown(
        cx,
        Commands {
            operations: None,
            monitors: false,
        },
        github_with_actions(),
        1200.,
    );
    let window = opened.window;
    assert!(drawn(cx, window, TOOL_ACTIONS_ID));
    assert!(drawn(cx, window, tool_action_id("check")));
    assert!(!drawn(cx, window, NEW_OPERATION_ID));
}

#[gpui_kit::test]
fn a_press_opens_the_editor_over_the_view_s_resource_and_sends_nothing(cx: &mut TestAppContext) {
    let opened = shown(
        cx,
        Commands {
            operations: Some(vec![dataset_operation()]),
            monitors: true,
        },
        github_with_actions(),
        1200.,
    );
    let window = opened.window;
    let sent = opened.fake.sent().len();
    assert_eq!(
        text(cx, window, NEW_OPERATION_ID).as_deref(),
        Some("New prompt-based operation…")
    );
    click(cx, window, NEW_OPERATION_ID);
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
    assert_eq!(
        text(cx, window, OPERATION_SHEET_TITLE_ID).as_deref(),
        Some("New prompt-based operation")
    );
    assert_eq!(
        text(cx, window, OP_APPLIES_TO_ID).as_deref(),
        Some("Issues in GitHub")
    );
    assert_eq!(opened.fake.sent().len(), sent, "the press sent a command");
    press(cx, window, "escape");
    assert!(!drawn(cx, window, OPERATION_SHEET_ID));
    assert!(
        drawn(cx, window, NEW_OPERATION_ID),
        "the button is gone after the editor closed"
    );
    assert_eq!(opened.fake.sent().len(), sent, "closing sent a command");
}
