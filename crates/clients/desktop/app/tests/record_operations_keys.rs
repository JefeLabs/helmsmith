//! The Record panel's prompt-based operations and the keyboard: the buttons
//! of the record shown take it in their order (three buttons, then the
//! `More operations` menu), it comes back to the button pressed when the
//! call sheet closes, and the same holds for the next record shown.
//!
//! Every shell here is offline and connected: its tool and operation
//! commands are fakes, and its daemon lists GitHub.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::operations::{caps, operation, preview, FakeOperations, OpCommand};
use common::tools::{github_status, item, page, FakeTools};
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::plugins_elements::tool_button_id;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::call_sheet::CALL_SHEET_ID;
use helmsmith_desktop_app::app::views::operation_buttons::{
    more_operations_id, operation_button_id, Place,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::plugin::ResourceItem;
use helmsmith_protocol::prompt_operation::{CallTarget, OperationScope, PromptOperation};
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(5);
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

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
}

struct Opened {
    window: WindowHandle<Root>,
    fake: FakeOperations,
}

/// An issue of `octo-org/widgets`, id `i-<n>`.
fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("i-{n}"),
        title,
        json!({"reference": format!("#{n}"), "status": "open"}),
    )
}

/// `n` operations on a record, `row-1` to `row-<n>`.
fn row_operations(n: usize) -> Vec<PromptOperation> {
    (1..=n)
        .map(|k| operation(&format!("row-{k}"), OperationScope::Row))
        .collect()
}

/// A connected offline shell whose operation commands answered the
/// connect's reads with `operations` and whose daemon lists GitHub, with
/// GitHub's issues tool in the bottom pane on two issues.
fn shown(cx: &mut TestAppContext, operations: Vec<PromptOperation>) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let fake = FakeOperations::default();
    fake.answer_operations(Ok(operations));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1000.));
    let state: Entity<ShellState> = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let plugin = github_status();
    let listed = plugin.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::feature(PluginsAction::Loaded {
                plugins: vec![plugin],
                tools: listed,
            }),
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id(TOOL));
    tools.answer_items(Ok(page(vec![issue(1, "One"), issue(2, "Two")], None)));
    frame(cx, window);
    with_window(cx, window, |window, _| window.activate_window());
    Opened { window, fake }
}

/// The record panel's buttons in their order: three, then the menu.
fn buttons() -> Vec<ElementId> {
    let mut buttons: Vec<ElementId> = (1..=3)
        .map(|k| operation_button_id(Place::Record, &format!("row-{k}")))
        .collect();
    buttons.push(more_operations_id(Place::Record));
    buttons
}

/// Presses `button`, which opens the call sheet, then Escape: the sheet
/// closes and the keyboard is back on `button`.
fn keyboard_comes_back(cx: &mut TestAppContext, opened: &Opened, button: ElementId) {
    let window = opened.window;
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, window, button.clone());
    assert!(drawn(cx, window, CALL_SHEET_ID));
    press(cx, window, "escape");
    assert!(!drawn(cx, window, CALL_SHEET_ID));
    assert!(focused(cx, window, button), "the keyboard is not back");
}

/// The ids of the records each preview sent was made on, in order.
fn previewed_records(fake: &FakeOperations) -> Vec<Vec<String>> {
    fake.sent()
        .into_iter()
        .filter_map(|command| match command {
            OpCommand::Preview {
                target: CallTarget::Records { ids, .. },
                ..
            } => Some(ids),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn a_record_s_operation_buttons_take_the_keyboard_in_their_order(cx: &mut TestAppContext) {
    let opened = shown(cx, row_operations(4));
    let window = opened.window;
    click(cx, window, "table-cell-0:1");
    let parts = buttons();
    keyboard_comes_back(cx, &opened, parts[0].clone());
    for next in &parts[1..] {
        press(cx, window, "tab");
        assert!(focused(cx, window, next.clone()), "not on {next:?}");
    }
}

#[gpui_kit::test]
fn the_next_record_s_buttons_act_on_it_and_take_the_keyboard_back(cx: &mut TestAppContext) {
    let opened = shown(cx, row_operations(4));
    let window = opened.window;
    click(cx, window, "table-cell-0:1");
    keyboard_comes_back(cx, &opened, buttons()[1].clone());
    click(cx, window, "table-cell-1:1");
    keyboard_comes_back(cx, &opened, buttons()[1].clone());
    assert_eq!(
        previewed_records(&opened.fake),
        [vec!["i-1".to_owned()], vec!["i-2".to_owned()]]
    );
}
