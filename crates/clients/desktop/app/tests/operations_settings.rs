//! Headless checks of Settings' Prompt-based operations section: its first
//! line names the runtime; one row per operation in the daemon's order, a
//! person's own with `Edit…` and `Delete…` and a plugin's with neither; while
//! the list is not known it says why (not connected, loading, or unreadable
//! with `Try again`) and never that there is none; `Delete…` asks first, and
//! a refusal or a silence is said on the row; a delete after a drop says the
//! daemon is not connected and sends nothing, and a drop during a delete says
//! to look; `Edit…` opens the editor with the operation. The section fits the
//! room every Settings test window gives it.
//!
//! Every shell here is offline, its operation commands a [`FakeOperations`]
//! (or none at all); a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::intents::FakeIntents;
use common::operations::{caps, operation, plugin_operation, FakeOperations, OpCommand};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, Pixels, TestAppContext, WindowHandle};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::link::OperationCommands;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::operations::OperationsModel;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::table_vm::LOADING_TEXT;
use helmsmith_desktop_app::app::view_models::{SettingsSection, NOT_CONNECTED_TEXT};
use helmsmith_desktop_app::app::views::input_form::form_control_id;
use helmsmith_desktop_app::app::views::operation_sheet::{
    OPERATION_SHEET_ID, OPERATION_SHEET_TITLE_ID, OP_SAVE_ID,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::settings::{
    operation_delete_id, operation_edit_id, operation_failure_id, operation_row_id, section_id,
    OPERATIONS_LINE_ID, OPERATIONS_NOTE_ID, OPERATIONS_TRY_AGAIN_ID, OPERATION_DELETE_CANCEL_ID,
    OPERATION_DELETE_CONFIRM_ID, OPERATION_DELETE_TEXT_ID, OPERATION_DELETE_TITLE_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::prompt_operation::{OperationScope, PromptOperation};

/// The height every Settings test window gives the Prompt-based operations section beyond what it gave
/// before. A section taller than this pushes a control out of some window: grow this and every Settings
/// test window by the same height.
const OPERATIONS_SECTION_ROOM: f32 = 600.;

const TIMEOUT: Duration = Duration::from_secs(5);

/// The daemon's sentence for an operation a monitor runs.
const IN_USE: &str = "a monitor runs this operation when it alerts: take it off that monitor first";

/// The daemon's fixed sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";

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

/// The top of the element `id`, when it is drawn.
fn top(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<Pixels> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).map(|element| element.bounds().top())
    })
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
}

/// An offline shell, connected when `connected`, whose operation commands
/// are `fake` (none at all for `None`) and whose runtime is `build box`, with
/// GitHub's plugin held and Settings shown, in a window as tall as the
/// Settings windows with the section's room, the caps group's, the room the
/// Program menu and the Agent programs group take and agy's shared sign-in
/// sentence's; the agent defaults are left unread.
fn open(cx: &mut TestAppContext, fake: Option<&FakeOperations>, connected: bool) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        operation_commands: fake.map(|fake| Rc::new(fake.clone()) as Rc<dyn OperationCommands>),
        intent_commands: Some(Rc::new(FakeIntents::default())),
        command_timeout: Some(TIMEOUT),
        runtime_name: Some("build box".to_owned()),
        actions: vec![Action::feature(PluginsAction::Loaded {
            plugins: vec![github_status()],
            tools: Vec::new(),
        })],
        ..Default::default()
    };
    if connected {
        options
            .model
            .apply(Action::ConnectionChanged(Connection::Connected));
    }
    let (window, shell) = open_shell_options(cx, options, (1200., 7050.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    state.update(cx, |state, cx| state.reveal(RailEntry::Settings, cx));
    frame(cx, window);
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    services.chrome.update(cx, |chrome, cx| {
        chrome.set_settings_section_expanded(SettingsSection::PromptOperations, true, cx)
    });
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
    }
}

/// A fake that answers the connect's reads with `operations`.
fn answering(operations: Vec<PromptOperation>) -> FakeOperations {
    let fake = FakeOperations::default();
    fake.answer_operations(Ok(operations));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    fake
}

/// A person's `triage` over GitHub's issues, and GitHub's own `summarize`
/// over the records of a view.
fn two() -> Vec<PromptOperation> {
    vec![
        operation("triage", OperationScope::Row),
        plugin_operation("github", "summarize", OperationScope::Dataset),
    ]
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn model(cx: &mut TestAppContext, opened: &Opened) -> OperationsModel {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().plugins().read(cx).operations().clone()
    })
}

fn count(fake: &FakeOperations, wanted: &OpCommand) -> usize {
    fake.sent()
        .iter()
        .filter(|command| *command == wanted)
        .count()
}

fn deletes(fake: &FakeOperations) -> Vec<OpCommand> {
    fake.sent()
        .into_iter()
        .filter(|command| matches!(command, OpCommand::Delete(_)))
        .collect()
}

