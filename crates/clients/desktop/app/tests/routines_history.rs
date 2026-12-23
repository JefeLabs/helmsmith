//! A routine's History in the Routines view: its pages, a live run update,
//! a reconnect's read, Cancel of a held and of a queued run, the links to
//! the intent and the chat, and runs-seen sent when the view opens and is
//! left, with the daemon's read time, so the button's mark clears for what
//! the person saw.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::intents::intent;
use common::monitors::event;
use common::routines::{
    api_error, at, listing, open_first, routine, run, studio_with_laptop, FakeRoutines,
    RoutineCommand,
};
use common::steps::{click, drawn, frame, label_of};
use common::ui::{agent, open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::routines_watch::REREAD_GAP;
use helmsmith_desktop_app::app::views::run_history::{
    history_cancel_id, history_chat_id, history_intent_id, history_said_id, history_sentence_id,
    SHOW_OLDER_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::intent::{IntentState, Phase};
use helmsmith_protocol::routine::{Routine, RoutineRun, RoutineRunsPage, RunReason, RunState};

const MARK: &str = "full-view-routines-mark";

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: FakeRoutines,
}

/// A connected shell holding `routines`, read at `read_at`, the view not
/// opened yet; the first page of History answers `first`.
fn shell(
    cx: &mut TestAppContext,
    routines: Vec<Routine>,
    read_at: &str,
    first: Vec<RoutineRun>,
) -> Opened {
    let fake = FakeRoutines::listing(routines, read_at);
    fake.answer_runs(Ok(RoutineRunsPage {
        runs: first,
        more: false,
    }));
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(Duration::from_secs(5)),
        connection_info: Some(common::ui::fake_connection()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

fn opened(cx: &mut TestAppContext, routines: Vec<Routine>, first: Vec<RoutineRun>) -> Opened {
    let opened = shell(cx, routines, "2027-01-10T09:00:00Z", first);
    open_first(cx, opened.window, &opened.shell);
    opened
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn seen_sent(opened: &Opened) -> Vec<chrono::DateTime<chrono::Utc>> {
    opened
        .fake
        .sent()
        .into_iter()
        .filter_map(|c| match c {
            RoutineCommand::RunsSeen(until) => Some(until),
            _ => None,
        })
        .collect()
}

/// The list read again as `list` says, after a `routines_changed`.
fn changed(
    cx: &mut TestAppContext,
    opened: &Opened,
    routines: Vec<Routine>,
    read_at: &str,
    seq: u64,
) {
    opened.fake.set_list(listing(routines, read_at));
    cx.executor().advance_clock(REREAD_GAP);
    dispatch(cx, opened, event(seq, EventKind::RoutinesChanged {}));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, opened.window);
}

fn failed(routine: &Routine, when: &str) -> RoutineRun {
    let mut made = run(routine.id, RunState::NotRun, when);
    made.reason_code = Some(RunReason::HeldTooLong);
    made.reason = Some(RunReason::HeldTooLong.sentence().into());
    made
}

#[gpui_kit::test]
fn history_reads_the_selected_routine_s_runs(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let held = run(start.id, RunState::Held, "2027-01-10T08:50:00Z");
    let opened = opened(cx, vec![start.clone()], vec![held.clone()]);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Runs(start.id, None)),
        1
    );
    assert_eq!(
        label_of(cx, opened.window, history_sentence_id(held.id)).as_deref(),
        Some("Waiting to start")
    );
}

#[gpui_kit::test]
fn show_older_reads_the_next_page(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let newest = run(start.id, RunState::Started, "2027-01-10T08:50:00Z");
    let older = run(start.id, RunState::Missed, "2027-01-09T08:50:00Z");
    let opened = shell(
        cx,
        vec![start.clone()],
        "2027-01-10T09:00:00Z",
        vec![newest.clone()],
    );
    // A first page that is the last offers no Show older.
    opened.fake.answer_runs(Ok(RoutineRunsPage {
        runs: vec![older.clone()],
        more: false,
    }));
    open_first(cx, opened.window, &opened.shell);
    assert!(
        !drawn(cx, opened.window, SHOW_OLDER_ID),
        "no more after a last page"
    );
    let paged = paged_shell(cx, start.clone(), newest.clone(), older.clone());
    click(cx, paged.window, SHOW_OLDER_ID);
    assert_eq!(
        paged
            .fake
            .count(|c| *c == RoutineCommand::Runs(start.id, Some(newest.id))),
        1
    );
    assert!(
        drawn(cx, paged.window, history_sentence_id(older.id)),
        "the older page is added"
    );
    assert!(!drawn(cx, paged.window, SHOW_OLDER_ID));
}

/// The view open on `start`, whose first page holds `newest` with more, and
/// whose next page holds `older`.
fn paged_shell(
    cx: &mut TestAppContext,
    start: Routine,
    newest: RoutineRun,
    older: RoutineRun,
) -> Opened {
    let fake = FakeRoutines::listing(vec![start], "2027-01-10T09:00:00Z");
    fake.answer_runs(Ok(RoutineRunsPage {
        runs: vec![newest],
        more: true,
    }));
    fake.answer_runs(Ok(RoutineRunsPage {
        runs: vec![older],
        more: false,
    }));
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    open_first(cx, window, &shell);
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

#[gpui_kit::test]
fn a_live_run_update_changes_its_row(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let held = run(start.id, RunState::Held, "2027-01-10T08:50:00Z");
    let opened = opened(cx, vec![start.clone()], vec![held.clone()]);
    let mut started = held.clone();
    started.state = RunState::Started;
    dispatch(
        cx,
        &opened,
        event(2, EventKind::RoutineRunUpdated(Box::new(started))),
    );
    assert_eq!(
        label_of(cx, opened.window, history_sentence_id(held.id)).as_deref(),
        Some("Started")
    );
}

#[gpui_kit::test]
fn a_reconnect_reads_the_shown_history_again(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let held = run(start.id, RunState::Held, "2027-01-10T08:50:00Z");
    let opened = opened(cx, vec![start.clone()], vec![held.clone()]);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    // The run ended while the app was away: no event replays it.
    let mut ended = held.clone();
    ended.state = RunState::NotRun;
    opened.fake.answer_runs(Ok(RoutineRunsPage {
        runs: vec![ended],
        more: false,
    }));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(
        label_of(cx, opened.window, history_sentence_id(held.id)).as_deref(),
        Some("Not run")
    );
}

#[gpui_kit::test]
fn cancel_a_held_run(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let held = run(start.id, RunState::Held, "2027-01-10T08:50:00Z");
    let opened = opened(cx, vec![start.clone()], vec![held.clone()]);
    let mut cancelled = held.clone();
    cancelled.state = RunState::NotRun;
    cancelled.reason_code = Some(RunReason::Cancelled);
    cancelled.reason = Some(RunReason::Cancelled.sentence().into());
    opened.fake.answer_cancel(Ok(cancelled));
    click(cx, opened.window, history_cancel_id(held.id));
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Cancel(start.id, held.id)),
        1
    );
    assert_eq!(
        label_of(cx, opened.window, history_sentence_id(held.id)),
        Some(format!("Not run: {}", RunReason::Cancelled.sentence()))
    );
    assert!(!drawn(cx, opened.window, history_cancel_id(held.id)));
}

