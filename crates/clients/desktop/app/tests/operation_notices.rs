//! Headless checks of the notifications the shell pushes when an automatic
//! run of a monitor's operation ends live: each told once, a storm told as
//! its newest three and one count (a later count replacing it), one burst
//! told one window after its first news, and nothing told for what a read brings,
//! for a replayed event, for a person's call, for a call still starting or
//! once the operations are not known.
//!
//! Every shell here is offline and connected, its operation commands a
//! [`FakeOperations`] that answered the connect's read; the events go through
//! the shell's dispatcher, and a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::event;
use common::operations::{automatic, by_hand_on, call, call_id, loaded, FakeOperations};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::operations::OperationsAction;
use helmsmith_desktop_app::app::operations::OperationsModel;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::alerts_watch::{REREAD_GAP, TELL_WINDOW};
use helmsmith_desktop_app::app::views::operations_watch::{call_notice_id, MORE_RUNS_NOTICE_ID};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::prompt_operation::{CallStarter, CallState, OperationCall};

const TIMEOUT: Duration = Duration::from_secs(5);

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
    out.unwrap_or_else(|| panic!("the window did not run the closure"))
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

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: FakeOperations,
}

/// How many notifications the window holds.
fn notifications(cx: &mut TestAppContext, opened: &Opened) -> usize {
    with_window(cx, opened.window, |window, cx| {
        window.notifications(cx).len()
    })
}

fn clear_notifications(cx: &mut TestAppContext, opened: &Opened) {
    with_window(cx, opened.window, |window, cx| {
        window.clear_notifications(cx)
    });
    frame(cx, opened.window);
}

/// Queues the answers of one read of the operations, the follow-ups and the
/// caps: a read after the connect's leaves the calls out.
fn answer_lists(fake: &FakeOperations) {
    let read = loaded();
    fake.answer_operations(Ok(read.operations.unwrap_or_default()));
    fake.answer_follow_ups(Ok(read.follow_ups.unwrap_or_default()));
    fake.answer_caps(
        read.caps
            .ok_or_else(|| FakeOperations::api_error(500, "internal", "loaded() has no caps")),
    );
}

/// A fake that answers the connect's read with `calls`.
fn answering(calls: Vec<OperationCall>) -> FakeOperations {
    let fake = FakeOperations::default();
    answer_lists(&fake);
    fake.answer_calls(Ok(calls));
    fake
}

/// An offline shell, connected, at seq 5; its operation commands answer the
/// connect's read with `calls`, and the lists of three reads after it (news
/// marks the follow-ups stale, and a re-read finds the same lists).
fn open(cx: &mut TestAppContext, calls: Vec<OperationCall>) -> Opened {
    let fake = answering(calls);
    for _ in 0..3 {
        answer_lists(&fake);
    }
    open_with(cx, fake, Vec::new())
}

/// An offline shell, connected, at seq 5, that starts with the actions
/// `before`, and its operation commands `fake`.
fn open_with(cx: &mut TestAppContext, fake: FakeOperations, before: Vec<Action>) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        actions: before,
        ..Default::default()
    };
    options.model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 5,
    });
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

/// The events of `calls`, numbered from `seq` on, in one dispatch.
fn dispatch_calls(cx: &mut TestAppContext, opened: &Opened, seq: u64, calls: Vec<OperationCall>) {
    let actions: Vec<Action> = (seq..)
        .zip(calls)
        .map(|(seq, call)| event(seq, EventKind::OperationCallUpdated(call)))
        .collect();
    opened
        .state
        .update(cx, |state, cx| state.dispatch_all(actions, cx));
    frame(cx, opened.window);
}

fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, opened.window);
}

fn model(cx: &mut TestAppContext, opened: &Opened) -> OperationsModel {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().plugins().read(cx).operations().clone()
    })
}

/// One automatic call that started, at `seq`: after the window, exactly one
/// notice, which says so.
fn positive_control(cx: &mut TestAppContext, opened: &Opened, seq: u64) {
    dispatch_calls(
        cx,
        opened,
        seq,
        vec![call(99, CallState::Started, automatic(99))],
    );
    advance(cx, opened, TELL_WINDOW);
    assert_eq!(notifications(cx, opened), 1, "the control was not told");
    assert_eq!(
        text(cx, opened.window, call_notice_id(call_id(99))).as_deref(),
        Some("It is in the Agents list.")
    );
}

