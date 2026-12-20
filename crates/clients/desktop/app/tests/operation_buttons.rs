//! Headless checks of the buttons of prompt-based operations: a table's
//! toolbar offers its view's `dataset` operations and `New prompt-based
//! operation…`, the selection bar the `selection` ones for the records
//! marked (the marks offered for a selection operation alone, at most 50),
//! the Record panel the `row` ones of the record shown, and an alert's row
//! the alert's own, even while its monitor is muted. Three buttons a place,
//! the rest in a menu. A press opens the call sheet with the target of what
//! is there at the press, or nothing when the marks or the operations
//! changed since the button was drawn; a call on a selection clears its
//! marks, but not marks changed while its Start waited; the keyboard comes
//! back to the button. No button is offered while the operations are not
//! known or the link is down.
//!
//! Every shell here is offline and connected: its tool, operation and
//! monitor commands are fakes, and its daemon lists GitHub.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{alert_id, FakeMonitors};
use common::operations::{
    call, caps, issue_alert, issue_monitor, operation, preview, FakeOperations, OpCommand,
};
use common::panes::tool_view as shown_tool_view;
use common::tools::{github_status, github_with_actions, item, page, FakeTools};
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, Bounds, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, WindowHandle,
};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::actions_vm::SELECTION_FULL_TEXT;
use helmsmith_desktop_app::app::layout_store::BottomPaneLayout;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::operations::{OperationsAction, OperationsRead};
use helmsmith_desktop_app::app::plugins_elements::tool_button_id;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{SelectedRecord, ShellServices, ShellState};
use helmsmith_desktop_app::app::views::action_start::ACTION_NOTICE_ID;
use helmsmith_desktop_app::app::views::alerts::alert_mute_id;
use helmsmith_desktop_app::app::views::call_sheet::{
    CALL_CANCEL_ID, CALL_ON_ID, CALL_SHEET_ID, CALL_START_ID,
};
use helmsmith_desktop_app::app::views::filter_bar::{filter_chip_id, filter_item_id};
use helmsmith_desktop_app::app::views::operation_buttons::{
    more_operation_entry_id, more_operations_id, operation_button_id, Place,
};
use helmsmith_desktop_app::app::views::operation_sheet::{
    OPERATION_SHEET_ID, OPERATION_SHEET_TITLE_ID, OP_APPLIES_TO_ID,
};
use helmsmith_desktop_app::app::views::rail::RAIL_ALERTS_ID;
use helmsmith_desktop_app::app::views::record_pane::{
    record_action_id, RECORD_OPERATIONS_ID, RECORD_PLUGIN_ACTIONS_ID,
};
use helmsmith_desktop_app::app::views::tool_table::{mark_id, MarkOutcome};
use helmsmith_desktop_app::app::views::tool_view::{
    selection_action_id, tool_action_id, ToolView, NEW_OPERATION_ID, SAVE_AS_MONITOR_ID,
    TOOL_ACTIONS_ID, TOOL_SELECTION_CLEAR_ID, TOOL_SELECTION_COUNT_ID, TOOL_SELECTION_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::monitor::{Alert, Monitor, MonitorKind};
use helmsmith_protocol::plugin::{PluginStatus, ResourceItem};
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, CallTarget, OperationCall, OperationScope, OperationTarget,
    PromptOperation,
};
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(5);

/// The daemon's sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";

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

/// Chooses the entry `id` of the open menu.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(id, cx)
    });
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

/// Whether the button `id` is disabled; `None` when it is not drawn.
fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<bool> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .map(|element| element.disabled() == Some(true))
    })
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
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

/// Whether `inner` lies within `outer`.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

/// A left click at `at` on the frame as last drawn: it draws no new frame
/// first, so a button whose marks or operations changed since the draw is
/// pressed as it was drawn.
fn press_at(window: &mut gpui_kit::Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    shell: Entity<Shell>,
    services: ShellServices,
    tools: Rc<FakeTools>,
    fake: FakeOperations,
}

/// What the monitor commands answer the connect's reads with: the monitors
/// and the open alerts; `None` for a shell without monitor commands.
type Watched = Option<(Vec<Monitor>, Vec<Alert>)>;

/// A connected offline shell: its operation commands answered the connect's
/// reads with `operations`, its monitor commands with `watched`; then its
/// daemon lists `plugin`.
fn open(
    cx: &mut TestAppContext,
    operations: Result<Vec<PromptOperation>, LinkError>,
    watched: Watched,
    plugin: PluginStatus,
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let fake = FakeOperations::default();
    fake.answer_operations(operations);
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
    if let Some((monitors, alerts)) = watched {
        let commands = Rc::new(FakeMonitors::default());
        commands.answer_monitors(Ok(monitors));
        commands.answer_open_alerts(Ok(alerts));
        options.monitor_commands = Some(commands);
    }
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    frame(cx, window);
    let opened = Opened {
        window,
        state,
        shell,
        services,
        tools,
        fake,
    };
    let tools = plugin.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::feature(PluginsAction::Loaded {
            plugins: vec![plugin],
            tools,
        }),
    );
    opened
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// An issue of `octo-org/widgets`, id `i-<n>`.
fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("i-{n}"),
        title,
        json!({"reference": format!("#{n}"), "status": "open"}),
    )
}

fn three_issues() -> Vec<ResourceItem> {
    vec![issue(1, "One"), issue(2, "Two"), issue(3, "Three")]
}

/// [`open`] with `operations` and monitor commands that hold nothing, then
/// GitHub's issues tool in the bottom pane on `items`.
fn shown_on(
    cx: &mut TestAppContext,
    operations: Result<Vec<PromptOperation>, LinkError>,
    plugin: PluginStatus,
    items: Vec<ResourceItem>,
) -> (Opened, Entity<ToolView>) {
    shown_with(cx, operations, Some(Default::default()), plugin, items)
}

