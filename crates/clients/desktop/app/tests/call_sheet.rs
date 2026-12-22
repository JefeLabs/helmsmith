//! Headless checks of the call sheet of a prompt-based operation: it shows
//! what the daemon's preview answers before anything starts; Start sends the
//! operation, the target and the repository previewed, once, never on Enter;
//! a Start that got no answer never offers Start again; a refusal is said and
//! Start is offered again; what Start made opens, or, with the sheet closed,
//! a notice says where it is; a call made is never made again, and under
//! another dialog closes neither; Start waits while the operations are not known
//! or not current, and stops for good when the operation is gone; a message
//! holding a character that cannot be shown is never started; a long message
//! is drawn whole; and the keyboard is never lost.
//!
//! Every shell here is offline and connected, its operation commands a
//! [`FakeOperations`] that answered the connect's reads with operation
//! `triage`; a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use common::hosts::git_repo;
use common::monitors::{event, monitor};
use common::operations::{
    automatic, call, caps, container_defaults, operation, preview, repo_at, repo_id,
    FakeOperations, OpCommand,
};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::component::label::Label;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, Bounds, ElementId, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, TestAppContext,
    WindowHandle,
};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::call_vm::{
    preview_failed_text, start_silent_text, start_text, FILE_TEXT, HIDDEN_MESSAGE_TEXT,
    OPERATION_CHANGED_TEXT, OPERATION_GONE_TEXT, READ_AGAIN_TEXT,
};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::operations::{OperationsAction, OperationsRead};
use helmsmith_desktop_app::app::operations_vm::{records_target, CalledOn};
use helmsmith_desktop_app::app::record_actions_vm::{
    AGENT_STARTED_TEXT, AGENT_STARTED_TITLE, INTENT_CREATED_TEXT, INTENT_CREATED_TITLE,
};
use helmsmith_desktop_app::app::sheet_vm::CLOSE_LABEL;
use helmsmith_desktop_app::app::shell_state::{ChromeEvent, ShellServices, ShellState};
use helmsmith_desktop_app::app::table_vm::LOADING_TEXT;
use helmsmith_desktop_app::app::view_models::{
    CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT, SET_COPY_TIMEOUT,
};
use helmsmith_desktop_app::app::views::alerts_watch::REREAD_GAP;
use helmsmith_desktop_app::app::views::call_sheet::{
    self, message_line_id, CallRequest, CALL_CANCEL_ID, CALL_FILE_ID, CALL_HIDDEN_ID,
    CALL_LEFT_OUT_ID, CALL_MESSAGE_ID, CALL_NOTICE_ID, CALL_NOTICE_TITLE_ID, CALL_ON_ID,
    CALL_READ_AGAIN_ID, CALL_RECORDS_ID, CALL_REPOSITORY_ID, CALL_SAID_ID, CALL_SHEET_ID,
    CALL_SHEET_TITLE_ID, CALL_START_ID, CALL_START_TEXT_ID, CALL_TRY_AGAIN_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, OperationCall, OperationOutcome, OperationScope, PromptOperation,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// How long a chat's Start is waited for before the defaults load: as for a set of one working
/// copy, which the daemon may make under its own worktree default.
const BEFORE_THE_DEFAULTS: Duration = SET_COPY_TIMEOUT.saturating_add(Duration::from_secs(60));

/// The daemon's sentence when no repository can be found for a call.
const NO_REPOSITORY: &str = "there is no repository to run this in: the operation names none, the records name no repository added to this daemon, and none was used before";

/// The daemon's fixed sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";

/// The daemon's sentence for a placeholder the resource does not have.
const NO_FIELD: &str = "the prompt names {row.body}, which issue does not have";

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

/// Whether the button `id` is drawn and not disabled.
fn enabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.disabled() != Some(true))
    })
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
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
    state: gpui_kit::Entity<ShellState>,
    services: ShellServices,
    fake: FakeOperations,
}

/// The operation the sheets here call: a person's, on one record, that opens a chat.
fn triage() -> PromptOperation {
    operation("triage", OperationScope::Row)
}

/// Queues the four reads of a connect: `operations`, no follow-up, the caps
/// 2000 and 5, and no call.
fn answer_connect(fake: &FakeOperations, operations: Vec<PromptOperation>) {
    fake.answer_operations(Ok(operations));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
}

/// Queues the three reads of a re-read: `operations`, no follow-up, the caps.
fn answer_re_read(fake: &FakeOperations, operations: Vec<PromptOperation>) {
    fake.answer_operations(Ok(operations));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
}

/// A connected offline shell whose operation commands are `fake`, whose
/// model `prepare` set up first, in a window tall enough for the sheet.
fn open_shell(
    cx: &mut TestAppContext,
    fake: FakeOperations,
    prepare: impl FnOnce(&mut ShellModel),
) -> Opened {
    open_shell_sized(cx, fake, prepare, (1200., 1600.))
}

/// [`open_shell`] in a window of `size`.
fn open_shell_sized(
    cx: &mut TestAppContext,
    fake: FakeOperations,
    prepare: impl FnOnce(&mut ShellModel),
    size: (f32, f32),
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    prepare(&mut options.model);
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, size);
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        services,
        fake,
    }
}

/// [`open_shell`] whose connect read `triage`.
fn open(cx: &mut TestAppContext) -> Opened {
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![triage()]);
    open_shell(cx, fake, |_| {})
}

/// A call of `operation` on issue 42, as a record's button draws it.
fn request_of(operation: PromptOperation) -> CallRequest {
    CallRequest {
        operation,
        target: records_target("github", "issue", vec!["42".into()]),
        on: CalledOn::Record {
            resource: "Issues".into(),
            id: "42".into(),
        },
        on_started: None,
    }
}

/// [`request_of`] `triage`.
fn request() -> CallRequest {
    request_of(triage())
}

/// `request`, counting in the cell returned each call of its `on_started`.
fn counted(mut request: CallRequest) -> (CallRequest, Rc<Cell<usize>>) {
    let count = Rc::new(Cell::new(0));
    let counter = count.clone();
    request.on_started = Some(Rc::new(move |_| counter.set(counter.get() + 1)));
    (request, count)
}

fn open_sheet(cx: &mut TestAppContext, opened: &Opened, request: CallRequest) {
    let services = opened.services.clone();
    with_window(cx, opened.window, |window, cx| {
        call_sheet::open(services, request, window, cx)
    });
    frame(cx, opened.window);
}

