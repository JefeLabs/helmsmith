//! The notices of a routine's runs: a live run update the person did not
//! make is told through the notifier (a fake here: nothing reaches the
//! operating system), a burst as three and a count, each tagged by its run;
//! a read, and the person's own acts, tell nothing.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{event, FakeNotifier};
use common::routines::{routine, run, FakeRoutines};
use common::steps::frame;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::routines::RoutinesAction;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::routines_watch::{REREAD_GAP, TELL_WINDOW};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::routine::{
    Routine, RoutineRun, RoutineRunsPage, RunReason, RunState, StartedBy,
};

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    notifier: Rc<FakeNotifier>,
    start: Routine,
}

/// A connected shell holding one routine, its list read.
fn opened(cx: &mut TestAppContext) -> Opened {
    let start = routine("Start of day");
    let fake = FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z");
    let notifier = Rc::new(FakeNotifier::default());
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake)),
        notifier: Some(notifier.clone()),
        command_timeout: Some(Duration::from_secs(60)),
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
        state,
        notifier,
        start,
    }
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// `run` as the daemon publishes it.
fn updated(cx: &mut TestAppContext, opened: &Opened, run: &RoutineRun, seq: u64) {
    dispatch(
        cx,
        opened,
        event(seq, EventKind::RoutineRunUpdated(Box::new(run.clone()))),
    );
}

fn told(cx: &mut TestAppContext, opened: &Opened) {
    cx.executor().advance_clock(TELL_WINDOW);
    frame(cx, opened.window);
}

fn ended(start: &Routine, state: RunState, reason: RunReason) -> RoutineRun {
    let mut made = run(start.id, state, "2027-01-10T08:50:00Z");
    made.reason_code = Some(reason);
    made.reason = Some(reason.sentence().to_owned());
    made
}

#[gpui_kit::test]
fn a_scheduled_run_is_told(cx: &mut TestAppContext) {
    let opened = opened(cx);
    let started = run(opened.start.id, RunState::Started, "2027-01-10T08:50:00Z");
    updated(cx, &opened, &started, 2);
    assert!(
        opened.notifier.posted().is_empty(),
        "the burst is gathered first"
    );
    told(cx, &opened);
    let posted = opened.notifier.posted();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].tag, format!("routine-run-{}", started.id));
    assert_eq!(posted[0].title, "Start of day");
    assert_eq!(posted[0].body, "Started on schedule.");
}

#[gpui_kit::test]
fn a_burst_is_three_and_a_count(cx: &mut TestAppContext) {
    let opened = opened(cx);
    let runs: Vec<RoutineRun> = (0..5)
        .map(|_| ended(&opened.start, RunState::NotRun, RunReason::HeldTooLong))
        .collect();
    for (seq, made) in (2..).zip(&runs) {
        updated(cx, &opened, made, seq);
    }
    told(cx, &opened);
    let tags: Vec<String> = opened
        .notifier
        .posted()
        .into_iter()
        .map(|n| n.tag)
        .collect();
    let mut expected: Vec<String> = runs[2..]
        .iter()
        .map(|made| format!("routine-run-{}", made.id))
        .collect();
    expected.push("routine-runs-more".into());
    assert_eq!(tags, expected, "the newest three, then the count");
    let posted = opened.notifier.posted();
    assert_eq!(posted[3].body, "2 more routine runs");
}

#[gpui_kit::test]
fn a_read_tells_nothing(cx: &mut TestAppContext) {
    let opened = opened(cx);
    let failed = ended(&opened.start, RunState::Failed, RunReason::SendRefused);
    dispatch(
        cx,
        &opened,
        Action::feature(RoutinesAction::RunsRead {
            routine: opened.start.id,
            page: RoutineRunsPage {
                runs: vec![failed.clone()],
                more: false,
            },
            older: false,
        }),
    );
    let mut now = run(opened.start.id, RunState::Started, "2027-01-10T08:55:00Z");
    now.started_by = StartedBy::Person;
    now.automatic = false;
    dispatch(
        cx,
        &opened,
        Action::feature(RoutinesAction::RunChanged(Box::new(failed))),
    );
    dispatch(cx, &opened, event(2, EventKind::RoutinesChanged {}));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, opened.window);
    // A person's own Run now, published live: its start is theirs.
    updated(cx, &opened, &now, 3);
    told(cx, &opened);
    assert!(opened.notifier.posted().is_empty());
}

#[gpui_kit::test]
fn a_later_state_replaces_the_notice(cx: &mut TestAppContext) {
    let opened = opened(cx);
    let mut made = run(opened.start.id, RunState::Started, "2027-01-10T08:50:00Z");
    updated(cx, &opened, &made, 2);
    told(cx, &opened);
    updated(cx, &opened, &made, 3);
    told(cx, &opened);
    assert_eq!(opened.notifier.posted().len(), 1, "once per state");
    made.state = RunState::Failed;
    made.reason_code = Some(RunReason::SendRefused);
    made.reason = Some(RunReason::SendRefused.sentence().to_owned());
    updated(cx, &opened, &made, 4);
    told(cx, &opened);
    let posted = opened.notifier.posted();
    assert_eq!(posted.len(), 2);
    assert_eq!(
        posted[0].tag, posted[1].tag,
        "the later notice replaces the first"
    );
    assert!(posted[1].body.starts_with("Could not start: "));
}

#[gpui_kit::test]
fn cancel_and_delete_tell_nothing(cx: &mut TestAppContext) {
    let opened = opened(cx);
    // A held run the person cancelled.
    let held = run(opened.start.id, RunState::Held, "2027-01-10T08:50:00Z");
    updated(cx, &opened, &held, 2);
    let mut cancelled = held;
    cancelled.state = RunState::NotRun;
    cancelled.reason_code = Some(RunReason::Cancelled);
    cancelled.reason = Some(RunReason::Cancelled.sentence().to_owned());
    updated(cx, &opened, &cancelled, 3);
    // A delete whose held runs end so.
    let deleted = ended(&opened.start, RunState::NotRun, RunReason::RoutineDeleted);
    updated(cx, &opened, &deleted, 4);
    let paused = ended(&opened.start, RunState::Skipped, RunReason::RoutinePaused);
    updated(cx, &opened, &paused, 5);
    told(cx, &opened);
    assert!(opened.notifier.posted().is_empty());
}

/// The review's M5: a run that changes twice in one burst is one notice, of
/// its newest state, and the count counts runs.
#[gpui_kit::test]
fn a_run_that_changes_twice_in_a_burst_is_one_notice(cx: &mut TestAppContext) {
    let opened = opened(cx);
    let mut made = run(opened.start.id, RunState::Started, "2027-01-10T08:50:00Z");
    updated(cx, &opened, &made, 2);
    made.state = RunState::Failed;
    made.reason_code = Some(RunReason::SendRefused);
    made.reason = Some(RunReason::SendRefused.sentence().to_owned());
    updated(cx, &opened, &made, 3);
    told(cx, &opened);
    let posted = opened.notifier.posted();
    assert_eq!(posted.len(), 1, "one run, one notice");
    assert!(posted[0].body.starts_with("Could not start: "));
}