/// [`open`], then GitHub's issues tool in the bottom pane on `items`.
fn shown_with(
    cx: &mut TestAppContext,
    operations: Result<Vec<PromptOperation>, LinkError>,
    watched: Watched,
    plugin: PluginStatus,
    items: Vec<ResourceItem>,
) -> (Opened, Entity<ToolView>) {
    let opened = open(cx, operations, watched, plugin);
    click(cx, opened.window, tool_button_id(TOOL));
    opened.tools.answer_items(Ok(page(items, None)));
    frame(cx, opened.window);
    with_window(cx, opened.window, |window, _| window.activate_window());
    let view = opened
        .shell
        .read_with(cx, |shell, cx| shown_tool_view(shell, TOOL, cx))
        .unwrap_or_else(|| panic!("the tool's view is not alive"));
    (opened, view)
}

/// [`shown_on`] three issues.
fn shown(
    cx: &mut TestAppContext,
    operations: Vec<PromptOperation>,
    plugin: PluginStatus,
) -> (Opened, Entity<ToolView>) {
    shown_on(cx, Ok(operations), plugin, three_issues())
}

/// The ids of the records marked, in the table's order.
fn marked(cx: &mut TestAppContext, view: &Entity<ToolView>) -> Vec<String> {
    view.read_with(cx, |view, cx| {
        view.table()
            .read(cx)
            .delegate()
            .marked()
            .into_iter()
            .map(|target| target.id)
            .collect()
    })
}

/// The targets of the previews sent, in order.
fn previews(fake: &FakeOperations) -> Vec<CallTarget> {
    fake.sent()
        .into_iter()
        .filter_map(|command| match command {
            OpCommand::Preview { target, .. } => Some(target),
            _ => None,
        })
        .collect()
}

/// The ids of the operations previewed, in order.
fn previewed(fake: &FakeOperations) -> Vec<String> {
    fake.sent()
        .into_iter()
        .filter_map(|command| match command {
            OpCommand::Preview { id, .. } => Some(id),
            _ => None,
        })
        .collect()
}

/// Read 50, numbered past the watch's own, with `operations`.
fn read_number(operations: Vec<PromptOperation>) -> OperationsRead {
    OperationsRead {
        number: 50,
        operations: Some(operations),
        follow_ups: Some(Vec::new()),
        caps: Some(caps(Some(2000), Some(5))),
        calls: None,
        failure: None,
    }
}

/// [`read_number`] as the action that loads it.
fn read_of(operations: Vec<PromptOperation>) -> Action {
    operations_read(read_number(operations))
}

/// `read` as the action that loads it.
fn operations_read(read: OperationsRead) -> Action {
    Action::feature(OperationsAction::Read(read))
}

fn own(id: &str, scope: OperationScope) -> PromptOperation {
    operation(id, scope)
}

fn three_scopes() -> Vec<PromptOperation> {
    vec![
        own("own-dataset", OperationScope::Dataset),
        own("own-row", OperationScope::Row),
        own("own-selection", OperationScope::Selection),
    ]
}

/// A call a person made of `id`, started.
fn started(id: &str) -> OperationCall {
    OperationCall {
        operation_id: id.into(),
        ..call(1, CallState::Started, CallStarter::Person)
    }
}

#[gpui_kit::test]
fn the_toolbar_offers_dataset_operations_then_new_operation(cx: &mut TestAppContext) {
    let (opened, _) = shown(
        cx,
        vec![
            own("own-dataset", OperationScope::Dataset),
            own("own-row", OperationScope::Row),
        ],
        github_with_actions(),
    );
    let window = opened.window;
    let operation = operation_button_id(Place::Toolbar, "own-dataset");
    assert_eq!(
        text(cx, window, operation.clone()).as_deref(),
        Some("Triage own-dataset…")
    );
    assert_eq!(
        text(cx, window, NEW_OPERATION_ID).as_deref(),
        Some("New prompt-based operation…")
    );
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Toolbar, "own-row")
    ));
    // In the toolbar, in order: the plugin's actions, the operation, then
    // the two that open a sheet of their own.
    let toolbar = bounds_of(cx, window, TOOL_ACTIONS_ID);
    let order: [ElementId; 5] = [
        tool_action_id("check"),
        tool_action_id("refresh"),
        operation,
        SAVE_AS_MONITOR_ID.into(),
        NEW_OPERATION_ID.into(),
    ];
    let places: Vec<Bounds<Pixels>> = order
        .into_iter()
        .map(|id| bounds_of(cx, window, id))
        .collect();
    assert!(places.iter().all(|place| inside(*place, toolbar)));
    let operation_at = (places[2].top(), places[2].left());
    for action in &places[..2] {
        assert!(
            (action.top(), action.left()) < operation_at,
            "an action after the operation"
        );
    }
    assert!(operation_at < (places[3].top(), places[3].left()));
    assert!((places[3].top(), places[3].left()) < (places[4].top(), places[4].left()));
}

#[gpui_kit::test]
fn four_operations_give_three_buttons_and_a_menu(cx: &mut TestAppContext) {
    let ids = ["d1", "d2", "d3", "d4"];
    let operations = ids
        .iter()
        .map(|id| own(id, OperationScope::Dataset))
        .collect();
    let (opened, _) = shown(cx, operations, github_status());
    let window = opened.window;
    for id in &ids[..3] {
        assert!(drawn(cx, window, operation_button_id(Place::Toolbar, id)));
    }
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Toolbar, "d4")
    ));
    let more = more_operations_id(Place::Toolbar);
    assert_eq!(
        text(cx, window, more.clone()).as_deref(),
        Some("More operations")
    );
    click(cx, window, more);
    assert_eq!(
        text(cx, window, more_operation_entry_id(Place::Toolbar, "d4")).as_deref(),
        Some("Triage d4…")
    );
    for id in &ids[..3] {
        assert!(!drawn(
            cx,
            window,
            more_operation_entry_id(Place::Toolbar, id)
        ));
    }
}