/// [`open`], then the sheet of [`request`] on a preview answered with one record.
fn open_previewed(cx: &mut TestAppContext) -> Opened {
    let opened = open(cx);
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    opened
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, opened.window);
}

fn updated(seq: u64) -> Action {
    event(seq, EventKind::PromptOperationsUpdated {})
}

/// The previews sent, in order.
fn previews(fake: &FakeOperations) -> Vec<OpCommand> {
    fake.sent()
        .into_iter()
        .filter(|command| matches!(command, OpCommand::Preview { .. }))
        .collect()
}

/// The starts sent, in order.
fn starts(fake: &FakeOperations) -> Vec<OpCommand> {
    fake.sent()
        .into_iter()
        .filter(|command| matches!(command, OpCommand::Start { .. }))
        .collect()
}

/// How many reads of the operations were sent.
fn operation_reads(fake: &FakeOperations) -> usize {
    fake.sent()
        .iter()
        .filter(|command| **command == OpCommand::Operations)
        .count()
}

/// A call a person made of `triage`, started, its agent `agent`.
fn started(agent: Option<AgentId>) -> OperationCall {
    OperationCall {
        operation_id: "triage".into(),
        agent_id: agent,
        ..call(1, CallState::Started, CallStarter::Person)
    }
}

fn said(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    text(cx, opened.window, CALL_SAID_ID)
}

fn start_on(cx: &mut TestAppContext, opened: &Opened) -> bool {
    enabled(cx, opened.window, CALL_START_ID)
}

fn tabs(cx: &mut TestAppContext, opened: &Opened) -> Vec<AgentId> {
    opened.services.tabs.read_with(cx, |tabs, _| {
        tabs.tabs().iter().map(|tab| tab.agent()).collect()
    })
}

fn active(cx: &mut TestAppContext, opened: &Opened) -> Option<AgentId> {
    opened
        .services
        .tabs
        .read_with(cx, |tabs, _| tabs.active_agent())
}

#[gpui_kit::test]
fn no_start_before_the_preview_answers(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.hold_answers();
    opened.fake.answer_preview(Err(FakeOperations::api_error(
        422,
        "unknown_placeholder",
        NO_FIELD,
    )));
    open_sheet(cx, &opened, request());
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    assert!(drawn(cx, opened.window, CALL_START_ID));
    assert!(!start_on(cx, &opened), "Start waits for the preview");
    assert_eq!(
        previews(&opened.fake),
        [OpCommand::Preview {
            id: "triage".into(),
            target: request().target,
            repository: None,
        }]
    );
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        said(cx, &opened),
        Some(format!("The message could not be composed: {NO_FIELD}"))
    );
    assert!(drawn(cx, opened.window, CALL_TRY_AGAIN_ID));
    assert!(!start_on(cx, &opened), "a refused preview offers no Start");
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, opened.window, CALL_TRY_AGAIN_ID);
    assert_eq!(previews(&opened.fake).len(), 2, "Try again reads it again");
    assert!(start_on(cx, &opened), "the second answer offers Start");
    assert_eq!(said(cx, &opened), None);
}

#[gpui_kit::test]
fn start_sends_the_target_and_repository_previewed(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    assert!(start_on(cx, &opened));
    opened.fake.answer_start(Ok(started(None)));
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(
        starts(&opened.fake),
        [OpCommand::Start {
            id: "triage".into(),
            target: request().target,
            repository: Some(repo_id(1)),
        }]
    );
    assert!(
        !drawn(cx, opened.window, CALL_SHEET_ID),
        "the answer reached the sheet, which closed"
    );
}

#[gpui_kit::test]
fn start_is_sent_once_and_never_by_enter(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert!(start_on(cx, &opened));
    assert!(
        focused(cx, opened.window, CALL_CANCEL_ID),
        "Cancel has the focus"
    );
    press(cx, opened.window, "enter");
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID), "Enter closes it");
    assert!(starts(&opened.fake).is_empty(), "and starts nothing");

    open_sheet(cx, &opened, request());
    opened.fake.hold_answers();
    opened.fake.answer_start(Ok(started(None)));
    assert!(tab_to(cx, opened.window, CALL_START_ID));
    press(cx, opened.window, "enter");
    assert!(
        starts(&opened.fake).is_empty(),
        "Enter on Start starts nothing"
    );
    assert!(
        drawn(cx, opened.window, CALL_SHEET_ID),
        "and the sheet stays"
    );
    press(cx, opened.window, "space");
    assert_eq!(starts(&opened.fake).len(), 1, "Space starts it");
    press(cx, opened.window, "space");
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(starts(&opened.fake).len(), 1, "one Start at a time");
    opened.fake.release();
    frame(cx, opened.window);
    assert!(
        !drawn(cx, opened.window, CALL_SHEET_ID),
        "the answer reached the sheet, which closed"
    );
    assert_eq!(starts(&opened.fake).len(), 1);
}