#[gpui_kit::test]
fn cancel_a_queued_run(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let queued_intent = intent("plan-the-day", IntentState::Queued, Phase::Review);
    let mut started = run(start.id, RunState::Started, "2027-01-10T08:50:00Z");
    started.intent_id = Some(queued_intent.id);
    let opened = opened(cx, vec![start.clone()], vec![started.clone()]);
    dispatch(cx, &opened, Action::IntentsLoaded(vec![queued_intent]));
    assert_eq!(
        label_of(cx, opened.window, history_sentence_id(started.id)).as_deref(),
        Some("Waiting to start")
    );
    opened
        .fake
        .answer_cancel(Ok(failed(&start, "2027-01-10T08:50:00Z")));
    click(cx, opened.window, history_cancel_id(started.id));
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Cancel(start.id, started.id)),
        1
    );
}

#[gpui_kit::test]
fn a_cancel_that_lost_the_race_says_so(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let held = run(start.id, RunState::Held, "2027-01-10T08:50:00Z");
    let opened = opened(cx, vec![start.clone()], vec![held.clone()]);
    let sentence = "This run already started.";
    opened
        .fake
        .answer_cancel(Err(api_error(409, "run_not_held", sentence)));
    click(cx, opened.window, history_cancel_id(held.id));
    assert_eq!(
        label_of(cx, opened.window, history_said_id(held.id)).as_deref(),
        Some(sentence)
    );
}