#[gpui_kit::test]
fn a_menu_entry_opens_the_call_sheet_and_the_keyboard_comes_back(cx: &mut TestAppContext) {
    let operations = ["d1", "d2", "d3", "d4"]
        .iter()
        .map(|id| own(id, OperationScope::Dataset))
        .collect();
    let (opened, _) = shown(cx, operations, github_status());
    let window = opened.window;
    let more = more_operations_id(Place::Toolbar);
    opened.fake.answer_preview(Ok(preview(3, 0, false)));
    click(cx, window, more.clone());
    choose(cx, window, more_operation_entry_id(Place::Toolbar, "d4"));
    assert!(drawn(cx, window, CALL_SHEET_ID));
    assert_eq!(
        previewed(&opened.fake),
        ["d4"],
        "another operation was previewed"
    );
    assert!(
        focused(cx, window, CALL_CANCEL_ID),
        "Cancel has the keyboard"
    );
    // A Start answered closes the sheet, which holds the keyboard.
    opened.fake.answer_start(Ok(started("d4")));
    click(cx, window, CALL_START_ID);
    assert!(
        !drawn(cx, window, CALL_SHEET_ID),
        "the call made closed the sheet"
    );

    opened.fake.answer_preview(Ok(preview(3, 0, false)));
    click(cx, window, more.clone());
    choose(cx, window, more_operation_entry_id(Place::Toolbar, "d4"));
    assert!(drawn(cx, window, CALL_SHEET_ID));
    press(cx, window, "escape");
    assert!(!drawn(cx, window, CALL_SHEET_ID));
    assert!(
        focused(cx, window, more),
        "the keyboard is back on the menu's button"
    );
}

#[gpui_kit::test]
fn marks_are_offered_for_a_selection_operation_alone(cx: &mut TestAppContext) {
    let selection = own("own-selection", OperationScope::Selection);
    let (opened, view) = shown(cx, vec![selection], github_status());
    let window = opened.window;
    assert!(drawn(cx, window, mark_id(0)), "no mark is offered");
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    assert_eq!(marked(cx, &view), ["i-1", "i-2"]);
    assert!(drawn(cx, window, TOOL_SELECTION_ID));
    assert!(drawn(
        cx,
        window,
        operation_button_id(Place::Selection, "own-selection")
    ));
    // A read without it takes the marks away.
    dispatch(cx, &opened, read_of(Vec::new()));
    assert!(!drawn(cx, window, mark_id(0)));
    assert!(!drawn(cx, window, TOOL_SELECTION_ID));
    assert!(marked(cx, &view).is_empty());
}

#[gpui_kit::test]
fn a_refused_read_keeps_the_marks(cx: &mut TestAppContext) {
    let selection = own("own-selection", OperationScope::Selection);
    let (opened, view) = shown(cx, vec![selection], github_status());
    let window = opened.window;
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    assert_eq!(marked(cx, &view), ["i-1", "i-2"]);
    // A read refused: the list is no longer known, which is not "none".
    let refused = OperationsRead {
        operations: None,
        failure: Some(STORE_SENTENCE.into()),
        ..read_number(Vec::new())
    };
    dispatch(cx, &opened, operations_read(refused));
    assert!(
        !opened
            .services
            .plugins()
            .read_with(cx, |plugins, _| plugins.operations().known()),
        "the list is still known"
    );
    assert_eq!(
        marked(cx, &view),
        ["i-1", "i-2"],
        "a refused read cleared the marks"
    );
    assert!(
        drawn(cx, window, mark_id(2)),
        "the marks are no longer offered"
    );
    assert!(drawn(cx, window, TOOL_SELECTION_ID));
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Selection, "own-selection")
    ));
}

/// Whether `view`'s table offers marks: a toggle of its first row changes
/// its mark (and a second puts it back).
fn offers_marks(cx: &mut TestAppContext, view: &Entity<ToolView>) -> bool {
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| {
        let outcome = table.delegate_mut().toggle_mark(0, cx);
        let offered = matches!(outcome, MarkOutcome::Marked | MarkOutcome::Unmarked);
        if offered {
            table.delegate_mut().toggle_mark(0, cx);
        }
        offered
    })
}

#[gpui_kit::test]
fn two_tool_views_shown_at_once_keep_their_own_marks_and_buttons(cx: &mut TestAppContext) {
    // Issues in the right pane, with a `selection` operation; pull requests
    // in the bottom pane, with a `dataset` one.
    let on_issues = own("on-issues", OperationScope::Selection);
    let mut on_pulls = own("on-pulls", OperationScope::Dataset);
    on_pulls.applies_to.target = OperationTarget::Resource {
        plugin_id: "github".into(),
        resource: "pull_request".into(),
    };
    let mut plugin = github_status();
    plugin.tools[1].placement = "right".into();
    let opened = open(
        cx,
        Ok(vec![on_issues, on_pulls]),
        Some(Default::default()),
        plugin,
    );
    let window = opened.window;
    let view_of = |cx: &mut TestAppContext, tool: &str| {
        opened
            .shell
            .read_with(cx, |shell, cx| shown_tool_view(shell, tool, cx))
            .unwrap_or_else(|| panic!("{tool}'s view is not alive"))
    };
    click(cx, window, tool_button_id(TOOL));
    opened.tools.answer_items(Ok(page(three_issues(), None)));
    frame(cx, window);
    click(cx, window, tool_button_id("github:pulls"));
    let pulls = vec![
        item("p-1", "Uno", json!({"reference": "#11", "status": "open"})),
        item("p-2", "Dos", json!({"reference": "#12", "status": "open"})),
    ];
    opened.tools.answer_items(Ok(page(pulls, None)));
    frame(cx, window);
    let (issues, pulls) = (view_of(cx, TOOL), view_of(cx, "github:pulls"));

    // Each view offers its own marks and its own buttons.
    assert!(offers_marks(cx, &issues), "the issues offer no marks");
    assert!(!offers_marks(cx, &pulls), "the pull requests offer marks");
    click(cx, window, mark_id(0));
    assert_eq!(marked(cx, &issues), ["i-1"]);
    assert!(marked(cx, &pulls).is_empty(), "a mark crossed views");
    assert!(drawn(
        cx,
        window,
        operation_button_id(Place::Selection, "on-issues")
    ));
    opened.fake.answer_preview(Ok(preview(2, 0, false)));
    click(cx, window, operation_button_id(Place::Toolbar, "on-pulls"));
    let resources: Vec<String> = previews(&opened.fake)
        .into_iter()
        .map(|target| match target {
            CallTarget::View { resource, .. } => resource,
            other => panic!("not a view's call: {other:?}"),
        })
        .collect();
    assert_eq!(resources, ["pull_request"], "the press read another table");
    click(cx, window, CALL_CANCEL_ID);

    // A refused read: each view keeps what it last knew of its own marks.
    let refused = OperationsRead {
        operations: None,
        failure: Some(STORE_SENTENCE.into()),
        ..read_number(Vec::new())
    };
    dispatch(cx, &opened, operations_read(refused));
    assert!(offers_marks(cx, &issues), "the issues' marks went");
    assert!(
        !offers_marks(cx, &pulls),
        "the pull requests took the marks"
    );
    assert_eq!(marked(cx, &issues), ["i-1"]);
}