/// Start drawn on, then the list marked not current and Start clicked before any frame is
/// drawn again (a key would draw one first; a click does not): the press checks again and
/// sends nothing.
#[gpui_kit::test]
fn start_s_press_checks_again(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    answer_re_read(&opened.fake, vec![triage()]);
    opened.fake.answer_start(Ok(started(None)));
    assert!(start_on(cx, &opened));
    let start = bounds_of(cx, opened.window, CALL_START_ID).center();
    let state = opened.state.clone();
    cx.update_window(opened.window.into(), |_, window, cx| {
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        let moved = MouseMoveEvent {
            position: start,
            pressed_button: None,
            modifiers,
        };
        window.dispatch_event(moved.to_platform_input(), cx);
        window.render_frame(cx);
        state.update(cx, |state, cx| state.dispatch(updated(1), cx));
        let down = MouseDownEvent {
            button,
            position: start,
            modifiers,
            click_count: 1,
            first_mouse: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        let up = MouseUpEvent {
            button,
            position: start,
            modifiers,
            click_count: 1,
        };
        window.dispatch_event(up.to_platform_input(), cx);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, opened.window);
    assert!(
        starts(&opened.fake).is_empty(),
        "the press found the list not current"
    );
    assert!(drawn(cx, opened.window, CALL_SHEET_ID));
    advance(cx, &opened, REREAD_GAP);
    assert!(start_on(cx, &opened), "the re-read answered");
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(starts(&opened.fake).len(), 1, "a click now starts it");
    assert!(
        !drawn(cx, opened.window, CALL_SHEET_ID),
        "the call made closed the sheet"
    );
}

#[gpui_kit::test]
fn a_silent_start_never_offers_start_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    let (request, count) = counted(request());
    open_sheet(cx, &opened, request);
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(starts(&opened.fake).len(), 1);
    assert!(!start_on(cx, &opened), "Start is off while it waits");
    advance(cx, &opened, BEFORE_THE_DEFAULTS + Duration::from_millis(1));
    assert_eq!(
        said(cx, &opened).as_deref(),
        Some(start_silent_text(OperationOutcome::Chat))
    );
    assert!(!start_on(cx, &opened));
    // The list is read again, and later the start's answer comes: Start
    // stays off and nothing is called.
    answer_re_read(&opened.fake, vec![triage()]);
    opened.fake.answer_start(Ok(started(None)));
    opened.fake.release();
    dispatch(cx, &opened, updated(1));
    advance(cx, &opened, REREAD_GAP);
    assert!(opened.services.plugins().read_with(cx, |plugins, _| {
        plugins.operations().operations_current()
    }));
    assert!(!start_on(cx, &opened), "never again");
    assert_eq!(
        said(cx, &opened).as_deref(),
        Some(start_silent_text(OperationOutcome::Chat))
    );
    assert_eq!(count.get(), 0, "nothing was made that the sheet knows of");
}

#[gpui_kit::test]
fn a_start_ended_by_a_dropped_connection_says_where_to_look(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    click(cx, opened.window, CALL_START_ID);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    // The start may have made an agent: that is said before the drop is.
    assert_eq!(
        said(cx, &opened).as_deref(),
        Some(start_silent_text(OperationOutcome::Chat))
    );
    answer_connect(&opened.fake, vec![triage()]);
    opened.fake.release();
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert!(opened.services.plugins().read_with(cx, |plugins, _| {
        plugins.operations().operations_current()
    }));
    assert!(!start_on(cx, &opened), "never again");
}

#[gpui_kit::test]
fn a_refusal_is_said_and_start_is_offered_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    let (request, count) = counted(request());
    open_sheet(cx, &opened, request);
    assert!(start_on(cx, &opened));
    opened.fake.answer_start(Err(FakeOperations::api_error(
        409,
        "no_repository",
        NO_REPOSITORY,
    )));
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(said(cx, &opened).as_deref(), Some(NO_REPOSITORY));
    assert!(
        start_on(cx, &opened),
        "nothing was started: Start is on again"
    );
    assert_eq!(count.get(), 0);
    opened.fake.answer_start(Ok(started(None)));
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(starts(&opened.fake).len(), 2);
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID));
    assert_eq!(count.get(), 1);
}

#[gpui_kit::test]
fn a_started_chat_opens_once_its_agent_is_known(cx: &mut TestAppContext) {
    let opened = open(cx);
    let venus = agent("Venus");
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_start(Ok(started(Some(venus.id))));
    let (asked, count) = counted(request());
    open_sheet(cx, &opened, asked);
    assert!(start_on(cx, &opened));
    click(cx, opened.window, CALL_START_ID);
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID), "the sheet closes");
    assert_eq!(count.get(), 1, "on_started is called once");
    assert!(!tabs(cx, &opened).contains(&venus.id), "no tab yet");
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AgentCreated(venus.clone())),
    );
    assert!(tabs(cx, &opened).contains(&venus.id), "its tab opens");
    assert_eq!(active(cx, &opened), Some(venus.id), "and is shown");

    // The other order: the agent is known before the answer comes.
    let mars = agent("Mars");
    dispatch(cx, &opened, event(2, EventKind::AgentCreated(mars.clone())));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_start(Ok(started(Some(mars.id))));
    open_sheet(cx, &opened, request());
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(active(cx, &opened), Some(mars.id), "its tab opens at once");
    assert_eq!(count.get(), 1);
}

/// The connection drops before a started chat's agent is known: its chat is not opened later.
#[gpui_kit::test]
fn a_drop_gives_up_opening_the_chat(cx: &mut TestAppContext) {
    let opened = open(cx);
    let venus = agent("Venus");
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_start(Ok(started(Some(venus.id))));
    open_sheet(cx, &opened, request());
    click(cx, opened.window, CALL_START_ID);
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID), "the sheet closes");
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    answer_connect(&opened.fake, vec![triage()]);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AgentCreated(venus.clone())),
    );
    assert!(
        !tabs(cx, &opened).contains(&venus.id),
        "nothing opens after the drop"
    );
}

/// New agents go in a container: a chat's Start waits as a create does, past the command
/// timeout.
#[gpui_kit::test]
fn a_chat_s_start_waits_as_a_create_does(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![triage()]);
    let opened = open_shell(cx, fake, |model| {
        model.apply(Action::AgentDefaultsLoaded(container_defaults()));
    });
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    click(cx, opened.window, CALL_START_ID);
    advance(cx, &opened, TIMEOUT + Duration::from_millis(1));
    assert_eq!(said(cx, &opened), None, "Start still waits");
    assert!(!start_on(cx, &opened));
    advance(cx, &opened, CONTAINER_COMMAND_TIMEOUT - TIMEOUT);
    assert_eq!(
        said(cx, &opened).as_deref(),
        Some(start_silent_text(OperationOutcome::Chat))
    );
}

/// New agents work in a worktree with no sandbox, and two repositories have source control: a
/// chat's Start waits for both working copies, ten minutes each and a minute more.
#[gpui_kit::test]
fn a_chat_s_start_waits_for_each_working_copy(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![triage()]);
    let opened = open_shell(cx, fake, |model| {
        model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
        model.apply(Action::RepoAdded(git_repo(repo_id(1), "/path/to/shop-web")));
        model.apply(Action::RepoAdded(git_repo(repo_id(2), "/path/to/shop-api")));
    });
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    click(cx, opened.window, CALL_START_ID);
    advance(cx, &opened, Duration::from_secs(1259));
    assert_eq!(
        said(cx, &opened),
        None,
        "Start still waits a second before 1,260 s"
    );
    assert!(!start_on(cx, &opened));
    advance(cx, &opened, Duration::from_secs(2));
    assert_eq!(
        said(cx, &opened).as_deref(),
        Some(start_silent_text(OperationOutcome::Chat))
    );
}

