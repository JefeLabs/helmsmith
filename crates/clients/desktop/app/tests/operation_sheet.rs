//! Headless checks of the editor of a prompt-based operation, opened from a
//! table or on a stored one: it opens on the table's resource with the Label
//! box focused; Save checks the two boxes first and sends one create at a
//! time; a refusal is shown as the daemon gave it and keeps what was typed and
//! chosen; a create that got no answer, or whose connection dropped, says to
//! look in Settings, never creates again, and has the operations read once
//! more; an update that got no answer may be sent again; an edit keeps
//! offering the program it stored; `Insert a field` puts a placeholder at the
//! prompt's caret, the count for a scope over many records; while `Make an
//! intent` is chosen the outcome says what a monitor's run of it does, and
//! nothing offers to turn automatic intents on or off; the model and thinking
//! menus wait for a program; Enter saves nothing, and a save that is out
//! cannot be closed; a save answered under another dialog closes neither; a
//! menu's button never reads empty; Save names a new operation or its
//! changes; a plugin the model does not hold is named by its id; an outside
//! click closes nothing; a Save after a drop says the daemon is not connected.
//!
//! Every shell here is offline and connected, its operation commands a
//! [`FakeOperations`] that answered the connect's reads; a wait is the test
//! executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::operations::{
    github_issue_resource, operation, repo_at, repo_id, FakeOperations, OpCommand,
};
use common::programs::{entry_of, programs_with_models};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::label::Label;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Role, TestAppContext,
    WindowHandle,
};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::chat_vm::{program_effort_menu, program_model_menu};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::operation_form_vm::{
    draft_from_operation, draft_from_table, OperationDraft, CHOOSE_PROGRAM_TEXT, INTENT_MODEL_TEXT,
    INTENT_MONITOR_TEXT, NEW_TITLE, RECORD_CAP_CHOICES, RECORD_CAP_HELP, REPOSITORY_DEFAULT_LABEL,
    REPOSITORY_GONE_LABEL, SAVE_SILENT_TEXT,
};
use helmsmith_desktop_app::app::operations::OperationsModel;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::sheet_vm::CLOSE_LABEL;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellServices;
use helmsmith_desktop_app::app::view_models::NOT_CONNECTED_TEXT;
use helmsmith_desktop_app::app::views::input_form::{form_control_id, form_problem_id};
use helmsmith_desktop_app::app::views::operation_sheet::{
    self, op_choice_id, OPERATION_SHEET_ID, OPERATION_SHEET_TITLE_ID, OP_APPLIES_TO_ID,
    OP_CANCEL_ID, OP_INSERT_ID, OP_INTENT_MONITOR_ID, OP_INTENT_NOTE_ID, OP_MODEL_ID,
    OP_OUTCOME_ID, OP_PROGRAM_HELP_ID, OP_PROGRAM_ID, OP_RECORD_CAP_HELP_ID, OP_RECORD_CAP_ID,
    OP_REPOSITORY_ID, OP_SAID_ID, OP_SAVE_ID, OP_SCOPE_ID, OP_THINKING_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::prompt_operation::{
    CapSetting, NewPromptOperation, OperationAppliesTo, OperationOutcome, OperationScope,
    OperationTarget,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// The daemon's sentence for a count in a prompt on one record.
const COUNT_REFUSAL: &str = "the prompt names {count}, but an operation on one record has no count";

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

/// Replaces what the box `id` holds with `typed`: a click gives it the focus,
/// select-all and the typing replace the text a box started with.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.press("secondary-a", cx);
        window.input(typed, cx);
    });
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

/// What the box `id` holds.
fn value(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> String {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().map(str::to_owned))
            .unwrap_or_default()
    })
}

/// What the Prompt box holds: the value of the area inside the group named
/// by its label.
fn prompt(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    with_window(cx, window, |window, _| {
        window
            .within(form_control_id("prompt"))
            .elements()
            .into_iter()
            .find_map(|element| element.value().map(str::to_owned))
            .unwrap_or_default()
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

/// Chooses entry `index` of the sheet's menu `menu`.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, menu: &'static str, index: usize) {
    click(cx, window, menu);
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(op_choice_id(menu, index), cx)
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
                open.try_find(op_choice_id(menu, index))
                    .map(|entry| entry.label().unwrap_or_default().to_owned())
            })
            .collect()
    });
    press(cx, window, "escape");
    texts
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    services: ShellServices,
    fake: FakeOperations,
}

/// A connected offline shell whose operation commands are a fake that
/// answered the connect's reads (two operations, the caps 2000 and 5), with
/// GitHub's plugin and the programs status (Claude Code listing its models
/// and every thinking level) held, in a window tall enough for the whole
/// sheet.
fn open(cx: &mut TestAppContext) -> Opened {
    open_with(cx, |_| {})
}