#[gpui_kit::test]
fn open_intent_leaves_the_view_and_shows_the_intent(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let sent = intent("plan-the-day", IntentState::Sent, Phase::Review);
    let mut started = run(start.id, RunState::Started, "2027-01-10T08:50:00Z");
    started.intent_id = Some(sent.id);
    let opened = opened(cx, vec![start], vec![started.clone()]);
    dispatch(cx, &opened, Action::IntentsLoaded(vec![sent]));
    click(cx, opened.window, history_intent_id(started.id));
    let (view, rail) = opened
        .shell
        .read_with(cx, |shell, cx| (shell.full_view(cx), shell.rail_active(cx)));
    assert_eq!(view, None, "the view left");
    assert_eq!(rail, Some(RailEntry::Intents));
}

#[gpui_kit::test]
fn open_chat_leaves_the_view_and_opens_the_agent(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let sent = intent("plan-the-day", IntentState::Sent, Phase::Review);
    let mut working = agent("Mercury");
    working.intent_id = Some(sent.id);
    let mut started = run(start.id, RunState::Started, "2027-01-10T08:50:00Z");
    started.intent_id = Some(sent.id);
    let opened = opened(cx, vec![start], vec![started.clone()]);
    dispatch(cx, &opened, Action::IntentsLoaded(vec![sent]));
    dispatch(
        cx,
        &opened,
        Action::Snapshot {
            agents: vec![working.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    click(cx, opened.window, history_chat_id(started.id));
    let view = opened.shell.read_with(cx, |shell, cx| shell.full_view(cx));
    assert_eq!(view, None, "the view left");
    let active = opened
        .state
        .read_with(cx, |state, _| state.model().active_agent());
    assert_eq!(active, Some(working.id));
}

#[gpui_kit::test]
fn a_closed_run_offers_its_intent_not_its_chat(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let resolved = intent("plan-the-day", IntentState::Resolved, Phase::Review);
    let mut started = run(start.id, RunState::Started, "2027-01-10T08:50:00Z");
    started.intent_id = Some(resolved.id);
    let opened = opened(cx, vec![start], vec![started.clone()]);
    dispatch(cx, &opened, Action::IntentsLoaded(vec![resolved]));
    assert!(drawn(cx, opened.window, history_intent_id(started.id)));
    assert!(!drawn(cx, opened.window, history_chat_id(started.id)));
}

#[gpui_kit::test]
fn opening_the_view_marks_runs_seen_and_the_mark_clears(cx: &mut TestAppContext) {
    let mut start = routine("Start of day");
    start.runs_need_you = 2;
    let opened = shell(cx, vec![start.clone()], "2027-01-10T09:00:00Z", Vec::new());
    assert!(drawn(cx, opened.window, MARK));
    assert!(
        seen_sent(&opened).is_empty(),
        "nothing before the view opens"
    );
    open_first(cx, opened.window, &opened.shell);
    assert_eq!(seen_sent(&opened), [at("2027-01-10T09:00:00Z")]);
    let mut cleared = start;
    cleared.runs_need_you = 0;
    changed(cx, &opened, vec![cleared], "2027-01-10T09:00:30Z", 2);
    assert!(!drawn(cx, opened.window, MARK), "the mark cleared");
}

#[gpui_kit::test]
fn runs_seen_uses_the_daemon_s_times(cx: &mut TestAppContext) {
    let mut start = routine("Start of day");
    start.runs_need_you = 1;
    let opened = shell(cx, vec![start], "2028-03-01T12:00:00Z", Vec::new());
    open_first(cx, opened.window, &opened.shell);
    assert_eq!(
        seen_sent(&opened),
        [at("2028-03-01T12:00:00Z")],
        "the daemon's read_at, never this computer's clock"
    );
}

/// Runs-seen sends the newest read's `read_at`, and the mark follows the
/// list the daemon then answers. Which runs runs-seen clears is the daemon's
/// to say: its `a_run_that_ended_after_a_newer_one_is_cleared_by_read_at`
/// pins it.
#[gpui_kit::test]
fn runs_seen_sends_the_newest_read_at_and_the_mark_follows(cx: &mut TestAppContext) {
    let mut a = routine("Start of day");
    a.runs_need_you = 1;
    let mut r2 = run(a.id, RunState::Started, "2027-01-11T09:00:00Z");
    r2.updated_at = at("2027-01-11T09:05:00Z");
    a.last_run = Some(r2);
    let mut b = routine("Triage");
    b.runs_need_you = 0;
    let opened = shell(
        cx,
        vec![b.clone(), a.clone()],
        "2027-01-11T20:05:00Z",
        Vec::new(),
    );
    assert!(drawn(cx, opened.window, MARK));
    open_first(cx, opened.window, &opened.shell);
    assert_eq!(seen_sent(&opened), [at("2027-01-11T20:05:00Z")]);
    a.runs_need_you = 0;
    changed(cx, &opened, vec![b, a], "2027-01-11T20:05:10Z", 2);
    assert!(!drawn(cx, opened.window, MARK));
}

/// A count the daemon raises after the view was opened shows again. That a
/// run changed after the read still counts is the daemon's to say: its
/// `a_run_that_changes_after_the_read_still_counts` pins it.
#[gpui_kit::test]
fn a_count_raised_after_the_look_shows_again(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = shell(cx, vec![start.clone()], "2027-01-10T09:00:00Z", Vec::new());
    open_first(cx, opened.window, &opened.shell);
    let mut later = start;
    later.runs_need_you = 1;
    changed(cx, &opened, vec![later], "2027-01-10T09:10:00Z", 2);
    assert!(
        drawn(cx, opened.window, MARK),
        "a run that changed after the read still counts"
    );
}

#[gpui_kit::test]
fn runs_seen_is_sent_on_open_and_leave_only(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = shell(cx, vec![start.clone()], "2027-01-10T09:00:00Z", Vec::new());
    open_first(cx, opened.window, &opened.shell);
    for (seq, read_at) in [
        (2, "2027-01-10T09:01:00Z"),
        (3, "2027-01-10T09:02:00Z"),
        (4, "2027-01-10T09:03:00Z"),
    ] {
        changed(cx, &opened, vec![start.clone()], read_at, seq);
    }
    assert_eq!(
        opened.fake.count(|c| *c == RoutineCommand::Routines),
        4,
        "three more reads"
    );
    assert_eq!(
        seen_sent(&opened).len(),
        1,
        "no send while the view is open"
    );
    open_first(cx, opened.window, &opened.shell);
    assert_eq!(
        seen_sent(&opened),
        [at("2027-01-10T09:00:00Z"), at("2027-01-10T09:03:00Z")],
        "and one at the leave"
    );
    let _ = SHOW_OLDER_ID;
}