/// What Start does is read from the preview, which is what Start sends: a preview that makes an
/// intent waits the command timeout and says the intent may have been made, even for an
/// operation the model holds as a chat.
#[gpui_kit::test]
fn start_waits_and_tells_the_outcome_previewed(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![triage()]);
    let opened = open_shell(cx, fake, |model| {
        model.apply(Action::AgentDefaultsLoaded(container_defaults()));
    });
    let mut previewed = preview(1, 0, false);
    previewed.outcome = OperationOutcome::Intent;
    opened.fake.answer_preview(Ok(previewed));
    open_sheet(cx, &opened, request());
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    click(cx, opened.window, CALL_START_ID);
    advance(cx, &opened, TIMEOUT + Duration::from_millis(1));
    assert_eq!(
        said(cx, &opened).as_deref(),
        Some(start_silent_text(OperationOutcome::Intent))
    );
}

#[gpui_kit::test]
fn a_started_intent_opens_the_intent(cx: &mut TestAppContext) {
    let mut seed = triage();
    seed.outcome = OperationOutcome::Intent;
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![seed.clone()]);
    let opened = open_shell(cx, fake, |_| {});
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|cx| {
        cx.subscribe(&opened.services.chrome, move |_, event: &ChromeEvent, _| {
            if let ChromeEvent::OpenIntent(id) = event {
                sink.borrow_mut().push(*id);
            }
        })
        .detach();
    });
    let intent = IntentId::new();
    let mut made = started(None);
    made.outcome = OperationOutcome::Intent;
    made.intent_id = Some(intent);
    let mut previewed = preview(1, 0, false);
    previewed.outcome = OperationOutcome::Intent;
    opened.fake.answer_preview(Ok(previewed));
    opened.fake.answer_start(Ok(made));
    open_sheet(cx, &opened, request_of(seed));
    assert!(start_on(cx, &opened));
    click(cx, opened.window, CALL_START_ID);
    assert_eq!(*seen.borrow(), [intent], "the intent opens");
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID));
}

#[gpui_kit::test]
fn a_sheet_closed_while_start_waits_tells_the_answer(cx: &mut TestAppContext) {
    let opened = open(cx);
    let venus = agent("Venus");
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    let (request, count) = counted(request());
    open_sheet(cx, &opened, request);
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    opened.fake.answer_start(Ok(started(Some(venus.id))));
    click(cx, opened.window, CALL_START_ID);
    assert!(
        enabled(cx, opened.window, CALL_CANCEL_ID),
        "Cancel stays on"
    );
    click(cx, opened.window, CALL_CANCEL_ID);
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID));
    assert_eq!(starts(&opened.fake).len(), 1, "nothing more is sent");
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_TITLE_ID).as_deref(),
        Some(AGENT_STARTED_TITLE)
    );
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_ID).as_deref(),
        Some(AGENT_STARTED_TEXT)
    );
    assert_eq!(count.get(), 1, "on_started is called once");
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AgentCreated(venus.clone())),
    );
    assert!(
        !tabs(cx, &opened).contains(&venus.id),
        "nothing opens by itself"
    );
}

/// An intent made after the sheet closed is told in a notice, and nothing opens by itself.
#[gpui_kit::test]
fn a_sheet_closed_while_an_intent_is_made_tells_it(cx: &mut TestAppContext) {
    let mut seed = triage();
    seed.outcome = OperationOutcome::Intent;
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![seed.clone()]);
    let opened = open_shell(cx, fake, |_| {});
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|cx| {
        cx.subscribe(&opened.services.chrome, move |_, event: &ChromeEvent, _| {
            if let ChromeEvent::OpenIntent(id) = event {
                sink.borrow_mut().push(*id);
            }
        })
        .detach();
    });
    let mut made = started(None);
    made.outcome = OperationOutcome::Intent;
    made.intent_id = Some(IntentId::new());
    let mut previewed = preview(1, 0, false);
    previewed.outcome = OperationOutcome::Intent;
    opened.fake.answer_preview(Ok(previewed));
    open_sheet(cx, &opened, request_of(seed));
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    opened.fake.answer_start(Ok(made));
    click(cx, opened.window, CALL_START_ID);
    click(cx, opened.window, CALL_CANCEL_ID);
    assert!(!drawn(cx, opened.window, CALL_SHEET_ID));
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_TITLE_ID).as_deref(),
        Some(INTENT_CREATED_TITLE)
    );
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_ID).as_deref(),
        Some(INTENT_CREATED_TEXT)
    );
    assert!(seen.borrow().is_empty(), "nothing opens by itself");
}

/// A preview cut off by a drop says, once the link is back, that the daemon did not answer,
/// with Try again, which reads it again.
#[gpui_kit::test]
fn a_preview_cut_off_by_a_drop_is_read_again_after_the_reconnect(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.hold_answers();
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(said(cx, &opened).as_deref(), Some(NOT_CONNECTED_TEXT));
    answer_connect(&opened.fake, vec![triage()]);
    opened.fake.release();
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(
        said(cx, &opened),
        Some(preview_failed_text(DAEMON_SILENT_TEXT))
    );
    assert!(drawn(cx, opened.window, CALL_TRY_AGAIN_ID));
    assert!(!start_on(cx, &opened));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, opened.window, CALL_TRY_AGAIN_ID);
    assert_eq!(previews(&opened.fake).len(), 2, "Try again reads it again");
    assert!(start_on(cx, &opened));
    assert_eq!(said(cx, &opened), None);
}

/// With motion on, a closed sheet is still drawn while it leaves: a Start answered then is
/// told in a notice all the same, and nothing opens by itself.
#[gpui_kit::test]
fn a_sheet_still_leaving_when_start_answers_tells_the_answer(cx: &mut TestAppContext) {
    let opened = open(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    let venus = agent("Venus");
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    advance(cx, &opened, Duration::from_secs(1));
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    opened.fake.answer_start(Ok(started(Some(venus.id))));
    click(cx, opened.window, CALL_START_ID);
    click(cx, opened.window, CALL_CANCEL_ID);
    assert!(
        drawn(cx, opened.window, CALL_SHEET_ID),
        "the sheet is still leaving"
    );
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_ID).as_deref(),
        Some(AGENT_STARTED_TEXT)
    );
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AgentCreated(venus.clone())),
    );
    assert!(
        !tabs(cx, &opened).contains(&venus.id),
        "nothing opens by itself"
    );
}