/// [`open`], its model then given to `prepare`.
fn open_with(cx: &mut TestAppContext, prepare: impl FnOnce(&mut ShellModel)) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = FakeOperations::default();
    fake.answer_connect();
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        actions: vec![Action::feature(PluginsAction::Loaded {
            plugins: vec![github_status()],
            tools: Vec::new(),
        })],
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    options
        .model
        .apply(Action::ProgramsLoaded(programs_with_models()));
    prepare(&mut options.model);
    let (window, shell) = open_shell_options(cx, options, (1200., 1600.));
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        services,
        fake,
    }
}

/// The repositories `alpha` (1) and `beta` (2), as a connect's snapshot gives them.
fn two_repos(model: &mut ShellModel) {
    model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: vec![repo_at("/work/alpha", 1), repo_at("/work/beta", 2)],
        latest_seq: 1,
    });
}

/// The draft of a new operation from GitHub's issues table.
fn issue_draft() -> OperationDraft {
    draft_from_table("github", &github_issue_resource())
}

fn open_sheet(cx: &mut TestAppContext, opened: &Opened, draft: OperationDraft) {
    let services = opened.services.clone();
    with_window(cx, opened.window, |window, cx| {
        operation_sheet::open(services, draft, window, cx)
    });
    frame(cx, opened.window);
}

/// Types a label and a prompt into the sheet's two boxes.
fn fill(cx: &mut TestAppContext, window: WindowHandle<Root>, label: &str, prompt: &str) {
    type_into(cx, window, form_control_id("label"), label);
    type_into(cx, window, form_control_id("prompt"), prompt);
}

fn creates(fake: &FakeOperations) -> Vec<NewPromptOperation> {
    fake.sent()
        .into_iter()
        .filter_map(|command| match command {
            OpCommand::Create(new) => Some(new),
            _ => None,
        })
        .collect()
}

/// The ids of the updates sent.
fn updates(fake: &FakeOperations) -> Vec<String> {
    fake.sent()
        .into_iter()
        .filter_map(|command| match command {
            OpCommand::Update { id, .. } => Some(id),
            _ => None,
        })
        .collect()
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

/// GitHub's issue as an operation's target.
fn issues() -> OperationTarget {
    OperationTarget::Resource {
        plugin_id: "github".into(),
        resource: "issue".into(),
    }
}

#[gpui_kit::test]
fn a_table_s_sheet_opens_with_its_resource_and_fields(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    assert_eq!(
        text(cx, window, OP_APPLIES_TO_ID).as_deref(),
        Some("Issues in GitHub")
    );
    assert_eq!(
        text(cx, window, OPERATION_SHEET_TITLE_ID).as_deref(),
        Some(NEW_TITLE)
    );
    // The Label box has the focus.
    assert!(with_window(cx, window, |window, _| {
        window.find(form_control_id("label")).focused() == Some(true)
    }));
    // Applies to offers the resource, then its shape.
    assert_eq!(
        entries(cx, window, OP_APPLIES_TO_ID),
        ["Issues in GitHub", "Every ticket"]
    );
    // The insert menu lists the record's placeholders.
    let offered = entries(cx, window, OP_INSERT_ID);
    assert_eq!(
        offered.get(..2),
        Some(&["Id {row.id}".to_owned(), "Title {row.title}".to_owned()][..]),
        "{offered:?}"
    );
    // The other choices start as a new operation's.
    for (id, shown) in [
        (OP_SCOPE_ID, "One record"),
        (OP_OUTCOME_ID, "Open a chat"),
        (OP_REPOSITORY_ID, REPOSITORY_DEFAULT_LABEL),
        (OP_PROGRAM_ID, "Default"),
        (OP_RECORD_CAP_ID, "Default (2000)"),
        (OP_RECORD_CAP_HELP_ID, RECORD_CAP_HELP),
    ] {
        assert_eq!(text(cx, window, id).as_deref(), Some(shown), "{id}");
    }
}

#[gpui_kit::test]
fn save_checks_first_and_sends_one_create(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    // Both boxes empty: each problem under its box, nothing sent.
    click(cx, window, OP_SAVE_ID);
    assert_eq!(
        text(cx, window, form_problem_id("label")).as_deref(),
        Some("Label is required.")
    );
    assert_eq!(
        text(cx, window, form_problem_id("prompt")).as_deref(),
        Some("Prompt is required.")
    );
    assert!(creates(&opened.fake).is_empty());

    let mut saved = operation("op9", OperationScope::Row);
    saved.label = "Triage this issue".into();
    opened.fake.answer_operation(Ok(saved));
    opened.fake.hold_answers();
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    // Save twice quickly: one create.
    with_window(cx, window, |window, cx| {
        window.click(OP_SAVE_ID, cx);
        window.click(OP_SAVE_ID, cx);
    });
    frame(cx, window);
    assert_eq!(
        creates(&opened.fake),
        [NewPromptOperation {
            label: "Triage this issue".into(),
            applies_to: OperationAppliesTo {
                target: issues(),
                scope: OperationScope::Row,
            },
            prompt: "Look at {row.title}".into(),
            outcome: OperationOutcome::Chat,
            repository: None,
            program: None,
            model: None,
            effort: None,
            record_cap: CapSetting::Default,
        }]
    );
    assert!(
        !enabled(cx, window, OP_SAVE_ID),
        "Save is off while it is out"
    );
    // The answer closes the sheet, goes to the model and is said.
    opened.fake.release();
    frame(cx, window);
    assert!(!drawn(cx, window, OPERATION_SHEET_ID));
    assert!(model(cx, &opened).operation("op9").is_some());
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Saved the prompt-based operation Triage this issue.")
    );
    assert_eq!(creates(&opened.fake).len(), 1);
}