#[gpui_kit::test]
fn a_dataset_call_takes_the_table_s_query(cx: &mut TestAppContext) {
    let (opened, _) = shown(
        cx,
        vec![own("own-dataset", OperationScope::Dataset)],
        github_status(),
    );
    let window = opened.window;
    click(cx, window, filter_chip_id("status"));
    choose(cx, window, filter_item_id(1));
    opened.tools.answer_items(Ok(page(three_issues(), None)));
    frame(cx, window);
    let (_, last) = opened
        .tools
        .items_params()
        .pop()
        .unwrap_or_else(|| panic!("no rows were read"));
    assert!(last.filter.is_some(), "the chip set no filter");
    opened.fake.answer_preview(Ok(preview(3, 0, false)));
    click(
        cx,
        window,
        operation_button_id(Place::Toolbar, "own-dataset"),
    );
    assert_eq!(
        previews(&opened.fake),
        [CallTarget::View {
            plugin_id: "github".into(),
            resource: "issue".into(),
            q: last.q.clone(),
            sort: last.sort.clone(),
            filter: last.filter.clone(),
            parent: last.parent.clone(),
        }]
    );
    assert!(last.sort.is_some(), "the table reads in no sort");
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On the records of this view of Issues")
    );
}

#[gpui_kit::test]
fn a_selection_call_takes_the_marks_in_the_table_s_order(cx: &mut TestAppContext) {
    let (opened, view) = shown(
        cx,
        vec![own("own-selection", OperationScope::Selection)],
        github_status(),
    );
    let window = opened.window;
    click(cx, window, mark_id(2));
    click(cx, window, mark_id(0));
    assert_eq!(marked(cx, &view), ["i-1", "i-3"]);
    opened.fake.answer_preview(Ok(preview(2, 0, false)));
    click(
        cx,
        window,
        operation_button_id(Place::Selection, "own-selection"),
    );
    assert_eq!(
        previews(&opened.fake),
        [CallTarget::Records {
            plugin_id: "github".into(),
            resource: "issue".into(),
            ids: vec!["i-1".into(), "i-3".into()],
        }]
    );
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On 2 selected records of Issues")
    );
}

#[gpui_kit::test]
fn a_selection_takes_at_most_fifty_records(cx: &mut TestAppContext) {
    let items: Vec<ResourceItem> = (1..=51).map(|n| issue(n, &format!("Issue {n}"))).collect();
    let (opened, view) = shown_on(
        cx,
        Ok(vec![own("own-selection", OperationScope::Selection)]),
        github_status(),
        items,
    );
    let window = opened.window;
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| {
        for row in 0..50 {
            table.delegate_mut().toggle_mark(row, cx);
        }
    });
    frame(cx, window);
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("50 selected, the most a selection takes")
    );
    // The fifty-first is refused and said.
    table.update(cx, |table, cx| table.scroll_to_row(50, cx));
    frame(cx, window);
    click(cx, window, mark_id(50));
    assert_eq!(
        text(cx, window, ACTION_NOTICE_ID).as_deref(),
        Some(SELECTION_FULL_TEXT)
    );
    assert_eq!(marked(cx, &view).len(), 50);
    opened.fake.answer_preview(Ok(preview(50, 0, true)));
    click(
        cx,
        window,
        operation_button_id(Place::Selection, "own-selection"),
    );
    let expected: Vec<String> = (1..=50).map(|n| format!("i-{n}")).collect();
    assert_eq!(
        previews(&opened.fake),
        [CallTarget::Records {
            plugin_id: "github".into(),
            resource: "issue".into(),
            ids: expected,
        }]
    );
}

#[gpui_kit::test]
fn a_call_on_a_selection_clears_the_marks(cx: &mut TestAppContext) {
    let (opened, view) = shown(
        cx,
        vec![own("own-selection", OperationScope::Selection)],
        github_status(),
    );
    let window = opened.window;
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    opened.fake.answer_preview(Ok(preview(2, 0, false)));
    click(
        cx,
        window,
        operation_button_id(Place::Selection, "own-selection"),
    );
    opened.fake.answer_start(Err(FakeOperations::api_error(
        409,
        "no_repository",
        "there is no repository to run this in",
    )));
    click(cx, window, CALL_START_ID);
    assert!(
        drawn(cx, window, CALL_SHEET_ID),
        "a refusal keeps the sheet"
    );
    assert_eq!(
        marked(cx, &view),
        ["i-1", "i-2"],
        "a refusal keeps the marks"
    );
    opened.fake.answer_start(Ok(started("own-selection")));
    click(cx, window, CALL_START_ID);
    assert!(marked(cx, &view).is_empty(), "the call kept the marks");
    assert!(!drawn(cx, window, TOOL_SELECTION_ID));
}

