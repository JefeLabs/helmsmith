//! What the app logs of prompt-based operations: ids, counts and a refusal's
//! status and code, and nothing an operation or the daemon said (an
//! operation's label or prompt, a refusal's sentence, a run's reason). Flows
//! so far: the watch's read, a read the daemon refuses with a sentence that
//! names a value, the tell of a burst of automatic runs, a create from the
//! editor refused with a sentence that quotes the prompt, a create from the
//! editor answered with an operation of a secret label, a delete from
//! Settings refused, a call previewed and started from its sheet (its
//! message and its record's id secrets), and a monitor's operation read,
//! refused, saved and taken off from its sheet (the monitor's label, the
//! follow-up's note and the refusal's sentence secrets).
//! Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread. No failure
//! message here prints the log: it is what is searched.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::monitors::event;
use common::operations::{
    automatic, call, call_id, caps, follow_up, github_issue_resource, issue_monitor, operation,
    preview, FakeOperations,
};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::monitors::MonitorsAction;
use helmsmith_desktop_app::app::operation_form_vm::draft_from_table;
use helmsmith_desktop_app::app::operations::OperationsAction;
use helmsmith_desktop_app::app::operations_vm::{records_target, CalledOn};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::views::alerts_watch::{REREAD_GAP, TELL_WINDOW};
use helmsmith_desktop_app::app::views::call_sheet::{
    self, CallRequest, CALL_SHEET_ID, CALL_START_ID,
};
use helmsmith_desktop_app::app::views::input_form::form_control_id;
use helmsmith_desktop_app::app::views::on_alert_sheet::{
    self, on_alert_choice_id, ON_ALERT_OPERATION_ID, ON_ALERT_RUN_CAP_ID, ON_ALERT_SAID_ID,
    ON_ALERT_SAVE_ID, ON_ALERT_SHEET_ID,
};
use helmsmith_desktop_app::app::views::operation_sheet::{
    self, OPERATION_SHEET_ID, OP_CANCEL_ID, OP_SAID_ID, OP_SAVE_ID,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::settings::{
    operation_delete_id, operation_failure_id, OPERATION_DELETE_CONFIRM_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::monitor::MonitorKind;
use helmsmith_protocol::prompt_operation::{CallStarter, CallState, CapSetting, OperationScope};

/// Values no log line may hold.
const NEVER: [&str; 11] = [
    "Secret Label",
    "Secret prompt",
    "Secret reason",
    "Secret message",
    "secret-id",
    "cannot be read",
    "names {count}",
    "take it off",
    "Secret Monitor",
    "Secret note",
    "Secret refusal",
];

/// The daemon's fixed sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";

/// The daemon's sentence for a count in a prompt on one record.
const COUNT_REFUSAL: &str = "the prompt names {count}, but an operation on one record has no count";

/// The daemon's sentence for an operation a monitor runs.
const IN_USE: &str = "a monitor runs this operation when it alerts: take it off that monitor first";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self
            .0
            .lock()
            .unwrap_or_else(|e| panic!("the capture is poisoned: {e}"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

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

/// Replaces what the box `id` holds with `typed`.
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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// The one line of `log` that holds `text`.
fn line_with<'a>(log: &'a str, text: &str) -> &'a str {
    let mut lines = log.lines().filter(|line| line.contains(text));
    let line = lines
        .next()
        .unwrap_or_else(|| panic!("no line says {text:?}"));
    assert!(lines.next().is_none(), "more than one line says {text:?}");
    line
}

#[gpui_kit::test]
fn the_log_holds_ids_counts_and_codes_only(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    // The watch's read at connect: one operation whose label and prompt are
    // secrets, and the follow-ups refused with the store's fixed sentence.
    let fake = FakeOperations::default();
    let mut secret = operation("op1", OperationScope::Row);
    secret.label = "Secret Label Triage".into();
    secret.prompt = "Secret prompt {row.title}".into();
    fake.answer_operations(Ok(vec![secret]));
    fake.answer_follow_ups(Err(FakeOperations::api_error(
        500,
        "internal",
        STORE_SENTENCE,
    )));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(Duration::from_millis(200)),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    let held = shell.read_with(cx, |shell, cx| {
        shell.services().plugins().read(cx).operations().clone()
    });
    assert!(held.known(), "the read was not loaded");

    let log = captured.text();
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
    // The read is logged by whether it reads the calls, then by its counts:
    // the follow-ups' count is absent, since their read was refused.
    let reading = line_with(&log, "reading the prompt-based operations");
    assert!(
        reading.contains("calls=true"),
        "the read's calls are not logged"
    );
    let read = line_with(&log, "prompt-based operations read");
    assert!(
        read.contains("operations=1") && read.contains("calls=0"),
        "the read's counts are not logged"
    );
    assert!(
        !read.contains("follow_ups="),
        "a list that was not read has a count"
    );
    // The refusal is there by its list, status and code.
    let refused = line_with(&log, "cannot read the prompt-based operations");
    assert!(
        refused.contains("follow_ups") && refused.contains("500 internal"),
        "the refusal's list, status and code are not logged"
    );
    a_burst_told(cx, window, &shell, &captured);

    // The window grows to hold the whole sheet, and then Settings to its last
    // section, with the room the Program menu and the Agent programs and caps
    // groups of Agent defaults and agy's shared sign-in sentence take.
    cx.simulate_window_resize(window.into(), size(px(1200.), px(7050.)));
    frame(cx, window);
    an_editor_s_refusal(cx, window, &shell, &fake, &captured);
    an_editor_s_save(cx, window, &shell, &fake, &captured);
    a_delete_s_refusal(cx, window, &shell, &fake, &captured);
    a_call_previewed_and_started(cx, window, &shell, &fake, &captured);
    a_monitor_s_operation_set(cx, window, &shell, &fake, &captured);
}

/// A burst of three automatic runs that did not run, their labels and
/// reasons secrets: told, and logged by their ids, state and counts.
fn a_burst_told(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
    captured: &Captured,
) {
    let ended: Vec<Action> = (1..=3)
        .map(|n| {
            let mut ended = call(n, CallState::NotRun, automatic(n));
            ended.label = "Secret Label Triage".into();
            ended.reason = Some("not run: Secret reason".into());
            let seq = 5 + u64::try_from(n).unwrap_or_else(|e| panic!("a seq: {e}"));
            event(seq, EventKind::OperationCallUpdated(ended))
        })
        .collect();
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| state.dispatch_all(ended, cx));
    frame(cx, window);
    cx.executor().advance_clock(TELL_WINDOW);
    frame(cx, window);

    let log = captured.text();
    let told = line_with(&log, "automatic runs told");
    assert!(
        told.contains("total=3") && told.contains("posted=3"),
        "the tell's counts are not logged"
    );
    let each: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("an automatic run told"))
        .collect();
    assert_eq!(each.len(), 3, "each run told is not logged once");
    for n in 1..=3 {
        let id = call_id(n).to_string();
        assert!(
            each.iter()
                .any(|line| line.contains(&id) && line.contains("state=not_run")),
            "a run told is not logged by its id and state"
        );
    }
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}