#[gpui_kit::test]
fn a_box_of_spaces_only_is_required_and_nothing_is_sent(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    // A label of spaces: its problem under it, nothing sent, Save still on.
    fill(cx, window, "   ", "Look at {row.title}");
    click(cx, window, OP_SAVE_ID);
    assert_eq!(
        text(cx, window, form_problem_id("label")).as_deref(),
        Some("Label is required.")
    );
    assert!(!drawn(cx, window, form_problem_id("prompt")));
    assert!(creates(&opened.fake).is_empty());
    assert!(enabled(cx, window, OP_SAVE_ID));
    // A prompt of spaces and line breaks: the same under the prompt.
    fill(cx, window, "Triage this issue", " \n  ");
    click(cx, window, OP_SAVE_ID);
    assert_eq!(
        text(cx, window, form_problem_id("prompt")).as_deref(),
        Some("Prompt is required.")
    );
    assert!(creates(&opened.fake).is_empty());
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
}

#[gpui_kit::test]
fn one_press_says_every_box_that_is_required(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    // The Label empty and the Prompt of spaces only: both said at once.
    type_into(cx, window, form_control_id("prompt"), "  ");
    click(cx, window, OP_SAVE_ID);
    assert_eq!(
        text(cx, window, form_problem_id("label")).as_deref(),
        Some("Label is required.")
    );
    assert_eq!(
        text(cx, window, form_problem_id("prompt")).as_deref(),
        Some("Prompt is required.")
    );
    assert!(creates(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn a_refusal_stays_in_the_sheet_as_the_daemon_said_it(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    opened.fake.answer_operation(Err(FakeOperations::api_error(
        400,
        "invalid_operation",
        COUNT_REFUSAL,
    )));
    choose(cx, window, OP_OUTCOME_ID, 1);
    fill(cx, window, "Triage this issue", "Look at {count}");
    click(cx, window, OP_SAVE_ID);
    assert_eq!(text(cx, window, OP_SAID_ID).as_deref(), Some(COUNT_REFUSAL));
    // Every box and menu as it was, and Save on.
    assert_eq!(
        value(cx, window, form_control_id("label")),
        "Triage this issue"
    );
    assert_eq!(prompt(cx, window), "Look at {count}");
    assert_eq!(
        text(cx, window, OP_OUTCOME_ID).as_deref(),
        Some("Make an intent")
    );
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
    assert!(enabled(cx, window, OP_SAVE_ID));
    assert_eq!(creates(&opened.fake).len(), 1);
}

/// The id of a dialog a test opens over the sheet, as a remote action's run sheet opens by
/// itself.
const OVER_ID: &str = "over-dialog";

/// A dialog opened over the sheet while a create is out: the answer closes neither. The sheet
/// says it was saved, offers no Save, and closes when the person closes it.
#[gpui_kit::test]
fn a_save_answered_under_another_dialog_closes_no_dialog(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    let mut saved = operation("op9", OperationScope::Row);
    saved.label = "Triage this issue".into();
    opened.fake.answer_operation(Ok(saved));
    opened.fake.hold_answers();
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    click(cx, window, OP_SAVE_ID);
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
        drawn(cx, window, OPERATION_SHEET_ID),
        "and so does the sheet"
    );
    assert!(model(cx, &opened).operation("op9").is_some());
    assert_eq!(
        text(cx, window, OP_SAID_ID).as_deref(),
        Some("Saved the prompt-based operation Triage this issue.")
    );
    assert!(!drawn(cx, window, OP_SAVE_ID), "Save is gone");
    assert_eq!(text(cx, window, OP_CANCEL_ID).as_deref(), Some(CLOSE_LABEL));
    with_window(cx, window, |window, cx| window.close_dialog(cx));
    frame(cx, window);
    assert!(!drawn(cx, window, OVER_ID));
    // Saved, the sheet takes no more edits: its menus and boxes are off.
    for menu in [OP_APPLIES_TO_ID, OP_PROGRAM_ID, OP_INSERT_ID] {
        assert!(!enabled(cx, window, menu), "{menu} is still on");
    }
    type_into(cx, window, form_control_id("label"), "Changed");
    assert_eq!(
        value(cx, window, form_control_id("label")),
        "Triage this issue",
        "the Label box took an edit"
    );
    click(cx, window, OP_CANCEL_ID);
    assert!(
        !drawn(cx, window, OPERATION_SHEET_ID),
        "Close closes the sheet"
    );
    assert_eq!(creates(&opened.fake).len(), 1, "one create");
}

#[gpui_kit::test]
fn a_create_that_got_no_answer_never_creates_twice(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    assert!(model(cx, &opened).operations_current());
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    opened.fake.hold_answers();
    click(cx, window, OP_SAVE_ID);
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, OP_SAID_ID).as_deref(),
        Some(SAVE_SILENT_TEXT)
    );
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
    // It may have been made: Save stays off, and a press sends nothing.
    assert!(!enabled(cx, window, OP_SAVE_ID));
    click(cx, window, OP_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1, "never a second create");
    // The operations are to be read again.
    assert!(!model(cx, &opened).operations_current());
    // Edits would go nowhere: the menus and the boxes are off too.
    for menu in [OP_APPLIES_TO_ID, OP_PROGRAM_ID, OP_INSERT_ID] {
        assert!(!enabled(cx, window, menu), "{menu} is still on");
    }
    type_into(cx, window, form_control_id("label"), "Changed");
    assert_eq!(
        value(cx, window, form_control_id("label")),
        "Triage this issue",
        "the Label box took an edit"
    );
}

