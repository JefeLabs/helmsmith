//! Headless checks of the watch that reads a daemon's prompt-based
//! operations for the shell's model: the four reads at connect (the
//! operations, the monitors' follow-ups, the caps and the newest calls), a
//! refusal or a silence that leaves its list unknown and says why, an event
//! read again once and no sooner than the gap after the last read began (the
//! three lists, never the calls, which stay held), and a connection that
//! drops, which gives the reads up and leaves the operations not current
//! until the next connect's read answers.
//!
//! Every shell here is offline and connected, its operation commands a
//! [`FakeOperations`]; a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use common::monitors::event;
use common::operations::{by_hand_on, call, caps, operation, FakeOperations, OpCommand};
use common::panes::operations_watch;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, Subscription, TestAppContext, WindowHandle};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::operations::OperationsModel;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::view_models::DAEMON_SILENT_TEXT;
use helmsmith_desktop_app::app::views::alerts_watch::REREAD_GAP;
use helmsmith_desktop_app::app::views::operations_watch::{OperationsReadState, CALLS_READ};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::prompt_operation::{CallState, OperationCallsQuery, OperationScope};

const TIMEOUT: Duration = Duration::from_secs(5);

/// The daemon's fixed sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: FakeOperations,
}

/// An offline shell, connected, whose operation commands are `fake` and
/// whose command timeout is [`TIMEOUT`].
fn open(cx: &mut TestAppContext, fake: FakeOperations) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
        fake,
    }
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

/// What the plugins domain holds.
fn model(cx: &mut TestAppContext, opened: &Opened) -> OperationsModel {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().plugins().read(cx).operations().clone()
    })
}

fn read_state(cx: &mut TestAppContext, opened: &Opened) -> OperationsReadState {
    opened.shell.read_with(cx, |shell, cx| {
        operations_watch(shell).read(cx).read().clone()
    })
}

fn caps_failure(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    opened.shell.read_with(cx, |shell, cx| {
        operations_watch(shell)
            .read(cx)
            .caps_failure()
            .map(str::to_owned)
    })
}

fn read_again(cx: &mut TestAppContext, opened: &Opened) {
    let watch = opened
        .shell
        .read_with(cx, |shell, _| operations_watch(shell));
    watch.update(cx, |watch, cx| watch.read_again(cx));
    frame(cx, opened.window);
}

/// Counts the times the plugins domain, which holds the operations, is told
/// of a change, for as long as the subscription is kept.
fn told(cx: &mut TestAppContext, shell: &Entity<Shell>) -> (Rc<Cell<u32>>, Subscription) {
    let plugins = shell.read_with(cx, |shell, _| shell.services().plugins().clone());
    let told = Rc::new(Cell::new(0));
    let counted = told.clone();
    let subscription =
        cx.update(|cx| cx.observe(&plugins, move |_, _| counted.set(counted.get() + 1)));
    (told, subscription)
}

/// The four reads of a connect.
fn connect_reads() -> Vec<OpCommand> {
    vec![
        OpCommand::Operations,
        OpCommand::FollowUps,
        OpCommand::Caps,
        OpCommand::Calls(OperationCallsQuery {
            limit: Some(200),
            ..Default::default()
        }),
    ]
}

/// The three reads of a re-read.
fn re_reads() -> Vec<OpCommand> {
    vec![OpCommand::Operations, OpCommand::FollowUps, OpCommand::Caps]
}

/// Whether `sent` holds exactly the commands of `expected`, in any order.
fn same_commands(sent: &[OpCommand], expected: &[OpCommand]) -> bool {
    let mut left: Vec<&OpCommand> = sent.iter().collect();
    for command in expected {
        let Some(at) = left.iter().position(|sent| *sent == command) else {
            return false;
        };
        left.remove(at);
    }
    left.is_empty()
}