#[gpui_kit::test]
fn marks_changed_while_start_waits_stay(cx: &mut TestAppContext) {
    let (opened, view) = shown(
        cx,
        vec![own("own-selection", OperationScope::Selection)],
        github_status(),
    );
    let window = opened.window;
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    opened.fake.answer_preview(Ok(preview(2, 0, false)));
    click(
        cx,
        window,
        operation_button_id(Place::Selection, "own-selection"),
    );
    // Start waits, the sheet is closed, and another record is marked.
    opened.fake.hold_answers();
    opened.fake.answer_start(Ok(started("own-selection")));
    click(cx, window, CALL_START_ID);
    click(cx, window, CALL_CANCEL_ID);
    assert!(!drawn(cx, window, CALL_SHEET_ID));
    click(cx, window, mark_id(2));
    assert_eq!(marked(cx, &view), ["i-1", "i-2", "i-3"]);
    // The call is made on the two: the three marked now stay.
    opened.fake.release();
    frame(cx, window);
    assert_eq!(
        marked(cx, &view),
        ["i-1", "i-2", "i-3"],
        "the call cleared marks it was not made on"
    );
}

#[gpui_kit::test]
fn a_selection_press_after_the_marks_changed_opens_nothing(cx: &mut TestAppContext) {
    let (opened, view) = shown(
        cx,
        vec![own("own-selection", OperationScope::Selection)],
        github_status(),
    );
    let window = opened.window;
    let button = operation_button_id(Place::Selection, "own-selection");
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    // Control: the same raw press with nothing changed opens the sheet.
    opened.fake.answer_preview(Ok(preview(2, 0, false)));
    with_window(cx, window, |window, cx| {
        let at = window.find(button.clone()).bounds().center();
        press_at(window, at, cx);
    });
    frame(cx, window);
    assert!(
        drawn(cx, window, CALL_SHEET_ID),
        "a fresh press opens the sheet"
    );
    click(cx, window, CALL_CANCEL_ID);
    assert!(!drawn(cx, window, CALL_SHEET_ID));
    assert_eq!(previews(&opened.fake).len(), 1);
    // Row 2 is unmarked after the frame was drawn and before the press.
    with_window(cx, window, |window, cx| {
        let at = window.find(button.clone()).bounds().center();
        let table = view.read(cx).table().clone();
        table.update(cx, |table, cx| {
            table.delegate_mut().toggle_mark(1, cx);
        });
        press_at(window, at, cx);
    });
    frame(cx, window);
    assert_eq!(previews(&opened.fake).len(), 1, "a preview was sent");
    assert!(!drawn(cx, window, CALL_SHEET_ID));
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
    assert!(
        focused(cx, window, button),
        "the keyboard is not on the button"
    );
}

#[gpui_kit::test]
fn the_keyboard_comes_back_to_the_button(cx: &mut TestAppContext) {
    let (opened, _) = shown(cx, three_scopes(), github_status());
    let window = opened.window;
    click(cx, window, mark_id(0));
    click(cx, window, "table-cell-0:1");
    for button in [
        operation_button_id(Place::Toolbar, "own-dataset"),
        operation_button_id(Place::Selection, "own-selection"),
        operation_button_id(Place::Record, "own-row"),
    ] {
        keyboard_comes_back(cx, &opened, button);
    }
}

#[gpui_kit::test]
fn the_record_panel_offers_row_operations(cx: &mut TestAppContext) {
    let (opened, _) = shown(cx, three_scopes(), github_with_actions());
    let window = opened.window;
    click(cx, window, "table-cell-0:1");
    let button = operation_button_id(Place::Record, "own-row");
    let row = bounds_of(cx, window, RECORD_OPERATIONS_ID);
    assert!(inside(bounds_of(cx, window, button.clone()), row));
    let plugin_actions = bounds_of(cx, window, RECORD_PLUGIN_ACTIONS_ID);
    assert!(
        plugin_actions.bottom() <= row.top(),
        "under the plugin actions"
    );
    // Only the record's own scope.
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Record, "own-dataset")
    ));
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Record, "own-selection")
    ));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, window, button);
    assert_eq!(
        previews(&opened.fake),
        [CallTarget::Records {
            plugin_id: "github".into(),
            resource: "issue".into(),
            ids: vec!["i-1".into()],
        }]
    );
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On Issues i-1")
    );
}

/// [`open`] with `operations` and one alert of a muted `each` monitor over
/// GitHub's issues, the Alerts entry open.
fn alerts_shown(cx: &mut TestAppContext, operations: Vec<PromptOperation>) -> Opened {
    let mut stale = issue_monitor("m1", "Stale issues", MonitorKind::Each);
    stale.muted = true;
    alerts_shown_of(cx, Ok(operations), stale)
}

/// [`open`] with `operations` and one alert of `monitor` (id `m1`), the
/// Alerts entry open.
fn alerts_shown_of(
    cx: &mut TestAppContext,
    operations: Result<Vec<PromptOperation>, LinkError>,
    monitor: Monitor,
) -> Opened {
    let opened = open(
        cx,
        operations,
        Some((vec![monitor], vec![issue_alert(1, "m1", "42")])),
        github_status(),
    );
    open_alerts(cx, &opened);
    opened
}

/// Opens the Alerts entry, the bottom pane closed so the rows have room.
fn open_alerts(cx: &mut TestAppContext, opened: &Opened) {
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
}