#[gpui_kit::test]
fn a_drop_during_a_create_never_creates_twice(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    opened.fake.hold_answers();
    click(cx, window, OP_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1);
    // The connection drops: the create may or may not have been made.
    let state = opened.shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    assert_eq!(
        text(cx, window, OP_SAID_ID).as_deref(),
        Some(SAVE_SILENT_TEXT)
    );
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
    assert!(!enabled(cx, window, OP_SAVE_ID));
    click(cx, window, OP_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1, "never a second create");
    assert!(!model(cx, &opened).operations_current());
}

#[gpui_kit::test]
fn an_update_that_got_no_answer_may_be_sent_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    let stored = operation("op1", OperationScope::Row);
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    let window = opened.window;
    opened.fake.hold_answers();
    click(cx, window, OP_SAVE_ID);
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, OP_SAID_ID).as_deref(),
        Some(SAVE_SILENT_TEXT)
    );
    // An update is the same however often it is sent: Save stays on.
    assert!(
        enabled(cx, window, OP_SAVE_ID),
        "Save is off after an update"
    );
    click(cx, window, OP_SAVE_ID);
    assert_eq!(updates(&opened.fake), ["op1", "op1"]);
    assert!(creates(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn an_edit_keeps_offering_the_program_it_stored(cx: &mut TestAppContext) {
    let opened = open(cx);
    let mut stored = operation("op1", OperationScope::Row);
    stored.program = Some(AgentProgram::Codex);
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    let window = opened.window;
    assert_eq!(text(cx, window, OP_PROGRAM_ID).as_deref(), Some("Codex"));
    // Another program chosen: Codex stays offered, to go back to.
    choose(cx, window, OP_PROGRAM_ID, 1);
    assert_eq!(
        text(cx, window, OP_PROGRAM_ID).as_deref(),
        Some("Claude Code")
    );
    assert_eq!(
        entries(cx, window, OP_PROGRAM_ID),
        ["Default", "Claude Code", "agy", "Codex"]
    );
}

#[gpui_kit::test]
fn an_edit_keeps_offering_the_repository_and_cap_it_stored(cx: &mut TestAppContext) {
    let opened = open_with(cx, two_repos);
    let mut stored = operation("op1", OperationScope::Row);
    stored.repository = Some(repo_id(7));
    stored.record_cap = CapSetting::Limit(1234);
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    let window = opened.window;
    assert_eq!(
        text(cx, window, OP_REPOSITORY_ID).as_deref(),
        Some(REPOSITORY_GONE_LABEL)
    );
    assert_eq!(text(cx, window, OP_RECORD_CAP_ID).as_deref(), Some("1234"));
    // Another of each chosen: the stored ones stay offered, to go back to.
    choose(cx, window, OP_REPOSITORY_ID, 1);
    choose(cx, window, OP_RECORD_CAP_ID, 2);
    assert_eq!(text(cx, window, OP_REPOSITORY_ID).as_deref(), Some("alpha"));
    assert_eq!(text(cx, window, OP_RECORD_CAP_ID).as_deref(), Some("100"));
    assert_eq!(
        entries(cx, window, OP_REPOSITORY_ID),
        [
            REPOSITORY_DEFAULT_LABEL,
            "alpha",
            "beta",
            REPOSITORY_GONE_LABEL
        ]
    );
    let caps = entries(cx, window, OP_RECORD_CAP_ID);
    assert_eq!(caps.last().map(String::as_str), Some("1234"), "{caps:?}");
    assert_eq!(caps.len(), RECORD_CAP_CHOICES.len() + 3, "{caps:?}");
}

/// `action` given to the shell, then a frame drawn.
fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    let state = opened.shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// A menu button never reads empty: a repository picked that is no longer added while the
/// sheet is open is still offered and named, as a stored one is.
#[gpui_kit::test]
fn a_repository_picked_then_no_longer_added_is_still_named(cx: &mut TestAppContext) {
    let opened = open_with(cx, two_repos);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    choose(cx, window, OP_REPOSITORY_ID, 2);
    assert_eq!(text(cx, window, OP_REPOSITORY_ID).as_deref(), Some("beta"));
    dispatch(
        cx,
        &opened,
        Action::Snapshot {
            agents: Vec::new(),
            repos: vec![repo_at("/work/alpha", 1)],
            latest_seq: 2,
        },
    );
    assert_eq!(
        text(cx, window, OP_REPOSITORY_ID).as_deref(),
        Some(REPOSITORY_GONE_LABEL)
    );
    assert_eq!(
        entries(cx, window, OP_REPOSITORY_ID),
        [REPOSITORY_DEFAULT_LABEL, "alpha", REPOSITORY_GONE_LABEL]
    );
}

/// The same for a model and a thinking level a new programs status no longer lists: each is
/// named as a stored one is.
#[gpui_kit::test]
fn a_model_and_level_picked_then_no_longer_listed_are_still_named(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    choose(cx, window, OP_PROGRAM_ID, 1);
    choose(cx, window, OP_MODEL_ID, 2);
    choose(cx, window, OP_THINKING_ID, 3);
    assert_eq!(
        text(cx, window, OP_MODEL_ID).as_deref(),
        Some("Claude Sonnet")
    );
    assert_eq!(
        text(cx, window, OP_THINKING_ID).as_deref(),
        Some("High thinking")
    );
    let mut fewer = programs_with_models();
    for entry in &mut fewer.programs {
        if entry.program == AgentProgram::ClaudeCode {
            entry.models.retain(|model| model.id == "opus");
            entry.efforts = vec![Effort::Low];
        }
    }
    dispatch(cx, &opened, Action::ProgramsLoaded(fewer));
    assert_eq!(text(cx, window, OP_MODEL_ID).as_deref(), Some("sonnet"));
    assert_eq!(
        entries(cx, window, OP_MODEL_ID).last().map(String::as_str),
        Some("sonnet")
    );
    assert_eq!(
        text(cx, window, OP_THINKING_ID).as_deref(),
        Some("High thinking")
    );
    assert_eq!(
        entries(cx, window, OP_THINKING_ID)
            .last()
            .map(String::as_str),
        Some("High thinking")
    );
}

/// A model picked whose program then lists none is still shown, as it is
/// still sent.
#[gpui_kit::test]
fn a_model_picked_then_its_list_empties_is_still_named(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    choose(cx, window, OP_PROGRAM_ID, 1);
    choose(cx, window, OP_MODEL_ID, 2);
    assert_eq!(
        text(cx, window, OP_MODEL_ID).as_deref(),
        Some("Claude Sonnet")
    );
    let mut none = programs_with_models();
    for entry in &mut none.programs {
        if entry.program == AgentProgram::ClaudeCode {
            entry.models.clear();
        }
    }
    dispatch(cx, &opened, Action::ProgramsLoaded(none));
    assert_eq!(text(cx, window, OP_MODEL_ID).as_deref(), Some("sonnet"));
    assert_eq!(
        entries(cx, window, OP_MODEL_ID).last().map(String::as_str),
        Some("sonnet")
    );
}

/// A thinking level picked, or stored, whose program then lists none is
/// still shown, as it is still sent.
#[gpui_kit::test]
fn a_level_picked_or_stored_then_its_list_empties_is_still_named(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    choose(cx, window, OP_PROGRAM_ID, 1);
    choose(cx, window, OP_THINKING_ID, 3);
    let default = entries(cx, window, OP_THINKING_ID)[0].clone();
    let mut none = programs_with_models();
    for entry in &mut none.programs {
        if entry.program == AgentProgram::ClaudeCode {
            entry.efforts.clear();
        }
    }
    dispatch(cx, &opened, Action::ProgramsLoaded(none));
    assert_eq!(
        text(cx, window, OP_THINKING_ID).as_deref(),
        Some("High thinking"),
        "a level picked is hidden"
    );
    assert_eq!(
        entries(cx, window, OP_THINKING_ID),
        [default.clone(), "High thinking".to_owned()]
    );
    // An operation stored with that level, edited.
    click(cx, window, OP_CANCEL_ID);
    let mut stored = operation("op1", OperationScope::Row);
    stored.program = Some(AgentProgram::ClaudeCode);
    stored.effort = Some(Effort::High);
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    assert_eq!(
        text(cx, window, OP_THINKING_ID).as_deref(),
        Some("High thinking"),
        "a level stored is hidden"
    );
    let both = [default.clone(), "High thinking".to_owned()];
    assert_eq!(entries(cx, window, OP_THINKING_ID), both);
    // The default picked, the level stored is still offered.
    choose(cx, window, OP_THINKING_ID, 0);
    assert_eq!(text(cx, window, OP_THINKING_ID), Some(default));
    assert_eq!(entries(cx, window, OP_THINKING_ID), both);
}

/// The runtime's own level for a program is named in the default entry as
/// the composer names it, while the program lists levels and after.
#[gpui_kit::test]
fn the_runtime_s_level_is_named_as_the_composer_names_it(cx: &mut TestAppContext) {
    let mut defaults = AgentDefaults::default();
    defaults.programs.claude_code.effort = Some(Effort::Medium);
    let loaded = defaults.clone();
    let opened = open_with(cx, move |model| {
        model.apply(Action::AgentDefaultsLoaded(loaded));
    });
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    choose(cx, window, OP_PROGRAM_ID, 1);
    // The composer's first entry of Claude Code, under the same status and defaults.
    let status = entry_of(&programs_with_models(), AgentProgram::ClaudeCode);
    let composer = program_effort_menu(
        AgentProgram::ClaudeCode,
        None,
        Some(&status),
        Some(&defaults),
    )
    .unwrap_or_else(|| panic!("Claude Code lists thinking levels"));
    let default = composer.items[0].1.clone();
    assert_ne!(
        default, "Default thinking",
        "the runtime's level is not named"
    );
    assert_eq!(entries(cx, window, OP_THINKING_ID)[0], default);
    // A level picked, then the list empties: the sheet's own entry.
    choose(cx, window, OP_THINKING_ID, 3);
    let mut none = programs_with_models();
    for entry in &mut none.programs {
        if entry.program == AgentProgram::ClaudeCode {
            entry.efforts.clear();
        }
    }
    dispatch(cx, &opened, Action::ProgramsLoaded(none));
    assert_eq!(
        entries(cx, window, OP_THINKING_ID),
        [default, "High thinking".to_owned()],
        "the default entry is not the composer's"
    );
}

/// The sheet's content is a group named by its title: the keyboard lands on
/// it when a press falls between its controls.
#[gpui_kit::test]
fn the_sheet_is_named_by_its_title(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let named = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, _| {
            let sheet = window.find(OPERATION_SHEET_ID);
            (sheet.role(), sheet.label().map(str::to_owned))
        })
    };
    open_sheet(cx, &opened, issue_draft());
    assert_eq!(
        named(cx),
        (
            Some(Role::Group),
            Some("New prompt-based operation".to_owned())
        )
    );
    click(cx, window, OP_CANCEL_ID);
    let stored = operation("op1", OperationScope::Row);
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    assert_eq!(
        named(cx),
        (
            Some(Role::Group),
            Some("Edit prompt-based operation".to_owned())
        )
    );
}