/// A create from the editor, refused with the daemon's own sentence, which
/// quotes the prompt: logged by its status and code.
fn an_editor_s_refusal(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
    fake: &FakeOperations,
    captured: &Captured,
) {
    fake.answer_operation(Err(FakeOperations::api_error(
        400,
        "invalid_operation",
        COUNT_REFUSAL,
    )));
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let draft = draft_from_table("github", &github_issue_resource());
    with_window(cx, window, |window, cx| {
        operation_sheet::open(services, draft, window, cx)
    });
    frame(cx, window);
    type_into(cx, window, form_control_id("label"), "Secret Label");
    type_into(
        cx,
        window,
        form_control_id("prompt"),
        "Secret prompt {count}",
    );
    click(cx, window, OP_SAVE_ID);
    assert!(
        drawn(cx, window, OP_SAID_ID),
        "the refusal did not reach the sheet"
    );
    let log = captured.text();
    let opens = line_with(&log, "an operation's sheet opens");
    assert!(
        opens.contains("edit=false"),
        "the sheet's kind is not logged"
    );
    let refused = line_with(&log, "an operation was refused");
    assert!(
        refused.contains("400") && refused.contains("invalid_operation"),
        "the refusal's status and code are not logged"
    );
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
    click(cx, window, OP_CANCEL_ID);
}