#[gpui_kit::test]
fn an_alert_s_row_offers_its_operations_even_while_its_monitor_is_muted(cx: &mut TestAppContext) {
    let opened = alerts_shown(cx, three_scopes());
    let window = opened.window;
    let id = alert_id(1);
    assert!(
        !drawn(cx, window, alert_mute_id(id)),
        "the monitor's mute covers it"
    );
    let button = operation_button_id(Place::Alert(id), "own-row");
    assert!(drawn(cx, window, button.clone()));
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Alert(id), "own-dataset")
    ));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, window, button.clone());
    assert_eq!(previews(&opened.fake), [CallTarget::Alert { alert_id: id }]);
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On this alert of Stale issues")
    );
    click(cx, window, CALL_CANCEL_ID);
    keyboard_comes_back(cx, &opened, button);
}

#[gpui_kit::test]
fn no_button_while_the_operations_are_not_known(cx: &mut TestAppContext) {
    let refused = Err(FakeOperations::api_error(500, "internal", STORE_SENTENCE));
    let stale = issue_monitor("m1", "Stale issues", MonitorKind::Each);
    let watched = Some((vec![stale], vec![issue_alert(1, "m1", "42")]));
    let (opened, view) = shown_with(cx, refused, watched, github_with_actions(), three_issues());
    let window = opened.window;
    let (toolbar, selection, record) = (
        operation_button_id(Place::Toolbar, "own-dataset"),
        operation_button_id(Place::Selection, "own-selection"),
        operation_button_id(Place::Record, "own-row"),
    );
    let alert = operation_button_id(Place::Alert(alert_id(1)), "own-row");
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    click(cx, window, "table-cell-0:1");
    assert_eq!(marked(cx, &view).len(), 2);
    assert!(drawn(cx, window, TOOL_SELECTION_ID));
    assert!(!drawn(cx, window, toolbar.clone()));
    assert!(!drawn(cx, window, selection.clone()));
    assert!(!drawn(cx, window, record.clone()));
    assert!(!drawn(cx, window, RECORD_OPERATIONS_ID));
    assert!(
        drawn(cx, window, NEW_OPERATION_ID),
        "the editor is still offered"
    );
    // An alert's row: its mute and no operation.
    click(cx, window, RAIL_ALERTS_ID);
    assert!(
        drawn(cx, window, alert_mute_id(alert_id(1))),
        "no alert row"
    );
    assert!(!drawn(cx, window, alert.clone()));
    // Control: the list read, each place offers its own.
    dispatch(cx, &opened, read_of(three_scopes()));
    assert!(drawn(cx, window, alert));
    click(cx, window, tool_button_id(TOOL));
    assert!(drawn(cx, window, toolbar));
    assert!(drawn(cx, window, selection));
    assert!(drawn(cx, window, record));
}

#[gpui_kit::test]
fn no_button_while_the_link_is_down(cx: &mut TestAppContext) {
    let (opened, view) = shown(cx, three_scopes(), github_status());
    let window = opened.window;
    let (toolbar, selection, record) = (
        operation_button_id(Place::Toolbar, "own-dataset"),
        operation_button_id(Place::Selection, "own-selection"),
        operation_button_id(Place::Record, "own-row"),
    );
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    click(cx, window, "table-cell-0:1");
    for id in [&toolbar, &selection, &record] {
        assert!(
            drawn(cx, window, id.clone()),
            "a button is missing while connected"
        );
    }
    assert!(drawn(cx, window, NEW_OPERATION_ID));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    for id in [&toolbar, &selection, &record] {
        assert!(
            !drawn(cx, window, id.clone()),
            "a button stays while the link is down"
        );
    }
    assert!(!drawn(cx, window, NEW_OPERATION_ID));
    assert!(
        opened
            .services
            .plugins()
            .read_with(cx, |plugins, _| plugins.operations().known()),
        "the list stays known"
    );
    assert_eq!(
        marked(cx, &view),
        ["i-1", "i-2"],
        "the drop cleared the marks"
    );
    assert!(drawn(cx, window, TOOL_SELECTION_ID));
    // Connected again and the operations read: every button is back.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    dispatch(cx, &opened, read_of(three_scopes()));
    for id in [&toolbar, &selection, &record] {
        assert!(
            drawn(cx, window, id.clone()),
            "a button is not back after the reconnect"
        );
    }
    assert!(drawn(cx, window, NEW_OPERATION_ID));
}

#[gpui_kit::test]
fn a_record_press_after_the_link_dropped_opens_nothing(cx: &mut TestAppContext) {
    let (opened, _) = shown(cx, three_scopes(), github_status());
    click(cx, opened.window, "table-cell-0:1");
    let dropped = Action::ConnectionChanged(Connection::Reconnecting);
    stale_press(
        cx,
        &opened,
        operation_button_id(Place::Record, "own-row"),
        dispatching(&opened, dropped),
    );
}

#[gpui_kit::test]
fn the_selection_bar_holds_the_count_the_actions_the_operations_then_clear(
    cx: &mut TestAppContext,
) {
    let (opened, _) = shown(cx, three_scopes(), github_with_actions());
    let window = opened.window;
    click(cx, window, mark_id(0));
    let bar = bounds_of(cx, window, TOOL_SELECTION_ID);
    let order: [ElementId; 4] = [
        TOOL_SELECTION_COUNT_ID.into(),
        selection_action_id("add_labels"),
        operation_button_id(Place::Selection, "own-selection"),
        TOOL_SELECTION_CLEAR_ID.into(),
    ];
    let places: Vec<Bounds<Pixels>> = order
        .into_iter()
        .map(|id| {
            let place = bounds_of(cx, window, id);
            assert!(inside(place, bar), "a part outside the bar");
            place
        })
        .collect();
    assert!(
        places.windows(2).all(|pair| reads_before(pair[0], pair[1])),
        "out of order: {places:?}"
    );
}