#[gpui_kit::test]
fn insert_a_field_puts_the_placeholder_at_the_caret(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    // The caret between "Look at " and " now".
    type_into(cx, window, form_control_id("prompt"), "Look at  now");
    for _ in 0..4 {
        press(cx, window, "left");
    }
    assert!(drawn(cx, window, OP_INSERT_ID), "Insert a field is drawn");
    choose(cx, window, OP_INSERT_ID, 1);
    assert_eq!(prompt(cx, window), "Look at {row.title} now");
    // A scope over many records offers the count alone.
    choose(cx, window, OP_SCOPE_ID, 2);
    assert_eq!(
        text(cx, window, OP_SCOPE_ID).as_deref(),
        Some("The records of the view")
    );
    assert_eq!(
        entries(cx, window, OP_INSERT_ID),
        ["Number of records {count}"]
    );
    // A change of scope or target clears nothing typed.
    choose(cx, window, OP_APPLIES_TO_ID, 1);
    assert_eq!(
        text(cx, window, OP_APPLIES_TO_ID).as_deref(),
        Some("Every ticket")
    );
    assert_eq!(
        text(cx, window, OP_SCOPE_ID).as_deref(),
        Some("The records of the view")
    );
    assert_eq!(prompt(cx, window), "Look at {row.title} now");
}