/// The id of a dialog a test opens over the sheet, as a remote action's run sheet opens by
/// itself.
const OVER_ID: &str = "over-dialog";

/// Opens a dialog over whatever the window shows.
fn open_over(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    with_window(cx, window, |window, cx| {
        window.open_dialog(cx, |dialog, _, _| {
            dialog.child(Label::new("Over the sheet").id(OVER_ID))
        });
    });
    frame(cx, window);
}

/// A dialog opened over the sheet while Start waits: the call's answer closes neither. The
/// sheet says where the agent is, offers no Start, and closes when the person closes it.
#[gpui_kit::test]
fn a_call_made_under_another_dialog_closes_no_dialog(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let venus = agent("Venus");
    // The agent is known before the answer: a chat that opened would open now.
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AgentCreated(venus.clone())),
    );
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    let (asked, count) = counted(request());
    open_sheet(cx, &opened, asked);
    opened.fake.hold_answers();
    opened.fake.answer_start(Ok(started(Some(venus.id))));
    click(cx, window, CALL_START_ID);
    open_over(cx, window);
    opened.fake.release();
    frame(cx, window);
    assert!(drawn(cx, window, OVER_ID), "the other dialog stays open");
    assert!(drawn(cx, window, CALL_SHEET_ID), "and so does the sheet");
    assert!(
        !tabs(cx, &opened).contains(&venus.id),
        "a chat opened under the other dialog"
    );
    assert_eq!(said(cx, &opened).as_deref(), Some(AGENT_STARTED_TEXT));
    assert!(!drawn(cx, window, CALL_START_ID), "Start is gone");
    assert_eq!(
        text(cx, window, CALL_CANCEL_ID).as_deref(),
        Some(CLOSE_LABEL)
    );
    assert_eq!(count.get(), 1, "on_started is called once");
    with_window(cx, window, |window, cx| window.close_dialog(cx));
    frame(cx, window);
    assert!(!drawn(cx, window, OVER_ID));
    assert!(!drawn(cx, window, CALL_START_ID), "Start stays gone");
    click(cx, window, CALL_CANCEL_ID);
    assert!(!drawn(cx, window, CALL_SHEET_ID), "Close closes the sheet");
    assert_eq!(starts(&opened.fake).len(), 1, "one Start");
    assert!(
        !tabs(cx, &opened).contains(&venus.id),
        "Close opened the chat"
    );
}

/// With motion on, the sheet is still drawn while it leaves: after the call was made, or
/// after Cancel, Start is not offered, and a press of it sends nothing.
#[gpui_kit::test]
fn start_is_sent_once_while_the_sheet_leaves(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    cx.update(|cx| cx.set_reduce_motion(false));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_start(Ok(started(None)));
    open_sheet(cx, &opened, request());
    advance(cx, &opened, Duration::from_secs(1));
    click(cx, window, CALL_START_ID);
    assert!(drawn(cx, window, CALL_SHEET_ID), "the sheet is leaving");
    assert!(!start_on(cx, &opened), "the call was made");
    assert_eq!(starts(&opened.fake).len(), 1);
    advance(cx, &opened, Duration::from_secs(1));
    assert!(!drawn(cx, window, CALL_SHEET_ID), "the sheet is gone");

    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_start(Ok(started(None)));
    open_sheet(cx, &opened, request());
    advance(cx, &opened, Duration::from_secs(1));
    assert!(start_on(cx, &opened));
    click(cx, window, CALL_CANCEL_ID);
    assert!(drawn(cx, window, CALL_SHEET_ID), "the sheet is leaving");
    assert!(!start_on(cx, &opened), "Cancel was pressed");
    click(cx, window, CALL_START_ID);
    assert_eq!(starts(&opened.fake).len(), 1, "nothing more is sent");
}
#[gpui_kit::test]
fn a_sheet_closed_before_a_refusal_or_no_answer_tells_it(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    let (request, count) = counted(request());
    open_sheet(cx, &opened, request.clone());
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    opened.fake.answer_start(Err(FakeOperations::api_error(
        409,
        "no_repository",
        NO_REPOSITORY,
    )));
    click(cx, opened.window, CALL_START_ID);
    click(cx, opened.window, CALL_CANCEL_ID);
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_TITLE_ID).as_deref(),
        Some("Could not start Triage triage")
    );
    assert_eq!(
        text(cx, opened.window, CALL_NOTICE_ID).as_deref(),
        Some(NO_REPOSITORY)
    );

    open_sheet(cx, &opened, request);
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    click(cx, opened.window, CALL_START_ID);
    click(cx, opened.window, CALL_CANCEL_ID);
    advance(cx, &opened, BEFORE_THE_DEFAULTS + Duration::from_millis(1));
    let notices: Vec<String> = with_window(cx, opened.window, |window, _| {
        window
            .find_all(CALL_NOTICE_ID)
            .into_iter()
            .filter_map(|notice| notice.value().map(str::to_owned))
            .collect()
    });
    assert!(
        notices
            .iter()
            .any(|notice| notice == start_silent_text(OperationOutcome::Chat)),
        "{notices:?}"
    );
    assert_eq!(count.get(), 0, "nothing was made that the sheet knows of");
}

#[gpui_kit::test]
fn a_one_record_sheet_says_the_records_are_read_again(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    let window = opened.window;
    let runtime = opened
        .services
        .meta
        .read_with(cx, |meta, _| meta.runtime_name().to_owned());
    assert_eq!(
        text(cx, window, CALL_READ_AGAIN_ID).as_deref(),
        Some(READ_AGAIN_TEXT)
    );
    assert_eq!(
        text(cx, window, CALL_SHEET_TITLE_ID).as_deref(),
        Some("Triage triage")
    );
    assert_eq!(
        text(cx, window, CALL_ON_ID).as_deref(),
        Some("On Issues 42")
    );
    assert_eq!(
        text(cx, window, CALL_REPOSITORY_ID).as_deref(),
        Some("Runs in a repository the daemon chose.")
    );
    assert_eq!(
        text(cx, window, CALL_RECORDS_ID).as_deref(),
        Some("1 record goes to the agent.")
    );
    assert_eq!(
        text(cx, window, CALL_START_TEXT_ID),
        Some(start_text(OperationOutcome::Chat, &runtime))
    );
    assert_eq!(
        text(cx, window, message_line_id(0)).as_deref(),
        Some("Triage this issue")
    );
    assert!(!drawn(cx, window, CALL_LEFT_OUT_ID));
    assert!(!drawn(cx, window, CALL_FILE_ID));
    assert!(!drawn(cx, window, CALL_HIDDEN_ID));
}