/// Whether `first` reads before `then`: on a line above it, or on the same
/// line (the two overlap in height) and to its left.
fn reads_before(first: Bounds<Pixels>, then: Bounds<Pixels>) -> bool {
    let same_line = then.top() < first.bottom() && then.bottom() > first.top();
    then.top() >= first.bottom() || (same_line && then.left() >= first.right())
}

/// A part 24 px high and `width` wide at `x` on line `line` of a bar whose
/// lines are 32 px apart.
fn part(x: f32, line: f32, width: f32) -> Bounds<Pixels> {
    Bounds {
        origin: Point {
            x: px(x),
            y: px(line * 32.),
        },
        size: gpui_kit::Size {
            width: px(width),
            height: px(24.),
        },
    }
}

#[test]
fn a_part_reads_after_one_only_on_its_line_or_below() {
    assert!(reads_before(part(0., 0., 60.), part(70., 0., 60.)));
    assert!(reads_before(part(70., 0., 60.), part(0., 1., 60.)));
    assert!(
        !reads_before(part(70., 0., 60.), part(0., 0., 60.)),
        "left of it on its line"
    );
    // A wrapped bar: the second part is on the line above, to the right.
    assert!(
        !reads_before(part(0., 1., 60.), part(70., 0., 60.)),
        "on the line above"
    );
}

#[gpui_kit::test]
fn an_alert_s_row_holds_its_mute_then_its_operations(cx: &mut TestAppContext) {
    let monitor = issue_monitor("m1", "Stale issues", MonitorKind::Each);
    let opened = alerts_shown_of(cx, Ok(three_scopes()), monitor);
    let window = opened.window;
    let id = alert_id(1);
    let mute = bounds_of(cx, window, alert_mute_id(id));
    let operation = bounds_of(cx, window, operation_button_id(Place::Alert(id), "own-row"));
    assert!(
        reads_before(mute, operation),
        "the operation before the mute"
    );
}

#[gpui_kit::test]
fn a_count_monitor_s_alert_offers_dataset_operations(cx: &mut TestAppContext) {
    let monitor = issue_monitor("m1", "Open issues", MonitorKind::Count);
    let opened = alerts_shown_of(cx, Ok(three_scopes()), monitor);
    let window = opened.window;
    let id = alert_id(1);
    let button = operation_button_id(Place::Alert(id), "own-dataset");
    assert!(drawn(cx, window, button.clone()));
    assert!(!drawn(
        cx,
        window,
        operation_button_id(Place::Alert(id), "own-row")
    ));
    opened.fake.answer_preview(Ok(preview(3, 0, false)));
    click(cx, window, button);
    assert_eq!(previews(&opened.fake), [CallTarget::Alert { alert_id: id }]);
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On this alert of Open issues")
    );
}