#[gpui_kit::test]
fn the_outcome_says_what_a_monitor_s_run_of_an_intent_does(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    assert_eq!(
        INTENT_MONITOR_TEXT,
        "When a monitor runs it, the intent is made and polished at once; no agent starts until you accept it."
    );
    // A new draft opens a chat, which a monitor's run starts at once: no line.
    assert_eq!(
        text(cx, window, OP_OUTCOME_ID).as_deref(),
        Some("Open a chat")
    );
    assert!(!drawn(cx, window, OP_INTENT_MONITOR_ID));
    assert!(!drawn(cx, window, OP_INTENT_NOTE_ID));
    // Two outcomes, and nothing in the sheet offers automatic runs or
    // intents: no checkbox, and no other element that names them.
    assert_eq!(
        entries(cx, window, OP_OUTCOME_ID),
        ["Open a chat", "Make an intent"]
    );
    let offers = with_window(cx, window, |window, _| {
        window
            .within(OPERATION_SHEET_ID)
            .elements()
            .into_iter()
            .filter(|element| {
                let named = |text: Option<&str>| {
                    text.is_some_and(|text| text.to_lowercase().contains("automatic"))
                };
                element.role() == Some(Role::CheckBox)
                    || named(element.label())
                    || named(element.value())
            })
            .count()
    });
    assert_eq!(offers, 0, "an element offers automatic intents");
    // `Make an intent`: the line says what a monitor's run of it does.
    choose(cx, window, OP_OUTCOME_ID, 1);
    assert_eq!(
        text(cx, window, OP_INTENT_MONITOR_ID).as_deref(),
        Some(INTENT_MONITOR_TEXT)
    );
    assert!(!drawn(cx, window, OP_INTENT_NOTE_ID));
    // An intent with a thinking level: the intent keeps the program only.
    choose(cx, window, OP_PROGRAM_ID, 1);
    let status = entry_of(&programs_with_models(), AgentProgram::ClaudeCode);
    let high = program_effort_menu(AgentProgram::ClaudeCode, None, Some(&status), None)
        .unwrap_or_else(|| panic!("Claude Code lists thinking levels"))
        .items
        .iter()
        .position(|(effort, _)| *effort == Some(Effort::High))
        .unwrap_or_else(|| panic!("Claude Code lists High"));
    choose(cx, window, OP_THINKING_ID, high);
    assert_eq!(
        text(cx, window, OP_INTENT_NOTE_ID).as_deref(),
        Some(INTENT_MODEL_TEXT)
    );
    assert_eq!(
        text(cx, window, OP_INTENT_MONITOR_ID).as_deref(),
        Some(INTENT_MONITOR_TEXT)
    );
    // Back to a chat: both lines go.
    choose(cx, window, OP_OUTCOME_ID, 0);
    assert!(!drawn(cx, window, OP_INTENT_NOTE_ID));
    assert!(!drawn(cx, window, OP_INTENT_MONITOR_ID));
}

