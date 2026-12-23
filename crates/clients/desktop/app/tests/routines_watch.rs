//! Headless checks of the watch that reads a daemon's routines for the
//! shell's model: the read at connect, a reconnect's read, a burst of
//! `routines_changed` read once (and once more after the gap when one came
//! while a read was out), and nothing read while disconnected.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::event;
use common::routines::{routine, FakeRoutines, RoutineCommand};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::accessors::RoutinesOf;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::routines_watch::REREAD_GAP;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;

const TIMEOUT: Duration = Duration::from_secs(5);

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
    fake: FakeRoutines,
}

/// An offline shell whose routine commands are `fake`, connected when
/// `connected`.
fn open(cx: &mut TestAppContext, fake: FakeRoutines, connected: bool) -> Opened {
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    if connected {
        options
            .model
            .apply(Action::ConnectionChanged(Connection::Connected));
    }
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

fn reads(opened: &Opened) -> usize {
    opened.fake.count(|c| *c == RoutineCommand::Routines)
}

fn known(cx: &mut TestAppContext, opened: &Opened) -> Option<usize> {
    opened.shell.read_with(cx, |shell, cx| {
        shell
            .services()
            .routines()
            .read(cx)
            .model()
            .routines()
            .map(<[_]>::len)
    })
}

#[gpui_kit::test]
fn the_routines_are_read_at_connect(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![routine("Start of day")], "2027-01-10T09:00:00Z");
    let opened = open(cx, fake, true);
    assert_eq!(reads(&opened), 1, "read once at connect");
    assert_eq!(known(cx, &opened), Some(1));

    let fake = FakeRoutines::listing(vec![routine("Triage")], "2027-01-10T09:00:00Z");
    let later = open(cx, fake, false);
    assert_eq!(reads(&later), 0);
    dispatch(cx, &later, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(reads(&later), 1, "read when the connection comes");
    assert_eq!(known(cx, &later), Some(1));
}

#[gpui_kit::test]
fn a_reconnect_reads_again(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![routine("Start of day")], "2027-01-10T09:00:00Z");
    let opened = open(cx, fake, true);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(reads(&opened), 2);
}

#[gpui_kit::test]
fn a_burst_of_routines_changed_is_read_once(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![routine("Start of day")], "2027-01-10T09:00:00Z");
    let opened = open(cx, fake, true);
    advance(cx, &opened, REREAD_GAP);
    for seq in 1..=3 {
        dispatch(cx, &opened, event(seq, EventKind::RoutinesChanged {}));
        advance(cx, &opened, Duration::from_millis(300));
    }
    assert_eq!(reads(&opened), 2, "three events in a second are one read");

    // One more event while a read is out: exactly one read follows it,
    // no sooner than the gap.
    opened.fake.hold_answers();
    advance(cx, &opened, REREAD_GAP);
    dispatch(cx, &opened, event(4, EventKind::RoutinesChanged {}));
    assert_eq!(reads(&opened), 3, "the fourth event's read is out");
    dispatch(cx, &opened, event(5, EventKind::RoutinesChanged {}));
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(
        reads(&opened),
        3,
        "not while one is out, nor before the gap"
    );
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(reads(&opened), 4, "once more after the gap");
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(reads(&opened), 4, "and only once");
}

#[gpui_kit::test]
fn nothing_is_read_while_disconnected(cx: &mut TestAppContext) {
    let fake = FakeRoutines::listing(vec![routine("Start of day")], "2027-01-10T09:00:00Z");
    let opened = open(cx, fake, true);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    advance(cx, &opened, REREAD_GAP);
    dispatch(cx, &opened, event(1, EventKind::RoutinesChanged {}));
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(reads(&opened), 1, "only the first connect's read");
    assert_eq!(known(cx, &opened), Some(1), "what was read stays");
}
