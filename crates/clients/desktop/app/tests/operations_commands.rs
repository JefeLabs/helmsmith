//! The operation commands of the link: a shell given commands uses them, a
//! shell with neither commands nor a link has none, and the fake that stands
//! in for the link records what was sent and answers when the test says so.
//! The link's own methods are thin (they send the client's call with their
//! arguments), so what is tested is the plumbing and the fake the later tasks
//! rely on.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::monitors::alert_id;
use common::operations::{
    automatic, call, caps, follow_up, loaded, operation, FakeOperations, OpCommand,
};
use common::ui::open_shell_options;
use futures::executor::block_on;
use futures::FutureExt as _;
use gpui_kit::TestAppContext;
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::link::OperationCommandsOf;
use helmsmith_desktop_app::app::link::{LinkError, OperationCommands};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallState, CallTarget, CapSetting, NewPromptOperation, OnAlert,
    OperationCallsQuery, OperationOutcome, OperationScope, PromptOperation,
};
use uuid::Uuid;

/// A model that is connected, as a shell the commands can be asked of.
fn connected_model() -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// `op`'s fields as a save sends them.
fn new_operation(op: &PromptOperation) -> NewPromptOperation {
    NewPromptOperation {
        label: op.label.clone(),
        applies_to: op.applies_to.clone(),
        prompt: op.prompt.clone(),
        outcome: op.outcome,
        repository: op.repository,
        program: op.program,
        model: op.model.clone(),
        effort: op.effort,
        record_cap: op.record_cap.clone(),
    }
}

fn repo() -> RepoId {
    RepoId(Uuid::from_u128(7))
}

fn records() -> CallTarget {
    CallTarget::Records {
        plugin_id: "github".into(),
        resource: "issue".into(),
        ids: vec!["42".into()],
    }
}

fn preview() -> CallPreview {
    CallPreview {
        operation_id: "op1".into(),
        repository: repo(),
        records: 1,
        left_out: 0,
        records_in_file: false,
        outcome: OperationOutcome::Chat,
        message: "Triage this issue".into(),
    }
}

/// Whether `error` is the fake's refusal of a call nobody answered.
fn is_unanswered(error: &LinkError) -> bool {
    matches!(
        error,
        LinkError::Client(ClientError::Api { status: 500, code, message })
            if code == "internal" && message == "no answer queued"
    )
}

#[gpui_kit::test]
fn a_shell_given_operation_commands_uses_them(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    // The shell is connected, so its own watch reads first (the four lists
    // of a connect) and takes the first answers; the calls this test makes
    // through the connection and the facade come after and take the last.
    fake.answer_connect();
    fake.answer_operations(Ok(vec![operation("op1", OperationScope::Row)]));
    fake.answer_operations(Ok(vec![operation("op2", OperationScope::Row)]));
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected_model(),
            operation_commands: Some(Rc::new(fake.clone())),
            ..Default::default()
        },
        (900., 600.),
    );
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let state = shell.read_with(cx, |shell, _| shell.state().clone());

    // The connection's domain hands out the injected commands, and a call
    // through them reaches the fake.
    let answer = connection.read_with(cx, |conn, _| {
        conn.operation_commands()
            .map(|commands| commands.prompt_operations())
    });
    assert!(answer.is_some(), "the connection domain holds the commands");
    // The facade hands out the same ones.
    let second = state.read_with(cx, |state, _| {
        state
            .operation_commands()
            .map(|commands| commands.prompt_operations())
    });
    assert!(second.is_some(), "the facade holds the commands too");
    // The watch's four reads, in any order, then this test's two calls.
    let sent = fake.sent();
    let mut connect: Vec<String> = sent.iter().take(4).map(|c| format!("{c:?}")).collect();
    connect.sort();
    let mut expected: Vec<String> = [
        OpCommand::Operations,
        OpCommand::FollowUps,
        OpCommand::Caps,
        OpCommand::Calls(OperationCallsQuery {
            limit: Some(200),
            ..Default::default()
        }),
    ]
    .iter()
    .map(|c| format!("{c:?}"))
    .collect();
    expected.sort();
    assert_eq!(connect, expected, "the connect's reads: {sent:?}");
    assert_eq!(
        sent.get(4..),
        Some(&[OpCommand::Operations, OpCommand::Operations][..])
    );
    let first = answer.map(block_on).and_then(Result::ok);
    let second = second.map(block_on).and_then(Result::ok);
    assert_eq!(first, Some(vec![operation("op1", OperationScope::Row)]));
    assert_eq!(second, Some(vec![operation("op2", OperationScope::Row)]));
}