#[gpui_kit::test]
fn model_and_thinking_wait_for_a_program(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    assert!(!drawn(cx, window, OP_MODEL_ID));
    assert!(!drawn(cx, window, OP_THINKING_ID));
    assert_eq!(
        text(cx, window, OP_PROGRAM_HELP_ID).as_deref(),
        Some(CHOOSE_PROGRAM_TEXT)
    );
    // Codex is not offered.
    assert_eq!(
        entries(cx, window, OP_PROGRAM_ID),
        ["Default", "Claude Code", "agy"]
    );
    choose(cx, window, OP_PROGRAM_ID, 1);
    assert!(!drawn(cx, window, OP_PROGRAM_HELP_ID));
    // The composer's menus of Claude Code, under the same status.
    let status = entry_of(&programs_with_models(), AgentProgram::ClaudeCode);
    let models = program_model_menu(AgentProgram::ClaudeCode, None, Some(&status), None)
        .unwrap_or_else(|| panic!("Claude Code lists models"));
    let efforts = program_effort_menu(AgentProgram::ClaudeCode, None, Some(&status), None)
        .unwrap_or_else(|| panic!("Claude Code lists thinking levels"));
    let model_texts: Vec<String> = models.items.iter().map(|(_, text)| text.clone()).collect();
    let effort_texts: Vec<String> = efforts.items.iter().map(|(_, text)| text.clone()).collect();
    assert_eq!(entries(cx, window, OP_MODEL_ID), model_texts);
    assert_eq!(
        text(cx, window, OP_MODEL_ID).as_deref(),
        Some(models.shown.as_str())
    );
    assert_eq!(entries(cx, window, OP_THINKING_ID), effort_texts);
    assert_eq!(
        text(cx, window, OP_THINKING_ID).as_deref(),
        Some(efforts.shown.as_str())
    );
    // A model chosen; a change of program clears it, and agy lists no
    // thinking level.
    choose(cx, window, OP_MODEL_ID, 1);
    assert_eq!(
        text(cx, window, OP_MODEL_ID).as_deref(),
        Some(models.items[1].1.as_str())
    );
    choose(cx, window, OP_PROGRAM_ID, 2);
    assert_eq!(text(cx, window, OP_MODEL_ID).as_deref(), Some("Default"));
    assert!(!drawn(cx, window, OP_THINKING_ID));
}

