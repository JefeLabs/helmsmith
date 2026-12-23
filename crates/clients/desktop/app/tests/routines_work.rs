//! A routine's runs with work not yet pushed or merged, in the Routines
//! view: the detail's work line, the counted runs it opens (their chat,
//! their worktree through a fake `FolderShow`, or where it is), History's
//! marks, and when the work is read again.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use common::intents::intent;
use common::monitors::event;
use common::routines::{routine, run, studio_with_laptop, FakeRoutines, RoutineCommand};
use common::steps::{click, drawn, frame, label_of};
use common::ui::{agent, open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::{App, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::routine_work::{
    work_chat_id, work_show_id, work_where_id, WORK_LINE_ID, WORK_REREAD_GAP,
};
use helmsmith_desktop_app::app::views::run_history::history_work_id;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, AgentState};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::intent::{IntentState, Phase};
use helmsmith_protocol::routine::{
    Routine, RoutineRun, RoutineRunsPage, RoutineWork, RunState, WorkRun,
};
use helmsmith_routines_desktop::folder_show::FolderShow;

const BUTTON: &str = "full-view-routines";

/// The folders shown, in order.
#[derive(Clone, Default)]
struct FakeFolders(Rc<RefCell<Vec<PathBuf>>>);

impl FolderShow for FakeFolders {
    fn show(&self, path: &Path, _: &mut App) {
        self.0.borrow_mut().push(path.to_owned());
    }
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: FakeRoutines,
    folders: FakeFolders,
}

/// A connected shell holding `start`, whose History's first page holds
/// `runs` and whose work answers `work`; shown on this computer, or on the
/// build box when `remote`; the view opened.
fn opened_on(
    cx: &mut TestAppContext,
    start: &Routine,
    runs: Vec<RoutineRun>,
    work: RoutineWork,
    remote: bool,
) -> Opened {
    let fake = FakeRoutines::listing(vec![start.clone()], "2027-01-10T09:00:00Z");
    fake.answer_runs(Ok(RoutineRunsPage { runs, more: false }));
    fake.set_work(work);
    let folders = FakeFolders::default();
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        folder_show: Some(Rc::new(folders.clone())),
        // As the app's: a held read is out until it is released.
        command_timeout: Some(Duration::from_secs(60)),
        connection_info: Some(common::ui::fake_connection()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, build_box) = studio_with_laptop();
    show_runtime(
        cx,
        &state,
        &list,
        &studio,
        if remote { &build_box } else { &laptop },
    );
    frame(cx, window);
    click(cx, window, BUTTON);
    Opened {
        window,
        shell,
        state,
        fake,
        folders,
    }
}

fn opened(
    cx: &mut TestAppContext,
    start: &Routine,
    runs: Vec<RoutineRun>,
    work: RoutineWork,
) -> Opened {
    opened_on(cx, start, runs, work, false)
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn pass(cx: &mut TestAppContext, opened: &Opened, d: Duration) {
    cx.executor().advance_clock(d);
    frame(cx, opened.window);
}

fn work_reads(opened: &Opened) -> usize {
    opened.fake.count(|c| matches!(c, RoutineCommand::Work(_)))
}

/// `run` counted, its agent `agent`.
fn counted(run: &RoutineRun, agent: AgentId, open: bool) -> WorkRun {
    WorkRun {
        run: run.id,
        created_at: run.created_at,
        intent: run
            .intent_id
            .unwrap_or_else(|| panic!("a run with an intent")),
        agent,
        agent_open: open,
    }
}

fn work(waiting: Vec<WorkRun>, unread: Vec<WorkRun>, more: bool) -> RoutineWork {
    RoutineWork {
        looked_at: u32::try_from(waiting.len() + unread.len()).unwrap_or(0),
        waiting,
        unread,
        more,
    }
}

/// A started run of `start` with an intent of its own, made `when`.
fn started(start: &Routine, when: &str) -> RoutineRun {
    let mut made = run(start.id, RunState::Started, when);
    made.intent_id = Some(intent("plan-the-day", IntentState::Sent, Phase::Review).id);
    made
}

/// `n` counted runs of `start`, each with an agent of its own.
fn many(start: &Routine, n: usize) -> Vec<WorkRun> {
    (0..n)
        .map(|_| {
            counted(
                &started(start, "2027-01-10T08:50:00Z"),
                AgentId::new(),
                false,
            )
        })
        .collect()
}

/// A run of `start` changed: a trigger.
fn run_changed(cx: &mut TestAppContext, opened: &Opened, start: &Routine, seq: u64) {
    let changed = run(start.id, RunState::Held, "2027-01-10T08:55:00Z");
    dispatch(
        cx,
        opened,
        event(seq, EventKind::RoutineRunUpdated(Box::new(changed))),
    );
}

#[gpui_kit::test]
fn the_detail_says_runs_with_work_waiting(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = opened(
        cx,
        &start,
        Vec::new(),
        work(many(&start, 1), Vec::new(), false),
    );
    assert_eq!(
        label_of(cx, opened.window, WORK_LINE_ID).as_deref(),
        Some("1 run with work waiting")
    );
    let cases = [
        (
            work(many(&start, 3), Vec::new(), false),
            "3 runs with work waiting",
        ),
        (
            work(many(&start, 3), many(&start, 1), false),
            "3 runs with work waiting. 1 run could not be read.",
        ),
        (
            work(many(&start, 50), Vec::new(), true),
            "At least 50 runs with work waiting",
        ),
    ];
    for (seq, (answer, said)) in (2..).zip(cases) {
        opened.fake.set_work(answer);
        run_changed(cx, &opened, &start, seq);
        pass(cx, &opened, WORK_REREAD_GAP);
        assert_eq!(
            label_of(cx, opened.window, WORK_LINE_ID).as_deref(),
            Some(said)
        );
    }
}

#[gpui_kit::test]
fn unread_alone_is_said(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = opened(
        cx,
        &start,
        Vec::new(),
        work(Vec::new(), many(&start, 2), false),
    );
    assert_eq!(
        label_of(cx, opened.window, WORK_LINE_ID).as_deref(),
        Some("2 runs could not be read.")
    );
}

#[gpui_kit::test]
fn no_work_no_line(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = opened(cx, &start, Vec::new(), work(Vec::new(), Vec::new(), false));
    assert_eq!(work_reads(&opened), 1, "the work was read");
    assert!(!drawn(cx, opened.window, WORK_LINE_ID));
}

#[gpui_kit::test]
fn an_open_run_s_line_opens_its_chat(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let sent = started(&start, "2027-01-10T08:50:00Z");
    let mut working = agent("Mercury");
    working.intent_id = sent.intent_id;
    let opened = opened(
        cx,
        &start,
        vec![sent.clone()],
        work(vec![counted(&sent, working.id, true)], Vec::new(), false),
    );
    dispatch(
        cx,
        &opened,
        Action::Snapshot {
            agents: vec![working.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    click(cx, opened.window, WORK_LINE_ID);
    click(cx, opened.window, work_chat_id(sent.id));
    let view = opened.shell.read_with(cx, |shell, cx| shell.full_view(cx));
    assert_eq!(view, None, "the view left");
    let active = opened
        .state
        .read_with(cx, |state, _| state.model().active_agent());
    assert_eq!(active, Some(working.id));
}

#[gpui_kit::test]
fn a_closed_run_s_line_shows_its_worktree(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let sent = started(&start, "2027-01-10T08:50:00Z");
    let mut closed = agent("Mercury");
    closed.worktree_path = "/scratch/worktrees/mercury".into();
    let opened = opened(
        cx,
        &start,
        vec![sent.clone()],
        work(vec![counted(&sent, closed.id, false)], Vec::new(), false),
    );
    opened.fake.answer_agent(Ok(closed.clone()));
    click(cx, opened.window, WORK_LINE_ID);
    assert!(
        !drawn(cx, opened.window, work_chat_id(sent.id)),
        "its agent is closed"
    );
    click(cx, opened.window, work_show_id(sent.id));
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::RunAgent(closed.id)),
        1
    );
    assert_eq!(*opened.folders.0.borrow(), [closed.worktree_path]);
}

#[gpui_kit::test]
fn a_closed_run_on_another_machine_says_where_its_worktree_is(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let sent = started(&start, "2027-01-10T08:50:00Z");
    let opened = opened_on(
        cx,
        &start,
        vec![sent.clone()],
        work(
            vec![counted(&sent, AgentId::new(), false)],
            Vec::new(),
            false,
        ),
        true,
    );
    click(cx, opened.window, WORK_LINE_ID);
    assert!(!drawn(cx, opened.window, work_show_id(sent.id)));
    assert_eq!(
        label_of(cx, opened.window, work_where_id(sent.id)).as_deref(),
        Some("Its worktree is on build box.")
    );
}

#[gpui_kit::test]
fn history_marks_the_runs_with_work_waiting(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let waits = started(&start, "2027-01-10T08:50:00Z");
    let clean = started(&start, "2027-01-09T08:50:00Z");
    let opened = opened(
        cx,
        &start,
        vec![waits.clone(), clean.clone()],
        work(
            vec![counted(&waits, AgentId::new(), false)],
            Vec::new(),
            false,
        ),
    );
    assert!(drawn(cx, opened.window, history_work_id(waits.id)));
    assert!(!drawn(cx, opened.window, history_work_id(clean.id)));
}

#[gpui_kit::test]
fn the_work_is_read_again_when_a_run_changes(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = opened(cx, &start, Vec::new(), work(Vec::new(), Vec::new(), false));
    assert_eq!(work_reads(&opened), 1);
    run_changed(cx, &opened, &start, 2);
    pass(cx, &opened, WORK_REREAD_GAP - Duration::from_secs(1));
    assert_eq!(work_reads(&opened), 1, "not before the gap");
    pass(cx, &opened, Duration::from_secs(1));
    assert_eq!(work_reads(&opened), 2, "once after the gap");
    pass(cx, &opened, WORK_REREAD_GAP * 3);
    assert_eq!(work_reads(&opened), 2, "and only once");
}

#[gpui_kit::test]
fn a_busy_agent_does_not_read_the_work_again_and_again(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let sent = started(&start, "2027-01-10T08:50:00Z");
    let mut busy = agent("Mercury");
    busy.intent_id = sent.intent_id;
    busy.state = AgentState::Working;
    let opened = opened(cx, &start, vec![sent], work(Vec::new(), Vec::new(), false));
    dispatch(
        cx,
        &opened,
        Action::Snapshot {
            agents: vec![busy.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    for seq in 2..22 {
        let mut update: Agent = busy.clone();
        update.name = format!("Mercury {seq}");
        dispatch(cx, &opened, event(seq, EventKind::AgentUpdated(update)));
    }
    pass(cx, &opened, WORK_REREAD_GAP * 2);
    assert_eq!(
        work_reads(&opened),
        1,
        "twenty updates while it works: no read"
    );
    let mut idle = busy;
    idle.state = AgentState::Idle;
    dispatch(cx, &opened, event(22, EventKind::AgentUpdated(idle)));
    pass(cx, &opened, WORK_REREAD_GAP);
    assert_eq!(
        work_reads(&opened),
        2,
        "its turn ended: one read after the gap"
    );
}

#[gpui_kit::test]
fn no_second_work_read_while_one_is_out(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = opened(cx, &start, Vec::new(), work(Vec::new(), Vec::new(), false));
    assert_eq!(work_reads(&opened), 1);
    opened.fake.hold_answers();
    run_changed(cx, &opened, &start, 2);
    pass(cx, &opened, WORK_REREAD_GAP);
    assert_eq!(work_reads(&opened), 2, "the second read is out");
    run_changed(cx, &opened, &start, 3);
    pass(cx, &opened, WORK_REREAD_GAP * 2);
    assert_eq!(work_reads(&opened), 2, "none while it is out");
    opened.fake.release();
    frame(cx, opened.window);
    pass(cx, &opened, WORK_REREAD_GAP);
    assert_eq!(work_reads(&opened), 3, "the trigger it held is read once");
    pass(cx, &opened, WORK_REREAD_GAP * 2);
    assert_eq!(work_reads(&opened), 3);
}

#[gpui_kit::test]
fn nothing_is_read_while_the_view_is_closed(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = opened(cx, &start, Vec::new(), work(Vec::new(), Vec::new(), false));
    assert_eq!(work_reads(&opened), 1);
    let chrome = opened
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone());
    chrome.update(cx, |chrome, cx| chrome.leave_full_view(cx));
    frame(cx, opened.window);
    run_changed(cx, &opened, &start, 2);
    pass(cx, &opened, WORK_REREAD_GAP * 3);
    assert_eq!(work_reads(&opened), 1);
}