#[gpui_kit::test]
fn a_shell_with_no_commands_and_no_link_has_none(cx: &mut TestAppContext) {
    let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (900., 600.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let none = state.read_with(cx, |state, _| state.operation_commands().is_none());
    assert!(none, "a view says \"not connected\" instead of asking");
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let none = connection.read_with(cx, |conn, _| conn.operation_commands().is_none());
    assert!(none, "the connection domain has none either");
}

#[test]
fn the_fake_holds_answers_until_released_and_records_what_was_sent() {
    let fake = FakeOperations::default();
    fake.hold_answers();
    drop(fake.prompt_operations());
    let target = CallTarget::Alert {
        alert_id: alert_id(1),
    };
    drop(fake.preview_call("op-1".into(), target.clone(), None));
    assert_eq!(
        fake.sent(),
        vec![
            OpCommand::Operations,
            OpCommand::Preview {
                id: "op-1".into(),
                target,
                repository: None
            },
        ]
    );
    // A held call never completes by itself, whatever is queued; a release
    // answers it with what was queued.
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    let mut waiting = fake.operation_caps();
    assert!(
        (&mut waiting).now_or_never().is_none(),
        "a held call never completes by itself"
    );
    fake.release();
    let answered = waiting.now_or_never();
    assert_eq!(
        answered.and_then(Result::ok),
        Some(caps(Some(2000), Some(5)))
    );
}

#[test]
fn a_call_with_no_answer_queued_and_no_hold_is_a_refusal() {
    let fake = FakeOperations::default();
    let refused = block_on(fake.start_call("op1".into(), records(), None));
    assert!(
        refused.as_ref().is_err_and(is_unanswered),
        "not the fake's refusal: {refused:?}"
    );
}

#[test]
fn each_command_is_recorded_with_its_arguments_and_answered_from_its_own_queue() {
    let fake = FakeOperations::default();
    let op = operation("op1", OperationScope::Row);
    let new = new_operation(&op);
    let started = call(1, CallState::Started, automatic(1));
    let on_alert = OnAlert {
        operation_id: "op1".into(),
        run_cap: CapSetting::Limit(3),
    };
    let query = OperationCallsQuery {
        alert: Some(alert_id(2)),
        limit: Some(200),
        ..OperationCallsQuery::default()
    };
    fake.answer_connect();
    fake.answer_operation(Ok(op.clone()));
    fake.answer_operation(Ok(op.clone()));
    fake.answer_delete(Ok(()));
    fake.answer_preview(Ok(preview()));
    fake.answer_start(Ok(started.clone()));
    fake.answer_caps(Ok(caps(None, Some(3))));
    fake.answer_on_alert(Ok(None));
    fake.answer_set_on_alert(Ok(follow_up("m1", "op1")));
    fake.answer_remove_on_alert(Ok(()));

    // The four reads of a connect take `loaded()`'s lists and no call.
    let read = loaded();
    assert_eq!(block_on(fake.prompt_operations()).ok(), read.operations);
    assert_eq!(block_on(fake.monitor_follow_ups()).ok(), read.follow_ups);
    assert_eq!(block_on(fake.operation_caps()).ok(), read.caps);
    assert_eq!(
        block_on(fake.operation_calls(query.clone())).ok(),
        Some(vec![])
    );
    // Then each command takes the next answer of its own queue.
    let created = block_on(fake.create_prompt_operation(new.clone()));
    assert_eq!(created.ok(), Some(op.clone()));
    let updated = block_on(fake.update_prompt_operation("op1".into(), new.clone()));
    assert_eq!(updated.ok(), Some(op.clone()));
    assert!(block_on(fake.delete_prompt_operation("op1".into())).is_ok());
    let previewed = block_on(fake.preview_call("op1".into(), records(), None));
    assert_eq!(previewed.ok(), Some(preview()));
    let start = block_on(fake.start_call("op1".into(), records(), Some(repo())));
    assert_eq!(start.ok(), Some(started));
    let set = block_on(fake.set_operation_caps(caps(None, Some(3))));
    assert_eq!(set.ok(), Some(caps(None, Some(3))));
    assert_eq!(
        block_on(fake.monitor_on_alert("m1".into())).ok(),
        Some(None)
    );
    let set = block_on(fake.set_monitor_on_alert("m1".into(), on_alert.clone()));
    assert_eq!(set.ok(), Some(follow_up("m1", "op1")));
    assert!(block_on(fake.remove_monitor_on_alert("m1".into())).is_ok());
    // A second read of the operations has nothing queued.
    let again = block_on(fake.prompt_operations());
    assert!(again.as_ref().is_err_and(is_unanswered), "{again:?}");

    assert_eq!(
        fake.sent(),
        vec![
            OpCommand::Operations,
            OpCommand::FollowUps,
            OpCommand::Caps,
            OpCommand::Calls(query),
            OpCommand::Create(new.clone()),
            OpCommand::Update {
                id: "op1".into(),
                new
            },
            OpCommand::Delete("op1".into()),
            OpCommand::Preview {
                id: "op1".into(),
                target: records(),
                repository: None
            },
            OpCommand::Start {
                id: "op1".into(),
                target: records(),
                repository: Some(repo())
            },
            OpCommand::SetCaps(caps(None, Some(3))),
            OpCommand::OnAlert("m1".into()),
            OpCommand::SetOnAlert {
                monitor: "m1".into(),
                on_alert
            },
            OpCommand::RemoveOnAlert("m1".into()),
            OpCommand::Operations,
        ]
    );
}