#[gpui_kit::test]
fn an_automatic_run_s_end_is_told_once(cx: &mut TestAppContext) {
    let opened = open(cx, Vec::new());
    assert!(model(cx, &opened).known());
    dispatch_calls(
        cx,
        &opened,
        6,
        vec![call(1, CallState::Started, automatic(1))],
    );
    assert_eq!(notifications(cx, &opened), 0, "told before the window ends");
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(
        text(cx, opened.window, call_notice_id(call_id(1))).as_deref(),
        Some("It is in the Agents list.")
    );
    assert_eq!(notifications(cx, &opened), 1);
    // The same end again at a new seq, and a person's call that changes the
    // list: nothing more.
    clear_notifications(cx, &opened);
    dispatch_calls(
        cx,
        &opened,
        7,
        vec![
            call(1, CallState::Started, automatic(1)),
            call(2, CallState::Started, CallStarter::Person),
        ],
    );
    advance(cx, &opened, TELL_WINDOW);
    assert!(model(cx, &opened).known());
    assert_eq!(model(cx, &opened).calls().len(), 2);
    assert_eq!(notifications(cx, &opened), 0, "told twice");
}

#[gpui_kit::test]
fn a_storm_tells_three_and_counts_the_rest(cx: &mut TestAppContext) {
    let opened = open(cx, Vec::new());
    for part in 0..5_u128 {
        let calls = (1..=100)
            .map(|n| part * 100 + n)
            .map(|n| call(n, CallState::NotRun, automatic(n)))
            .collect();
        let seq = 6 + u64::try_from(part * 100).unwrap_or_else(|e| panic!("a seq: {e}"));
        dispatch_calls(cx, &opened, seq, calls);
    }
    assert_eq!(notifications(cx, &opened), 0, "told before the window ends");
    advance(cx, &opened, TELL_WINDOW);
    for n in [498, 499, 500] {
        assert!(
            text(cx, opened.window, call_notice_id(call_id(n))).is_some(),
            "call {n} is not told"
        );
    }
    for n in [497, 1] {
        assert_eq!(
            text(cx, opened.window, call_notice_id(call_id(n))),
            None,
            "call {n} is told on its own"
        );
    }
    assert_eq!(
        text(cx, opened.window, MORE_RUNS_NOTICE_ID).as_deref(),
        Some(
            "497 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts."
        )
    );
    assert_eq!(notifications(cx, &opened), 4);
}

#[gpui_kit::test]
fn one_burst_waits_one_window_from_its_first_news(cx: &mut TestAppContext) {
    let opened = open(cx, Vec::new());
    dispatch_calls(
        cx,
        &opened,
        6,
        vec![call(1, CallState::NotRun, automatic(1))],
    );
    advance(cx, &opened, TELL_WINDOW - Duration::from_millis(50));
    dispatch_calls(
        cx,
        &opened,
        7,
        vec![call(2, CallState::Failed, automatic(2))],
    );
    assert_eq!(notifications(cx, &opened), 0, "told before the window ends");
    // The window that the first news began ends now: both are told in it.
    advance(cx, &opened, Duration::from_millis(50));
    assert_eq!(
        notifications(cx, &opened),
        2,
        "the second news restarted the wait"
    );
    for n in [1, 2] {
        assert!(
            text(cx, opened.window, call_notice_id(call_id(n))).is_some(),
            "call {n} is not told"
        );
    }
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(notifications(cx, &opened), 2, "a second tell pass ran");
}

#[gpui_kit::test]
fn a_later_count_replaces_the_earlier_one(cx: &mut TestAppContext) {
    let opened = open(cx, Vec::new());
    let ended = |numbers: std::ops::Range<u128>| {
        numbers
            .map(|n| call(n, CallState::NotRun, automatic(n)))
            .collect::<Vec<_>>()
    };
    dispatch_calls(cx, &opened, 6, ended(1..6));
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(notifications(cx, &opened), 4);
    assert_eq!(
        text(cx, opened.window, MORE_RUNS_NOTICE_ID).as_deref(),
        Some(
            "2 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts."
        )
    );
    dispatch_calls(cx, &opened, 11, ended(6..12));
    advance(cx, &opened, TELL_WINDOW);
    // Three more of their own; the count is the same notice, saying the new count.
    assert_eq!(notifications(cx, &opened), 7, "the count was not replaced");
    assert_eq!(
        text(cx, opened.window, MORE_RUNS_NOTICE_ID).as_deref(),
        Some(
            "3 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts."
        )
    );
}