/// A create from the editor, answered with an operation whose label and prompt are secrets:
/// logged by its kind and the saved operation's id.
fn an_editor_s_save(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
    fake: &FakeOperations,
    captured: &Captured,
) {
    let mut saved = operation("op-saved", OperationScope::Row);
    saved.label = "Secret Label Saved".into();
    saved.prompt = "Secret prompt {row.title}".into();
    fake.answer_operation(Ok(saved));
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let draft = draft_from_table("github", &github_issue_resource());
    with_window(cx, window, |window, cx| {
        operation_sheet::open(services, draft, window, cx)
    });
    frame(cx, window);
    type_into(cx, window, form_control_id("label"), "Secret Label Saved");
    type_into(
        cx,
        window,
        form_control_id("prompt"),
        "Secret prompt {row.title}",
    );
    click(cx, window, OP_SAVE_ID);
    assert!(
        !drawn(cx, window, OPERATION_SHEET_ID),
        "the save was not answered"
    );
    let log = captured.text();
    let saved = line_with(&log, "an operation was saved");
    assert!(
        saved.contains("op-saved"),
        "the saved operation's id is not logged"
    );
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}

/// A delete from Settings, refused with the daemon's own sentence: logged by
/// the operation's id, the status and the code.
fn a_delete_s_refusal(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
    fake: &FakeOperations,
    captured: &Captured,
) {
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let mut held = operation("secret-op", OperationScope::Row);
    held.label = "Secret Label Review".into();
    held.prompt = "Secret prompt {row.title}".into();
    state.update(cx, |state, cx| {
        state.dispatch(Action::feature(OperationsAction::Upserted(held)), cx)
    });
    state.update(cx, |state, cx| state.reveal(RailEntry::Settings, cx));
    frame(cx, window);
    fake.answer_delete(Err(FakeOperations::api_error(
        409,
        "operation_in_use",
        IN_USE,
    )));
    click(cx, window, operation_delete_id("secret-op"));
    click(cx, window, OPERATION_DELETE_CONFIRM_ID);
    assert!(
        drawn(cx, window, operation_failure_id("secret-op")),
        "the refusal did not reach the row"
    );
    let log = captured.text();
    let refused = line_with(&log, "an operation's delete was refused");
    assert!(
        refused.contains("secret-op") && refused.contains("operation_in_use"),
        "the delete's id and code are not logged"
    );
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}

/// The call sheet of an operation labelled with a secret, on a record whose
/// id is a secret, its message a secret: previewed and started, and logged
/// by the operation's, the call's and the agent's ids and by counts.
fn a_call_previewed_and_started(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
    fake: &FakeOperations,
    captured: &Captured,
) {
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    // The lists are read again, so Start finds them known and current.
    let mut held = operation("secret-op", OperationScope::Row);
    held.label = "Secret Label Review".into();
    held.prompt = "Secret prompt {row.title}".into();
    fake.answer_operations(Ok(vec![held.clone()]));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(Action::feature(OperationsAction::Stale), cx)
    });
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    let current = services.plugins().read_with(cx, |plugins, _| {
        let operations = plugins.operations();
        operations.known() && operations.operations_current()
    });
    assert!(current, "the lists were not read again");

    let mut previewed = preview(1, 0, false);
    previewed.operation_id = "secret-op".into();
    previewed.message = "Secret message about secret-id".into();
    fake.answer_preview(Ok(previewed));
    let agent = AgentId::new();
    let mut made = call(9, CallState::Started, CallStarter::Person);
    made.operation_id = "secret-op".into();
    made.label = held.label.clone();
    made.agent_id = Some(agent);
    fake.answer_start(Ok(made));
    let request = CallRequest {
        operation: held,
        target: records_target("github", "issue", vec!["secret-id".into()]),
        on: CalledOn::Record {
            resource: "Issues".into(),
            id: "secret-id".into(),
        },
        on_started: None,
    };
    with_window(cx, window, |window, cx| {
        call_sheet::open(services, request, window, cx)
    });
    frame(cx, window);
    let offered = with_window(cx, window, |window, _| {
        window
            .try_find(CALL_START_ID)
            .is_some_and(|start| start.disabled() != Some(true))
    });
    assert!(offered, "Start is not offered");
    click(cx, window, CALL_START_ID);
    assert!(
        !drawn(cx, window, CALL_SHEET_ID),
        "the start's answer did not reach the sheet"
    );
    let log = captured.text();
    let opens = line_with(&log, "a call sheet opens");
    assert!(
        opens.contains("secret-op") && opens.contains("records"),
        "the sheet's operation and target are not logged"
    );
    let shown = line_with(&log, "a call's message previewed");
    assert!(
        shown.contains("records=1") && shown.contains("lines=1"),
        "the preview's counts are not logged"
    );
    let started = line_with(&log, "a call started");
    assert!(
        started.contains(&call_id(9).to_string()) && started.contains(&agent.to_string()),
        "the call's and the agent's ids are not logged"
    );
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}