/// Queues the answers of a re-read: `operations`, no follow-up, the caps 2000 and 5.
fn answer_re_read(fake: &FakeOperations, operations: &[&str]) {
    fake.answer_operations(Ok(operations
        .iter()
        .map(|id| operation(id, OperationScope::Row))
        .collect()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
}

fn updated(seq: u64) -> Action {
    event(seq, EventKind::PromptOperationsUpdated {})
}

#[gpui_kit::test]
fn a_connected_shell_reads_the_four_lists(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.answer_connect();
    let opened = open(cx, fake);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent, &connect_reads()),
        "the connect's reads: {sent:?}"
    );
    assert_eq!(CALLS_READ, 200);
    let held = model(cx, &opened);
    assert!(held.known());
    assert!(held.follow_ups_known());
    assert_eq!(held.caps(), Some(caps(Some(2000), Some(5))));
    assert_eq!(held.operations().len(), 2);
    assert!(held.operations_current());
    assert!(!held.reading());
    assert_eq!(read_state(cx, &opened), OperationsReadState::Idle);
    assert_eq!(caps_failure(cx, &opened), None);
}

#[gpui_kit::test]
fn a_failed_read_leaves_the_lists_unknown(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.answer_operations(Err(FakeOperations::api_error(
        500,
        "internal",
        STORE_SENTENCE,
    )));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let opened = open(cx, fake);
    let held = model(cx, &opened);
    assert!(!held.known(), "a refused list is unknown, never empty");
    assert!(!held.operations_current());
    assert_eq!(held.failure(), Some(STORE_SENTENCE));
    assert!(held.follow_ups_known());
    assert_eq!(held.caps(), Some(caps(Some(2000), Some(5))));
    assert_eq!(
        read_state(cx, &opened),
        OperationsReadState::Failed(STORE_SENTENCE.into())
    );
    assert_eq!(caps_failure(cx, &opened), None);

    // Try again: the operations answer, the follow-ups and the caps are
    // refused (a store failure's fixed sentence). A list a read could not
    // get is unknown, and the caps' failure is kept apart.
    opened
        .fake
        .answer_operations(Ok(vec![operation("op1", OperationScope::Row)]));
    opened.fake.answer_follow_ups(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    opened.fake.answer_caps(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    read_again(cx, &opened);
    let held = model(cx, &opened);
    assert!(held.known());
    assert!(held.operations_current());
    assert!(!held.follow_ups_known());
    assert_eq!(held.caps(), None);
    assert_eq!(read_state(cx, &opened), OperationsReadState::Idle);
    assert_eq!(caps_failure(cx, &opened).as_deref(), Some("internal error"));

    // A read that answers the caps clears their failure.
    answer_re_read(&opened.fake, &["op1"]);
    read_again(cx, &opened);
    assert_eq!(model(cx, &opened).caps(), Some(caps(Some(2000), Some(5))));
    assert_eq!(caps_failure(cx, &opened), None);
}

#[gpui_kit::test]
fn a_silent_daemon_is_given_up_after_the_command_timeout(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.hold_answers();
    let opened = open(cx, fake);
    assert_eq!(read_state(cx, &opened), OperationsReadState::Reading);
    advance(cx, &opened, TIMEOUT);
    let held = model(cx, &opened);
    assert!(!held.known());
    assert!(!held.follow_ups_known());
    assert_eq!(held.caps(), None);
    assert_eq!(
        read_state(cx, &opened),
        OperationsReadState::Failed(DAEMON_SILENT_TEXT.into())
    );
    assert_eq!(
        caps_failure(cx, &opened).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    // A failed read is not tried again by itself.
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(opened.fake.sent().len(), 4, "a failed read was tried again");
}

#[gpui_kit::test]
fn an_event_during_a_read_leaves_its_answer_not_current_and_reads_once_more(
    cx: &mut TestAppContext,
) {
    let fake = FakeOperations::default();
    fake.hold_answers();
    fake.answer_connect();
    let opened = open(cx, fake);
    dispatch(cx, &opened, updated(1));
    // The read begun before the event answers with the list as it was.
    opened.fake.release();
    frame(cx, opened.window);
    let held = model(cx, &opened);
    assert!(held.known());
    assert!(
        !held.operations_current(),
        "a read begun before the event made the list current"
    );
    assert_eq!(opened.fake.sent().len(), 4);
    answer_re_read(&opened.fake, &["op1", "op2"]);
    advance(cx, &opened, REREAD_GAP);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[4..], &re_reads()),
        "the read after the event: {sent:?}"
    );
    assert!(model(cx, &opened).operations_current());
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(opened.fake.sent().len(), 7, "read again with nothing asked");
}

#[gpui_kit::test]
fn try_again_does_nothing_while_a_read_is_out(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.hold_answers();
    let opened = open(cx, fake);
    read_again(cx, &opened);
    assert_eq!(opened.fake.sent().len(), 4);
    assert_eq!(read_state(cx, &opened), OperationsReadState::Reading);
}

#[gpui_kit::test]
fn try_again_does_nothing_while_disconnected(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.answer_connect();
    let opened = open(cx, fake);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    let (changes, _changes) = told(cx, &opened.shell);
    read_again(cx, &opened);
    assert_eq!(opened.fake.sent().len(), 4);
    assert_eq!(read_state(cx, &opened), OperationsReadState::Idle);
    assert_eq!(changes.get(), 0, "a read began while disconnected");
}

#[gpui_kit::test]
fn try_again_does_nothing_with_no_commands(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions::default();
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    let watch = shell.read_with(cx, |shell, _| operations_watch(shell));
    let (changes, _changes) = told(cx, &shell);
    watch.update(cx, |watch, cx| watch.read_again(cx));
    frame(cx, window);
    assert_eq!(changes.get(), 0, "a read began with no commands");
    let read = watch.read_with(cx, |watch, _| watch.read().clone());
    assert_eq!(read, OperationsReadState::Idle);
}

#[gpui_kit::test]
fn an_event_reads_again_once_after_the_gap(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.answer_connect();
    answer_re_read(&fake, &["op3"]);
    let opened = open(cx, fake);
    assert_eq!(opened.fake.sent().len(), 4);
    // Two events within one second of the connect's read.
    dispatch(cx, &opened, updated(1));
    advance(cx, &opened, Duration::from_millis(500));
    dispatch(cx, &opened, updated(2));
    assert!(!model(cx, &opened).operations_current());
    advance(cx, &opened, Duration::from_millis(1_400));
    assert_eq!(opened.fake.sent().len(), 4, "read again before the gap");
    // The gap since the first read began has passed: one re-read.
    advance(cx, &opened, Duration::from_millis(100));
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[4..], &re_reads()),
        "the re-read's commands: {sent:?}"
    );
    let held = model(cx, &opened);
    assert!(held.operations_current());
    assert_eq!(held.operations()[0].id, "op3");
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(opened.fake.sent().len(), 7, "read again with nothing asked");
}