#[gpui_kit::test]
fn a_preview_says_what_was_left_out_and_where_the_records_go(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.answer_preview(Ok(preview(2000, 3, true)));
    open_sheet(cx, &opened, request());
    let window = opened.window;
    assert_eq!(
        text(cx, window, CALL_RECORDS_ID).as_deref(),
        Some("2000 records go to the agent.")
    );
    assert_eq!(
        text(cx, window, CALL_LEFT_OUT_ID).as_deref(),
        Some("3 more are left out; the message says why.")
    );
    assert_eq!(text(cx, window, CALL_FILE_ID).as_deref(), Some(FILE_TEXT));
    assert!(start_on(cx, &opened));
}

#[gpui_kit::test]
fn a_repository_s_name_is_shown_on_one_clean_line(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![triage()]);
    let opened = open_shell(cx, fake, |model| {
        model.apply(Action::RepoAdded(repo_at("/work/octo/be\u{202e}ta", 1)));
    });
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert_eq!(
        text(cx, opened.window, CALL_REPOSITORY_ID).as_deref(),
        Some("Runs in be ta.")
    );
}

#[gpui_kit::test]
fn a_reconnect_withholds_start_until_the_connect_read_answers(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    assert!(start_on(cx, &opened));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(said(cx, &opened).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert!(!start_on(cx, &opened));
    opened.fake.hold_answers();
    answer_connect(&opened.fake, vec![triage()]);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    assert!(!start_on(cx, &opened), "the connect's read is out");
    opened.fake.release();
    frame(cx, opened.window);
    assert!(start_on(cx, &opened));
    assert_eq!(said(cx, &opened), None);
}

/// A read answered after the drop leaves the list known and current: the link alone withholds
/// Start.
#[gpui_kit::test]
fn a_read_answered_after_a_drop_offers_no_start(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    assert!(start_on(cx, &opened));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    let read = OperationsRead {
        number: 50,
        operations: Some(vec![triage()]),
        follow_ups: Some(Vec::new()),
        caps: Some(caps(Some(2000), Some(5))),
        calls: None,
        failure: None,
    };
    dispatch(cx, &opened, Action::feature(OperationsAction::Read(read)));
    assert!(opened.services.plugins().read_with(cx, |plugins, _| {
        let operations = plugins.operations();
        operations.known() && operations.operations_current()
    }));
    assert_eq!(said(cx, &opened).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert!(!start_on(cx, &opened));
}

#[gpui_kit::test]
fn a_drop_while_the_list_is_read_says_not_connected(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.hold_answers();
    answer_connect(&fake, vec![triage()]);
    fake.answer_preview(Ok(preview(1, 0, false)));
    let opened = open_shell(cx, fake, |_| {});
    open_sheet(cx, &opened, request());
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    let reading = opened
        .services
        .plugins()
        .read_with(cx, |plugins, _| plugins.operations().reading());
    assert!(reading, "the read given up is still counted as out");
    assert_eq!(said(cx, &opened).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert!(!start_on(cx, &opened));
}

#[gpui_kit::test]
fn a_sheet_opened_on_a_stale_list_waits_for_the_read(cx: &mut TestAppContext) {
    let opened = open(cx);
    answer_re_read(&opened.fake, vec![triage()]);
    dispatch(cx, &opened, updated(1));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert_eq!(
        text(cx, opened.window, CALL_RECORDS_ID).as_deref(),
        Some("1 record goes to the agent."),
        "the preview answered"
    );
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    assert!(!start_on(cx, &opened), "the list is not current");
    advance(cx, &opened, REREAD_GAP);
    assert!(start_on(cx, &opened), "the re-read answered");
    assert_eq!(said(cx, &opened), None);
}

#[gpui_kit::test]
fn a_monitor_s_change_leaves_start_on(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    answer_re_read(&opened.fake, vec![triage()]);
    assert!(start_on(cx, &opened));
    dispatch(
        cx,
        &opened,
        event(1, EventKind::MonitorUpdated(monitor("m1"))),
    );
    let mut ended = call(1, CallState::NotRun, automatic(1));
    ended.operation_id = "triage".into();
    dispatch(
        cx,
        &opened,
        event(2, EventKind::OperationCallUpdated(ended)),
    );
    assert!(start_on(cx, &opened), "the operations stay current");
    advance(cx, &opened, REREAD_GAP);
    assert!(start_on(cx, &opened));
    assert_eq!(said(cx, &opened), None);
}

#[gpui_kit::test]
fn an_event_withholds_start_until_the_list_is_read_again(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    answer_re_read(&opened.fake, vec![triage()]);
    assert!(start_on(cx, &opened));
    dispatch(cx, &opened, updated(1));
    assert!(!start_on(cx, &opened));
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    advance(cx, &opened, REREAD_GAP);
    assert!(
        start_on(cx, &opened),
        "the re-read answered the same operation"
    );
    assert_eq!(said(cx, &opened), None);
}

#[gpui_kit::test]
fn a_read_begun_before_the_event_never_offers_start(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    answer_re_read(&opened.fake, vec![triage()]);
    answer_re_read(&opened.fake, vec![triage()]);
    assert!(start_on(cx, &opened));
    opened.fake.hold_answers();
    dispatch(cx, &opened, updated(1));
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(operation_reads(&opened.fake), 2, "a re-read is out");
    dispatch(cx, &opened, updated(2));
    opened.fake.release();
    frame(cx, opened.window);
    assert!(
        !start_on(cx, &opened),
        "a read begun before the event answers"
    );
    assert_eq!(said(cx, &opened).as_deref(), Some(LOADING_TEXT));
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(operation_reads(&opened.fake), 3);
    assert!(
        start_on(cx, &opened),
        "the read the event asked for answered"
    );
}

#[gpui_kit::test]
fn a_failed_re_read_says_why_and_reads_again(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    opened.fake.answer_operations(Err(FakeOperations::api_error(
        500,
        "internal",
        STORE_SENTENCE,
    )));
    opened.fake.answer_follow_ups(Ok(Vec::new()));
    opened.fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    answer_re_read(&opened.fake, vec![triage()]);
    assert!(start_on(cx, &opened));
    dispatch(cx, &opened, updated(1));
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(
        said(cx, &opened),
        Some(format!(
            "Prompt-based operations could not be read: {STORE_SENTENCE}"
        ))
    );
    assert!(drawn(cx, opened.window, CALL_TRY_AGAIN_ID));
    assert!(!start_on(cx, &opened));
    let reads = operation_reads(&opened.fake);
    click(cx, opened.window, CALL_TRY_AGAIN_ID);
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(operation_reads(&opened.fake), reads + 1, "read again");
    assert_eq!(previews(&opened.fake).len(), 1, "the preview stands");
    assert!(start_on(cx, &opened));
}

#[gpui_kit::test]
fn an_edited_operation_withholds_start_until_read_again(cx: &mut TestAppContext) {
    let opened = open_previewed(cx);
    assert!(start_on(cx, &opened));
    let mut edited = triage();
    edited.label = "Triage again".into();
    edited.prompt = "Triage this issue again".into();
    let upserted = OperationsAction::Upserted(edited.clone());
    dispatch(cx, &opened, Action::feature(upserted));
    assert!(!start_on(cx, &opened));
    assert_eq!(said(cx, &opened).as_deref(), Some(OPERATION_CHANGED_TEXT));
    assert_eq!(
        text(cx, opened.window, CALL_SHEET_TITLE_ID).as_deref(),
        Some("Triage again"),
        "the title follows the operation"
    );
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    click(cx, opened.window, CALL_TRY_AGAIN_ID);
    assert_eq!(previews(&opened.fake).len(), 2);
    assert!(start_on(cx, &opened), "the new message offers Start");
    assert_eq!(said(cx, &opened), None);

    let removed = OperationsAction::Removed("triage".into());
    dispatch(cx, &opened, Action::feature(removed));
    assert!(!start_on(cx, &opened));
    assert_eq!(said(cx, &opened).as_deref(), Some(OPERATION_GONE_TEXT));
    assert!(!drawn(cx, opened.window, CALL_TRY_AGAIN_ID));
    // For good: its coming back offers nothing.
    let upserted = OperationsAction::Upserted(edited);
    dispatch(cx, &opened, Action::feature(upserted));
    assert!(!start_on(cx, &opened));
    assert_eq!(said(cx, &opened).as_deref(), Some(OPERATION_GONE_TEXT));
}

#[gpui_kit::test]
fn a_hidden_character_withholds_start(cx: &mut TestAppContext) {
    let opened = open(cx);
    let mut hidden = preview(1, 0, false);
    hidden.message = "Triage\u{202e} this issue".into();
    opened.fake.answer_preview(Ok(hidden));
    open_sheet(cx, &opened, request());
    assert_eq!(
        text(cx, opened.window, CALL_HIDDEN_ID).as_deref(),
        Some(HIDDEN_MESSAGE_TEXT)
    );
    assert!(drawn(cx, opened.window, CALL_START_ID));
    assert!(!start_on(cx, &opened));
}

#[gpui_kit::test]
fn a_long_message_is_drawn_whole(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let mut long = preview(1, 0, false);
    // Its second line is too long for the box, and its third is blank.
    let wide = "a word that goes on ".repeat(40);
    long.message = (1..=5000)
        .map(|n| match n {
            2 => wide.clone(),
            3 => String::new(),
            _ => format!("line {n}"),
        })
        .collect::<Vec<_>>()
        .join("\n");
    opened.fake.answer_preview(Ok(long));
    open_sheet(cx, &opened, request());
    assert_eq!(
        text(cx, window, message_line_id(0)).as_deref(),
        Some("line 1")
    );
    let one = bounds_of(cx, window, message_line_id(0));
    let wrapped = bounds_of(cx, window, message_line_id(1));
    let after_blank = bounds_of(cx, window, message_line_id(3));
    let the_box = bounds_of(cx, window, CALL_MESSAGE_ID);
    assert!(
        wrapped.size.height > one.size.height && wrapped.right() <= the_box.right(),
        "the long line wraps inside the box: {wrapped:?} in {the_box:?}"
    );
    assert!(
        after_blank.top() - wrapped.bottom() >= one.size.height,
        "the blank line keeps its place: {wrapped:?} then {after_blank:?}"
    );
    assert!(
        !drawn(cx, window, message_line_id(4999)),
        "only the lines in view are drawn"
    );
    assert_eq!(
        bounds_of(cx, window, CALL_MESSAGE_ID).size.height,
        px(1600. * 0.45),
        "the box is as tall as 45% of the window"
    );
    assert!(
        tab_to(cx, window, CALL_MESSAGE_ID),
        "the box takes the keyboard"
    );
    press(cx, window, "end");
    assert_eq!(
        text(cx, window, message_line_id(4999)).as_deref(),
        Some("line 5000")
    );
    press(cx, window, "home");
    assert!(drawn(cx, window, message_line_id(0)), "Home goes back");
    let surface = bounds_of(cx, window, "surface");
    let cancel = bounds_of(cx, window, CALL_CANCEL_ID);
    assert!(
        cancel.bottom() <= surface.bottom(),
        "Cancel is in the dialog: {cancel:?} in {surface:?}"
    );
}

/// In a window too short for the whole sheet, the message's box gives way: it is shorter than
/// its share of the window, and Cancel and Start stay in the dialog.
#[gpui_kit::test]
fn in_a_short_window_the_message_gives_way(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_connect(&fake, vec![triage()]);
    let height = 360.;
    let opened = open_shell_sized(cx, fake, |_| {}, (1200., height));
    let window = opened.window;
    let mut long = preview(1, 0, false);
    long.message = (1..=200)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    opened.fake.answer_preview(Ok(long));
    open_sheet(cx, &opened, request());
    let the_box = bounds_of(cx, window, CALL_MESSAGE_ID);
    assert!(
        the_box.size.height < px(height * 0.45),
        "the box gave way: {the_box:?}"
    );
    let surface = bounds_of(cx, window, "surface");
    for id in [CALL_CANCEL_ID, CALL_START_ID] {
        let button = bounds_of(cx, window, id);
        assert!(
            button.bottom() <= surface.bottom(),
            "{id} is in the dialog: {button:?} in {surface:?}"
        );
    }
}

#[gpui_kit::test]
fn escape_closes_and_the_keyboard_is_never_lost(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.answer_preview(Err(FakeOperations::api_error(
        422,
        "unknown_placeholder",
        NO_FIELD,
    )));
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert!(tab_to(cx, window, CALL_TRY_AGAIN_ID));
    opened.fake.hold_answers();
    press(cx, window, "space");
    assert!(!drawn(cx, window, CALL_TRY_AGAIN_ID));
    opened.fake.release();
    frame(cx, window);
    assert!(start_on(cx, &opened), "the preview answered");
    press(cx, window, "escape");
    assert!(!drawn(cx, window, CALL_SHEET_ID), "Escape closes the sheet");
    assert_eq!(starts(&opened.fake), [], "and starts nothing");
}

/// Enter closes the sheet wherever the keyboard is in it, Start excepted, and does nothing
/// else: not on `Try again`, not on the message's box.
#[gpui_kit::test]
fn enter_closes_the_sheet_and_does_nothing_else(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    opened.fake.answer_preview(Err(FakeOperations::api_error(
        422,
        "unknown_placeholder",
        NO_FIELD,
    )));
    open_sheet(cx, &opened, request());
    assert!(tab_to(cx, window, CALL_TRY_AGAIN_ID));
    press(cx, window, "enter");
    assert!(
        !drawn(cx, window, CALL_SHEET_ID),
        "Enter on Try again closes the sheet"
    );
    assert_eq!(previews(&opened.fake).len(), 1, "and reads nothing again");
    opened.fake.answer_preview(Ok(preview(1, 0, false)));
    open_sheet(cx, &opened, request());
    assert!(tab_to(cx, window, CALL_MESSAGE_ID));
    press(cx, window, "enter");
    assert!(
        !drawn(cx, window, CALL_SHEET_ID),
        "Enter on the message's box closes the sheet"
    );
    assert_eq!(starts(&opened.fake), [], "and starts nothing");
}

/// Every `.rs` file under `dir`, at any depth.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut files = Vec::new();
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("an entry of {}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files
}

/// The text of the file at `path`; a file that is not there fails.
fn read_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The `src` folder of each crate `part` names under every folder of
/// `parent` (from the repository's folder), found by listing, so a crate
/// added or moved later is read too; at least `fewest` of them.
fn listed_sources(parent: &str, part: &str, fewest: usize) -> Vec<PathBuf> {
    let folder = helmsmith_test_support::repo_root().join(parent);
    let mut found: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("{parent}: {e}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("an entry of {parent}: {e}"))
                .path()
                .join(part)
        })
        .filter(|src| src.is_dir())
        .collect();
    found.sort();
    assert!(
        found.len() >= fewest,
        "{} crates were found under {parent}, fewer than {fewest}",
        found.len()
    );
    found
}

#[test]
fn only_the_call_sheet_starts_a_call() {
    let src = helmsmith_test_support::repo_root().join("crates/features/operations/desktop/src");
    let mut starters: Vec<String> = rust_files(&src)
        .into_iter()
        .filter(|path| read_text(path).contains("start_call("))
        .filter_map(|path| {
            path.strip_prefix(&src)
                .ok()
                .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    starters.sort();
    assert_eq!(starters, ["link/operations.rs", "views/call_sheet.rs"]);
    // The desktop client's crates, found by listing `crates/clients/desktop`,
    // start no call: the shell, whose views the features' views are drawn
    // in, and the app, which builds every view, among them.
    let root = helmsmith_test_support::repo_root();
    let shell = root.join("crates/clients/desktop/shell/src");
    let app = root.join("crates/clients/desktop/app/src");
    let client_files: Vec<PathBuf> = listed_sources("crates/clients/desktop", "src", 6)
        .iter()
        .flat_map(|src| rust_files(src))
        .collect();
    assert!(
        client_files.contains(&shell.join("lib.rs"))
            && client_files.contains(&app.join("register.rs")),
        "the shell's and the app's sources were not found under crates/clients/desktop"
    );
    // Each other feature's desktop crate, found by listing `crates/features`,
    // starts no call: the operations' own is read above.
    let feature_files: Vec<PathBuf> = listed_sources("crates/features", "desktop/src", 13)
        .iter()
        .filter(|dir| **dir != src)
        .flat_map(|src| rust_files(src))
        .collect();
    // When this was written it read 208 files besides the operations' own.
    let read = client_files.len() + feature_files.len();
    println!("the call guard read {read} files");
    assert!(read > 150, "{read} files were read, not more than 150");
    let starters: Vec<String> = client_files
        .iter()
        .chain(&feature_files)
        .filter(|path| read_text(path).contains("start_call("))
        .map(|path| {
            path.strip_prefix(root)
                .unwrap_or(path)
                .display()
                .to_string()
        })
        .collect();
    assert_eq!(
        starters,
        Vec::<String>::new(),
        "a desktop client's or another feature's crate starts a call"
    );
    // The files of prompt-based operations name no approval.
    let plugins = helmsmith_test_support::repo_root().join("crates/features/plugins/desktop/src");
    let monitors = helmsmith_test_support::repo_root().join("crates/features/monitors/desktop/src");
    let model = helmsmith_test_support::repo_root().join("crates/features/operations/model/src");
    let mut lines = 0usize;
    for (dir, file) in [
        (&model, "call_vm.rs"),
        (&src, "link/operations.rs"),
        (&model, "on_alert_vm.rs"),
        (&model, "operation_form_vm.rs"),
        (&model, "operations.rs"),
        (&model, "operations_vm.rs"),
        (&monitors, "views/alerts.rs"),
        (&monitors, "views/alerts/buttons.rs"),
        (&src, "views/call_sheet.rs"),
        (&src, "views/on_alert_sheet.rs"),
        (&src, "views/operation_buttons.rs"),
        (&src, "views/operation_buttons/alerts.rs"),
        (&src, "views/operation_buttons/record.rs"),
        (&src, "views/operation_sheet.rs"),
        (&src, "views/operations_watch.rs"),
        (&src, "views/settings/operation_caps.rs"),
        (&src, "views/settings/operations.rs"),
        (&shell, "views/sheet_menu.rs"),
        (&plugins, "views/tool_view.rs"),
    ] {
        let text = read_text(&dir.join(file)).to_lowercase();
        assert!(!text.contains("approve"), "{file} names an approval");
        lines += text.lines().count();
    }
    println!("the approval guard read {lines} lines");
    // When this was written the files held 9,285 lines.
    assert!(
        lines > 5_000,
        "the named files hold {lines} lines, not more than 5000"
    );
}