/// Monitor `m1`, labelled with a secret, read from its sheet to run
/// `secret-op` with a secret note: its run cap changed, refused once with a
/// secret sentence, saved, then taken off, and logged by the monitor's and
/// the operation's ids, whether one was read, and the refusal's status and
/// code.
fn a_monitor_s_operation_set(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
    fake: &FakeOperations,
    captured: &Captured,
) {
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::feature(PluginsAction::Loaded {
                plugins: vec![github_status()],
                tools: Vec::new(),
            }),
            cx,
        );
        state.dispatch(
            Action::feature(MonitorsAction::Loaded {
                monitors: vec![issue_monitor("m1", "Secret Monitor", MonitorKind::Each)],
                alerts: Vec::new(),
                capped: false,
            }),
            cx,
        );
    });
    frame(cx, window);
    let mut read = follow_up("m1", "secret-op");
    read.note = Some("Secret note".into());
    fake.answer_on_alert(Ok(Some(read.clone())));
    let open = |cx: &mut TestAppContext| {
        let services = services.clone();
        with_window(cx, window, |window, cx| {
            on_alert_sheet::open(services, "m1".into(), window, cx)
        });
        frame(cx, window);
    };
    open(cx);
    // A run cap of its own: refused once, then saved.
    click(cx, window, ON_ALERT_RUN_CAP_ID);
    click(cx, window, on_alert_choice_id(ON_ALERT_RUN_CAP_ID, 1));
    fake.answer_set_on_alert(Err(FakeOperations::api_error(
        400,
        "invalid_on_alert",
        "Secret refusal",
    )));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(
        drawn(cx, window, ON_ALERT_SAID_ID),
        "the refusal did not reach the sheet"
    );
    let mut saved = read.clone();
    saved.on_alert.run_cap = CapSetting::NoLimit;
    fake.answer_set_on_alert(Ok(saved.clone()));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(
        !drawn(cx, window, ON_ALERT_SHEET_ID),
        "the save was not answered"
    );
    // Then taken off.
    fake.answer_on_alert(Ok(Some(saved)));
    open(cx);
    click(cx, window, ON_ALERT_OPERATION_ID);
    click(cx, window, on_alert_choice_id(ON_ALERT_OPERATION_ID, 0));
    fake.answer_remove_on_alert(Ok(()));
    click(cx, window, ON_ALERT_SAVE_ID);
    assert!(
        !drawn(cx, window, ON_ALERT_SHEET_ID),
        "the taking off was not answered"
    );
    assert_monitor_s_operation_logged(&captured.text());
}

/// The log of [`a_monitor_s_operation_set`]: ids, whether one was read, and
/// the refusal's status and code; nothing in [`NEVER`].
fn assert_monitor_s_operation_logged(log: &str) {
    let lines_with =
        |text: &str| -> Vec<&str> { log.lines().filter(|line| line.contains(text)).collect() };
    let opens = lines_with("a monitor's operation sheet opens");
    assert!(
        opens.len() == 2 && opens.iter().all(|line| line.contains("m1")),
        "the sheet's monitor is not logged"
    );
    let reads = lines_with("a monitor's operation read");
    assert!(
        reads.len() == 2 && reads.iter().all(|line| line.contains("set=true")),
        "whether the monitor runs one is not logged"
    );
    let refused = line_with(log, "a monitor's operation was refused");
    assert!(
        refused.contains("400") && refused.contains("invalid_on_alert"),
        "the refusal's status and code are not logged"
    );
    let set = line_with(log, "a monitor's operation saved");
    assert!(
        set.contains("m1") && set.contains("secret-op"),
        "the monitor's and the operation's ids are not logged"
    );
    let off = line_with(log, "a monitor's operation taken off");
    assert!(off.contains("m1"), "the monitor's id is not logged");
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}