#[gpui_kit::test]
fn a_load_and_a_reconnect_tell_nothing(cx: &mut TestAppContext) {
    let ended = || {
        (1..=3)
            .map(|n| call(n, CallState::NotRun, automatic(n)))
            .collect::<Vec<_>>()
    };
    let opened = open(cx, ended());
    assert_eq!(model(cx, &opened).calls().len(), 3);
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(notifications(cx, &opened), 0, "a connect's read was told");
    // Dropped and connected again: the read brings them again, each with a
    // reason the connect's copy lacks, so the held copies show it was loaded.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    let again: Vec<OperationCall> = ended()
        .into_iter()
        .map(|mut ended| {
            ended.reason = Some("not run: read again".into());
            ended
        })
        .collect();
    opened.fake.answer_calls(Ok(again));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    advance(cx, &opened, TELL_WINDOW);
    let held = model(cx, &opened);
    assert!(held.known() && held.operations_current());
    assert_eq!(held.calls().len(), 3);
    assert!(
        held.calls()
            .iter()
            .all(|call| call.reason.as_deref() == Some("not run: read again")),
        "the reconnect's calls were not loaded"
    );
    assert_eq!(notifications(cx, &opened), 0, "a reconnect's read was told");
    // An event replayed at a seq already seen.
    dispatch_calls(
        cx,
        &opened,
        5,
        vec![call(7, CallState::NotRun, automatic(7))],
    );
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(notifications(cx, &opened), 0, "a replayed event was told");
    positive_control(cx, &opened, 6);
}

#[gpui_kit::test]
fn a_person_s_call_and_a_starting_call_tell_nothing(cx: &mut TestAppContext) {
    let opened = open(cx, Vec::new());
    dispatch_calls(
        cx,
        &opened,
        6,
        vec![
            call(1, CallState::Started, CallStarter::Person),
            call(2, CallState::NotRun, by_hand_on(2)),
            call(3, CallState::Starting, automatic(3)),
        ],
    );
    advance(cx, &opened, TELL_WINDOW);
    assert!(model(cx, &opened).known());
    assert_eq!(model(cx, &opened).calls().len(), 3);
    assert_eq!(
        notifications(cx, &opened),
        0,
        "a call that is no news was told"
    );
    positive_control(cx, &opened, 9);
}

#[gpui_kit::test]
fn news_is_not_told_once_the_operations_are_not_known(cx: &mut TestAppContext) {
    // The re-read after the connect's: its operations are refused.
    let fake = answering(Vec::new());
    fake.answer_operations(Err(FakeOperations::api_error(
        500,
        "internal",
        "cannot read",
    )));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Err(FakeOperations::api_error(
        500,
        "internal",
        "cannot read",
    )));
    let opened = open_with(cx, fake, Vec::new());
    // Past the gap, the news's re-read starts at once and is refused before
    // the window ends.
    advance(cx, &opened, REREAD_GAP);
    dispatch_calls(
        cx,
        &opened,
        6,
        vec![call(1, CallState::NotRun, automatic(1))],
    );
    assert!(!model(cx, &opened).known(), "the re-read was not refused");
    assert_eq!(model(cx, &opened).last_serial(), 1, "the end was no news");
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(notifications(cx, &opened), 0, "told while not known");
}

#[gpui_kit::test]
fn news_held_before_the_shell_opened_is_not_told(cx: &mut TestAppContext) {
    let fake = answering(Vec::new());
    for _ in 0..3 {
        answer_lists(&fake);
    }
    let before = vec![
        Action::feature(OperationsAction::Read(loaded())),
        event(
            6,
            EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))),
        ),
    ];
    let opened = open_with(cx, fake, before);
    assert_eq!(model(cx, &opened).last_serial(), 1, "no news was held");
    advance(cx, &opened, TELL_WINDOW);
    assert!(model(cx, &opened).known());
    assert_eq!(notifications(cx, &opened), 0, "news from before was told");
    positive_control(cx, &opened, 7);
}