#[gpui_kit::test]
fn a_re_read_keeps_the_calls_held(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_re_read(&fake, &["op1"]);
    fake.answer_calls(Ok(vec![call(1, CallState::Started, by_hand_on(1))]));
    answer_re_read(&fake, &["op1", "op2"]);
    let opened = open(cx, fake);
    assert_eq!(model(cx, &opened).calls().len(), 1);
    dispatch(cx, &opened, updated(1));
    advance(cx, &opened, REREAD_GAP);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[4..], &re_reads()),
        "the re-read's commands: {sent:?}"
    );
    let held = model(cx, &opened);
    assert_eq!(held.operations().len(), 2, "the re-read was not loaded");
    assert_eq!(held.calls().len(), 1);
}

#[gpui_kit::test]
fn a_dropped_connection_gives_up_the_reads(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.hold_answers();
    fake.answer_connect();
    let opened = open(cx, fake);
    assert_eq!(read_state(cx, &opened), OperationsReadState::Reading);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(read_state(cx, &opened), OperationsReadState::Idle);
    let held = model(cx, &opened);
    assert!(!held.known() && !held.follow_ups_known() && held.caps().is_none());
    // The answers come late: nothing is dispatched for the reads given up.
    let (changes, _changes) = told(cx, &opened.shell);
    opened.fake.release();
    frame(cx, opened.window);
    advance(cx, &opened, TIMEOUT);
    assert_eq!(changes.get(), 0, "a read given up was applied");
    let held = model(cx, &opened);
    assert!(!held.known() && !held.follow_ups_known() && held.caps().is_none());
    assert_eq!(read_state(cx, &opened), OperationsReadState::Idle);

    // Connected and read, then dropped: what is held stays, not current.
    opened.fake.answer_connect();
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert!(model(cx, &opened).operations_current());
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    let held = model(cx, &opened);
    assert!(!held.operations_current());
    assert!(held.known());
    assert_eq!(held.operations().len(), 2);
    assert_eq!(held.caps(), Some(caps(Some(2000), Some(5))));
    // Nothing is read while disconnected.
    let sent = opened.fake.sent().len();
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(opened.fake.sent().len(), sent);

    // The next connect reads the four lists once, and its answer makes the
    // operations current again.
    answer_re_read(&opened.fake, &["op3"]);
    opened.fake.answer_calls(Ok(Vec::new()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[8..], &connect_reads()),
        "the reconnect's reads: {sent:?}"
    );
    let held = model(cx, &opened);
    assert!(held.operations_current());
    assert_eq!(held.operations()[0].id, "op3");
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(
        opened.fake.sent().len(),
        12,
        "read again with nothing asked"
    );
}