#[gpui_kit::test]
fn an_alert_s_operations_go_while_the_link_is_down(cx: &mut TestAppContext) {
    let opened = alerts_shown(cx, three_scopes());
    let window = opened.window;
    let button = operation_button_id(Place::Alert(alert_id(1)), "own-row");
    assert!(drawn(cx, window, button.clone()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(!drawn(cx, window, button));
}

#[gpui_kit::test]
fn new_prompt_based_operation_opens_the_editor_with_the_table_s_resource(cx: &mut TestAppContext) {
    // No action, no operation and no monitor commands: the toolbar holds
    // the one button.
    let (opened, _) = shown_with(cx, Ok(Vec::new()), None, github_status(), three_issues());
    let window = opened.window;
    assert!(!drawn(cx, window, SAVE_AS_MONITOR_ID));
    click(cx, window, NEW_OPERATION_ID);
    assert_eq!(
        text(cx, window, OPERATION_SHEET_TITLE_ID).as_deref(),
        Some("New prompt-based operation")
    );
    assert_eq!(
        text(cx, window, OP_APPLIES_TO_ID).as_deref(),
        Some("Issues in GitHub")
    );
}

#[gpui_kit::test]
fn new_prompt_based_operation_needs_the_plugins_known(cx: &mut TestAppContext) {
    let (opened, _) = shown(cx, Vec::new(), github_status());
    let window = opened.window;
    // Control: a fresh press opens the editor.
    with_window(cx, window, |window, cx| {
        let at = window.find(NEW_OPERATION_ID).bounds().center();
        press_at(window, at, cx);
    });
    frame(cx, window);
    assert!(
        drawn(cx, window, OPERATION_SHEET_ID),
        "a fresh press opens the editor"
    );
    press(cx, window, "escape");
    assert!(!drawn(cx, window, OPERATION_SHEET_ID));
    // The plugins become unknown after the frame was drawn and before the press.
    with_window(cx, window, |window, cx| {
        let at = window.find(NEW_OPERATION_ID).bounds().center();
        opened.state.update(cx, |state, cx| {
            state.dispatch(Action::feature(PluginsAction::Unknown), cx)
        });
        press_at(window, at, cx);
    });
    frame(cx, window);
    assert!(!drawn(cx, window, OPERATION_SHEET_ID));
    assert!(!drawn(cx, window, NEW_OPERATION_ID));
}

/// Presses `button` twice on the frame as last drawn. Control: the first
/// press opens the call sheet, which is then cancelled. Then `change` runs
/// after the frame was drawn and before the second press, which opens
/// nothing and sends no preview.
fn stale_press(
    cx: &mut TestAppContext,
    opened: &Opened,
    button: ElementId,
    change: impl FnOnce(&mut gpui_kit::App),
) {
    let window = opened.window;
    let sent = previews(&opened.fake).len();
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    with_window(cx, window, |window, cx| {
        let at = window.find(button.clone()).bounds().center();
        press_at(window, at, cx);
    });
    frame(cx, window);
    assert!(
        drawn(cx, window, CALL_SHEET_ID),
        "a fresh press opens the sheet"
    );
    click(cx, window, CALL_CANCEL_ID);
    assert_eq!(previews(&opened.fake).len(), sent + 1);
    with_window(cx, window, |window, cx| {
        let at = window.find(button.clone()).bounds().center();
        change(cx);
        press_at(window, at, cx);
    });
    frame(cx, window);
    assert_eq!(previews(&opened.fake).len(), sent + 1, "a preview was sent");
    assert!(!drawn(cx, window, CALL_SHEET_ID));
}

/// A change that dispatches `action` to the shell's state.
fn dispatching(opened: &Opened, action: Action) -> impl FnOnce(&mut gpui_kit::App) {
    let state = opened.state.clone();
    move |cx| state.update(cx, |state, cx| state.dispatch(action, cx))
}

/// [`three_scopes`] with operation `id` taking `scope`, as read `number`.
fn rescoped(id: &str, scope: OperationScope, number: u64) -> Action {
    let operations = three_scopes()
        .into_iter()
        .map(|op| if op.id == id { own(id, scope) } else { op })
        .collect();
    operations_read(OperationsRead {
        number,
        ..read_number(operations)
    })
}

#[gpui_kit::test]
fn a_press_after_the_operation_went_does_nothing(cx: &mut TestAppContext) {
    let (opened, _) = shown(
        cx,
        vec![own("own-dataset", OperationScope::Dataset)],
        github_status(),
    );
    let window = opened.window;
    let button = operation_button_id(Place::Toolbar, "own-dataset");
    stale_press(
        cx,
        &opened,
        button.clone(),
        dispatching(&opened, read_of(Vec::new())),
    );
    assert!(!drawn(cx, window, button.clone()));

    // Held again, it now takes one record only: the toolbar no longer
    // offers it.
    dispatch(
        cx,
        &opened,
        operations_read(OperationsRead {
            number: 51,
            ..read_number(vec![own("own-dataset", OperationScope::Dataset)])
        }),
    );
    assert!(drawn(cx, window, button.clone()));
    let read = OperationsRead {
        number: 52,
        ..read_number(vec![own("own-dataset", OperationScope::Row)])
    };
    stale_press(
        cx,
        &opened,
        button,
        dispatching(&opened, operations_read(read)),
    );
}

#[gpui_kit::test]
fn a_press_after_the_operation_took_another_scope_opens_nothing(cx: &mut TestAppContext) {
    let (opened, _) = shown(cx, three_scopes(), github_status());
    let window = opened.window;
    click(cx, window, mark_id(0));
    click(cx, window, "table-cell-0:1");
    let selection = operation_button_id(Place::Selection, "own-selection");
    let record = operation_button_id(Place::Record, "own-row");
    let read = rescoped("own-selection", OperationScope::Dataset, 50);
    stale_press(cx, &opened, selection.clone(), dispatching(&opened, read));
    assert!(!drawn(cx, window, selection));
    let read = rescoped("own-row", OperationScope::Dataset, 51);
    stale_press(cx, &opened, record.clone(), dispatching(&opened, read));
    assert!(!drawn(cx, window, record));
}

#[gpui_kit::test]
fn a_record_press_after_another_record_was_shown_opens_nothing(cx: &mut TestAppContext) {
    let (opened, _) = shown(cx, three_scopes(), github_status());
    click(cx, opened.window, "table-cell-0:1");
    let other = SelectedRecord {
        tool_id: TOOL.into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: issue(2, "Two"),
    };
    let plugins = opened.services.plugins().clone();
    stale_press(
        cx,
        &opened,
        operation_button_id(Place::Record, "own-row"),
        move |cx| plugins.update(cx, |plugins, cx| plugins.select_record(other, cx)),
    );
}

#[gpui_kit::test]
fn an_alert_s_press_after_a_change_opens_nothing(cx: &mut TestAppContext) {
    let opened = alerts_shown(cx, three_scopes());
    let window = opened.window;
    let button = operation_button_id(Place::Alert(alert_id(1)), "own-row");
    let read = rescoped("own-row", OperationScope::Dataset, 50);
    stale_press(cx, &opened, button.clone(), dispatching(&opened, read));
    assert!(!drawn(cx, window, button.clone()));
    dispatch(cx, &opened, rescoped("own-row", OperationScope::Row, 51));
    let dropped = Action::ConnectionChanged(Connection::Reconnecting);
    stale_press(cx, &opened, button.clone(), dispatching(&opened, dropped));
    assert!(!drawn(cx, window, button));
}

#[gpui_kit::test]
fn operation_buttons_are_off_while_a_start_waits(cx: &mut TestAppContext) {
    // Four `dataset` operations: the toolbar's fourth goes in its menu.
    let mut operations = three_scopes();
    operations.extend(["d2", "d3", "d4"].map(|id| own(id, OperationScope::Dataset)));
    let (opened, _) = shown(cx, operations, github_with_actions());
    let window = opened.window;
    let toolbar = operation_button_id(Place::Toolbar, "own-dataset");
    let more = more_operations_id(Place::Toolbar);
    let selection = operation_button_id(Place::Selection, "own-selection");
    let record = operation_button_id(Place::Record, "own-row");
    click(cx, window, mark_id(0));
    click(cx, window, "table-cell-0:1");
    for id in [&toolbar, &more, &selection, &record] {
        assert_eq!(disabled(cx, window, id.clone()), Some(false));
    }
    // The view's start waits: its rows' buttons are off, the panel's are not.
    click(cx, window, tool_action_id("check"));
    assert_eq!(disabled(cx, window, tool_action_id("check")), Some(true));
    assert_eq!(disabled(cx, window, toolbar), Some(true));
    assert_eq!(disabled(cx, window, more), Some(true));
    assert_eq!(disabled(cx, window, selection), Some(true));
    assert_eq!(disabled(cx, window, record.clone()), Some(false));
    // The panel's own start waits.
    click(cx, window, record_action_id("close"));
    assert_eq!(disabled(cx, window, record), Some(true));
}