/// `Delete…` on operation `id`'s row, then `Delete` in the question.
fn delete(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str) {
    click(cx, window, operation_delete_id(id));
    click(cx, window, OPERATION_DELETE_CONFIRM_ID);
}

#[gpui_kit::test]
fn the_section_fits_the_room_the_settings_windows_give_it(cx: &mut TestAppContext) {
    let fake = answering(two());
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    assert!(drawn(cx, window, operation_delete_id("triage")));
    fake.answer_delete(Err(FakeOperations::api_error(
        409,
        "operation_in_use",
        IN_USE,
    )));
    delete(cx, window, "triage");
    assert_eq!(
        text(cx, window, operation_failure_id("triage")).as_deref(),
        Some(IN_USE)
    );
    let height = with_window(cx, window, |window, _| {
        window
            .try_find(section_id(SettingsSection::PromptOperations))
            .map(|section| section.bounds().size.height)
    });
    assert!(
        height.is_some_and(|height| height <= Pixels::from(OPERATIONS_SECTION_ROOM)),
        "the section is {height:?}: grow OPERATIONS_SECTION_ROOM and every window by it"
    );
}

#[gpui_kit::test]
fn the_list_shows_a_person_s_with_edit_and_a_plugin_s_without(cx: &mut TestAppContext) {
    let fake = answering(two());
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    assert_eq!(
        text(cx, window, OPERATIONS_LINE_ID).as_deref(),
        Some(
            "The prompt-based operations of the daemon on build box. Make one with New \
             prompt-based operation… on a table."
        )
    );
    assert_eq!(
        text(cx, window, operation_row_id("triage")).as_deref(),
        Some("Triage triage\nIssues in GitHub · One record · Open a chat\nYours")
    );
    assert_eq!(
        text(cx, window, operation_row_id("github:summarize")).as_deref(),
        Some("Triage summarize\nIssues in GitHub · The records of the view · Open a chat\nFrom GitHub")
    );
    // In the daemon's order.
    let first = top(cx, window, operation_row_id("triage"));
    let second = top(cx, window, operation_row_id("github:summarize"));
    assert!(
        first
            .zip(second)
            .is_some_and(|(first, second)| first < second),
        "the rows' order: {first:?}, {second:?}"
    );
    // A person's own can be edited and deleted; a plugin's cannot.
    assert_eq!(
        text(cx, window, operation_edit_id("triage")).as_deref(),
        Some("Edit…")
    );
    assert_eq!(
        text(cx, window, operation_delete_id("triage")).as_deref(),
        Some("Delete…")
    );
    assert!(!drawn(cx, window, operation_edit_id("github:summarize")));
    assert!(!drawn(cx, window, operation_delete_id("github:summarize")));
    assert!(!drawn(cx, window, OPERATIONS_NOTE_ID));
}

/// A plugin's operation whose plugin the model does not hold is from the
/// plugin's id.
#[gpui_kit::test]
fn a_plugin_the_model_does_not_hold_is_named_by_its_id(cx: &mut TestAppContext) {
    let sweep = plugin_operation("tracker", "sweep", OperationScope::Dataset);
    let fake = answering(vec![sweep]);
    let opened = open(cx, Some(&fake), true);
    let row = text(cx, opened.window, operation_row_id("tracker:sweep"));
    assert_eq!(
        row.as_deref().and_then(|row| row.lines().last()),
        Some("From tracker"),
        "the row reads {row:?}"
    );
}