#[gpui_kit::test]
fn enter_saves_nothing_and_a_save_out_cannot_be_closed(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    // Enter in the Label box saves nothing and closes nothing.
    click(cx, window, form_control_id("label"));
    press(cx, window, "enter");
    assert!(creates(&opened.fake).is_empty());
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
    // Enter in the Prompt adds a line.
    click(cx, window, form_control_id("prompt"));
    press(cx, window, "enter");
    assert!(prompt(cx, window).contains('\n'), "Enter adds no line");
    assert!(creates(&opened.fake).is_empty());
    // A save out: Escape does nothing, and Cancel is off.
    opened.fake.hold_answers();
    click(cx, window, OP_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1);
    press(cx, window, "escape");
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
    assert!(!enabled(cx, window, OP_CANCEL_ID));
    // Once it is answered, Cancel closes the sheet.
    opened.fake.answer_operation(Err(FakeOperations::api_error(
        400,
        "invalid_operation",
        COUNT_REFUSAL,
    )));
    opened.fake.release();
    frame(cx, window);
    assert!(enabled(cx, window, OP_CANCEL_ID));
    click(cx, window, OP_CANCEL_ID);
    assert!(!drawn(cx, window, OPERATION_SHEET_ID));
}

/// Whether the element `id` has the keyboard.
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

#[gpui_kit::test]
fn an_outside_click_closes_nothing_and_enter_on_save_saves_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    with_window(cx, window, |window, cx| {
        let sheet = window.find(OPERATION_SHEET_ID).bounds();
        assert!(sheet.left() > px(120.), "the dialog is centred");
        click_at(window, Point::new(px(100.), sheet.center().y), cx);
    });
    frame(cx, window);
    assert!(drawn(cx, window, OPERATION_SHEET_ID), "the click closed it");
    assert!(tab_to(cx, window, OP_SAVE_ID), "Save takes the keyboard");
    press(cx, window, "enter");
    assert!(creates(&opened.fake).is_empty(), "Enter saved");
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
}

#[gpui_kit::test]
fn save_names_a_new_operation_or_its_changes(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    assert_eq!(
        text(cx, window, OP_SAVE_ID).as_deref(),
        Some("Save operation")
    );
    click(cx, window, OP_CANCEL_ID);
    let stored = operation("op1", OperationScope::Row);
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    assert_eq!(
        text(cx, window, OP_SAVE_ID).as_deref(),
        Some("Save changes")
    );
}

/// An operation on a plugin the model does not hold names the plugin by its id.
#[gpui_kit::test]
fn a_plugin_the_model_does_not_hold_is_named_by_its_id(cx: &mut TestAppContext) {
    let opened = open(cx);
    let mut stored = operation("op1", OperationScope::Row);
    stored.applies_to.target = OperationTarget::Resource {
        plugin_id: "tracker".into(),
        resource: "ticket".into(),
    };
    let draft = opened.services.plugins().read_with(cx, |plugins, _| {
        draft_from_operation(&stored, plugins.plugins())
    });
    open_sheet(cx, &opened, draft);
    assert_eq!(
        text(cx, opened.window, OP_APPLIES_TO_ID).as_deref(),
        Some("ticket in tracker")
    );
}

/// A Save pressed after the connection dropped says so and sends nothing.
#[gpui_kit::test]
fn a_save_after_a_drop_says_not_connected(cx: &mut TestAppContext) {
    let opened = open(cx);
    open_sheet(cx, &opened, issue_draft());
    let window = opened.window;
    fill(cx, window, "Triage this issue", "Look at {row.title}");
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    click(cx, window, OP_SAVE_ID);
    assert_eq!(
        text(cx, window, OP_SAID_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(opened
        .fake
        .sent()
        .iter()
        .all(|command| !matches!(command, OpCommand::Create(_) | OpCommand::Update { .. })));
    assert!(drawn(cx, window, OPERATION_SHEET_ID));
}