#[gpui_kit::test]
fn the_first_read_after_a_reconnect_reads_the_calls_whatever_begins_it(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.answer_connect();
    let opened = open(cx, fake);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    advance(cx, &opened, REREAD_GAP);
    // A call's event and the reconnect in one go: the model's change wakes
    // the watch before the connect does, while the drop's mark asks for a
    // read.
    opened.fake.answer_connect();
    let started = call(1, CallState::Started, by_hand_on(1));
    opened.state.update(cx, |state, cx| {
        state.dispatch(event(1, EventKind::OperationCallUpdated(started)), cx);
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
    });
    frame(cx, opened.window);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[4..], &connect_reads()),
        "the reconnect's reads: {sent:?}"
    );
    assert!(model(cx, &opened).operations_current());
}

#[gpui_kit::test]
fn a_silent_connect_s_try_again_reads_the_calls(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    fake.hold_answers();
    let opened = open(cx, fake);
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        read_state(cx, &opened),
        OperationsReadState::Failed(DAEMON_SILENT_TEXT.into())
    );
    // The reads given up get no answer from the queues filled after this.
    opened.fake.release();
    frame(cx, opened.window);
    opened.fake.answer_connect();
    read_again(cx, &opened);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[4..], &connect_reads()),
        "Try again's reads: {sent:?}"
    );
    assert!(model(cx, &opened).operations_current());
    // The calls answered: the next read is the three lists.
    answer_re_read(&opened.fake, &["op1"]);
    read_again(cx, &opened);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[8..], &re_reads()),
        "the next read's commands: {sent:?}"
    );
}

#[gpui_kit::test]
fn a_refused_calls_read_is_asked_again_by_the_next_read(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    answer_re_read(&fake, &["op1"]);
    fake.answer_calls(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    answer_re_read(&fake, &["op1"]);
    fake.answer_calls(Ok(vec![call(1, CallState::Started, by_hand_on(1))]));
    answer_re_read(&fake, &["op1"]);
    let opened = open(cx, fake);
    assert!(model(cx, &opened).calls().is_empty());
    dispatch(cx, &opened, updated(1));
    advance(cx, &opened, REREAD_GAP);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[4..], &connect_reads()),
        "the re-read's commands: {sent:?}"
    );
    assert_eq!(model(cx, &opened).calls().len(), 1);
    dispatch(cx, &opened, updated(2));
    advance(cx, &opened, REREAD_GAP);
    let sent = opened.fake.sent();
    assert!(
        same_commands(&sent[8..], &re_reads()),
        "the next re-read's commands: {sent:?}"
    );
}

#[test]
fn the_watch_reads_and_starts_nothing_else() {
    let path = helmsmith_test_support::repo_root()
        .join("crates/features/operations/desktop/src/views/operations_watch.rs");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("could not read the watch: {e}"));
    for name in [
        "start_call",
        "preview_call",
        "set_operation_caps",
        "set_monitor_on_alert",
        "remove_monitor_on_alert",
        "create_prompt_operation",
        "update_prompt_operation",
        "delete_prompt_operation",
    ] {
        assert!(!text.contains(name), "the watch names {name}");
    }
    for read in [
        ".prompt_operations()",
        ".monitor_follow_ups()",
        ".operation_caps()",
        ".operation_calls(",
    ] {
        assert!(text.contains(read), "the watch does not send {read}");
    }
}