#[gpui_kit::test]
fn the_list_never_says_none_while_it_is_not_known(cx: &mut TestAppContext) {
    // A shell connected with no operation commands.
    let bare = open(cx, None, true);
    assert_eq!(
        text(cx, bare.window, OPERATIONS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );

    // Not connected.
    let fake = FakeOperations::default();
    let opened = open(cx, Some(&fake), false);
    let window = opened.window;
    assert_eq!(
        text(cx, window, OPERATIONS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(!drawn(cx, window, OPERATIONS_TRY_AGAIN_ID));
    // Connected, the read out: loading.
    fake.hold_answers();
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(
        text(cx, window, OPERATIONS_NOTE_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    // The link drops while the read is out: not connected, never loading.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(
        model(cx, &opened).reading(),
        "the read is still held as out"
    );
    assert_eq!(
        text(cx, window, OPERATIONS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    // The reads given up answer late, with nothing queued.
    fake.release();
    frame(cx, window);

    // The next connect's read refused: why, with Try again.
    fake.answer_operations(Err(FakeOperations::api_error(
        500,
        "internal",
        STORE_SENTENCE,
    )));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(
        text(cx, window, OPERATIONS_NOTE_ID),
        Some(format!(
            "Prompt-based operations could not be read: {STORE_SENTENCE}"
        ))
    );
    assert!(!drawn(cx, window, operation_row_id("triage")));
    // Try again reads again; answered with none, the list says so.
    let reads = count(&fake, &OpCommand::Operations);
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    click(cx, window, OPERATIONS_TRY_AGAIN_ID);
    assert_eq!(count(&fake, &OpCommand::Operations), reads + 1);
    assert_eq!(
        text(cx, window, OPERATIONS_NOTE_ID).as_deref(),
        Some("No prompt-based operations yet.")
    );
    assert!(!drawn(cx, window, OPERATIONS_TRY_AGAIN_ID));
}

#[gpui_kit::test]
fn delete_asks_first_and_a_refusal_is_said_on_the_row(cx: &mut TestAppContext) {
    let mut operations = two();
    operations.insert(1, operation("review", OperationScope::Selection));
    let fake = answering(operations);
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    // The question, and Cancel sends nothing.
    click(cx, window, operation_delete_id("triage"));
    assert_eq!(
        text(cx, window, OPERATION_DELETE_TITLE_ID).as_deref(),
        Some("Delete this prompt-based operation?")
    );
    assert_eq!(
        text(cx, window, OPERATION_DELETE_TEXT_ID).as_deref(),
        Some("It is removed from the daemon on build box. This cannot be undone.")
    );
    click(cx, window, OPERATION_DELETE_CANCEL_ID);
    assert!(deletes(&fake).is_empty());
    // Delete: one delete; its refusal is said on the row as the daemon said it.
    fake.answer_delete(Err(FakeOperations::api_error(
        409,
        "operation_in_use",
        IN_USE,
    )));
    delete(cx, window, "triage");
    assert_eq!(deletes(&fake), [OpCommand::Delete("triage".into())]);
    assert_eq!(
        text(cx, window, operation_failure_id("triage")).as_deref(),
        Some(IN_USE)
    );
    assert!(model(cx, &opened).operation("triage").is_some());
    // Answered: the row goes, and its line with it.
    fake.answer_delete(Ok(()));
    delete(cx, window, "triage");
    assert!(model(cx, &opened).operation("triage").is_none());
    assert!(!drawn(cx, window, operation_row_id("triage")));
    assert!(!drawn(cx, window, operation_failure_id("triage")));
    // No answer: the row says to look, and the list is read again.
    fake.hold_answers();
    delete(cx, window, "review");
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, operation_failure_id("review")).as_deref(),
        Some("The daemon did not answer in time. Look at the list to see whether the operation was deleted.")
    );
    assert!(!model(cx, &opened).operations_current());
}

#[gpui_kit::test]
fn edit_opens_the_sheet_with_the_operation(cx: &mut TestAppContext) {
    let fake = answering(two());
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    click(cx, window, operation_edit_id("triage"));
    assert_eq!(
        text(cx, window, OPERATION_SHEET_TITLE_ID).as_deref(),
        Some("Edit prompt-based operation")
    );
    let typed = with_window(cx, window, |window, _| {
        window
            .try_find(form_control_id("label"))
            .and_then(|element| element.value().map(str::to_owned))
    });
    assert_eq!(typed.as_deref(), Some("Triage triage"));
    // Save changes sends the stored operation as an update.
    let stored = operation("triage", OperationScope::Row);
    fake.answer_operation(Ok(stored.clone()));
    click(cx, window, OP_SAVE_ID);
    let updates: Vec<OpCommand> = fake
        .sent()
        .into_iter()
        .filter(|command| matches!(command, OpCommand::Update { .. }))
        .collect();
    assert_eq!(updates.len(), 1, "{updates:?}");
    match &updates[0] {
        OpCommand::Update { id, new } => {
            assert_eq!(id, "triage");
            assert_eq!(new.label, stored.label);
            assert_eq!(new.prompt, stored.prompt);
            assert_eq!(new.applies_to, stored.applies_to);
            assert_eq!(new.outcome, stored.outcome);
        }
        other => panic!("not an update: {other:?}"),
    }
    assert!(!drawn(cx, window, OPERATION_SHEET_ID));
}

/// A loaded list stays after a drop; a delete pressed then says so on the row and sends nothing.
#[gpui_kit::test]
fn a_delete_after_a_drop_says_not_connected(cx: &mut TestAppContext) {
    let fake = answering(two());
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(
        drawn(cx, window, operation_row_id("triage")),
        "the list stays"
    );
    delete(cx, window, "triage");
    assert_eq!(
        text(cx, window, operation_failure_id("triage")).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(deletes(&fake).is_empty());
}

/// A drop while a delete is out ends its wait at once: the row says to look, and the list is
/// read again.
#[gpui_kit::test]
fn a_drop_during_a_delete_says_to_look(cx: &mut TestAppContext) {
    let fake = answering(two());
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    delete(cx, window, "triage");
    assert_eq!(deletes(&fake).len(), 1);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        text(cx, window, operation_failure_id("triage")).as_deref(),
        Some("The daemon did not answer in time. Look at the list to see whether the operation was deleted.")
    );
    assert!(!model(cx, &opened).operations_current());
    assert_eq!(deletes(&fake).len(), 1, "nothing is sent again");
}
