//! What the app logs of routines: ids, counts, states, reason codes and a
//! refusal's class; never a label, a prompt, a schedule line, a zone, a
//! repository's path, a preview's message, a run's reason or a daemon's
//! sentence. One test per flow, over one shared helper that sets the
//! routine up and reads the log.
//!
//! The capture is the process's global subscriber at TRACE, set once and
//! shared by the tests of this binary: each reads the whole log, which every
//! flow must keep clean. No failure message prints the log.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use common::routines::{api_error, at, routine, spec, studio_with_laptop, FakeRoutines};
use common::steps::{click, frame, with_window};
use common::ui::{open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::views::routine_form::CANCEL_ID;
use helmsmith_desktop_app::app::views::routines_view::{DETAIL_EDIT_ID, DETAIL_RUN_NOW_ID};
use helmsmith_desktop_app::app::views::run_preview::{PREVIEW_CANCEL_ID, PREVIEW_RUN_ID};
use helmsmith_desktop_app::app::views::schedule_fields::CUSTOM_ID;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Isolation, Repo, SourceControl};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::routine::{
    Routine, RoutineField, RoutineProblem, RunPreview, ScheduleCheck,
};

/// Words no log line may hold.
const NEVER: [&str; 7] = [
    "private-label",
    "private-prompt",
    "Chatham",
    "private-path",
    "private-message",
    "private-sentence",
    "private-reason",
];

/// Shows no folder: a closed run's worktree is shown through it.
struct NoFolders;

impl helmsmith_routines_desktop::folder_show::FolderShow for NoFolders {
    fn show(&self, _: &std::path::Path, _: &mut gpui_kit::App) {}
}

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

/// The capture, set as the global subscriber once.
fn capture() -> Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED
        .get_or_init(|| {
            let captured = Captured::default();
            let writer = captured.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
            captured
        })
        .clone()
}

/// That the log holds none of the private words.
fn assert_clean(captured: &Captured) {
    let text = captured.text();
    assert!(!text.is_empty(), "the capture heard the app");
    for word in NEVER {
        assert!(!text.contains(word), "a log line holds {word:?}");
    }
}

/// The shell of the private routine: its label, prompt, zone and
/// repository's path private words, shown in the Routines view.
struct Private {
    window: WindowHandle<Root>,
    state: gpui_kit::Entity<helmsmith_desktop_app::app::shell_state::ShellState>,
    fake: FakeRoutines,
    repo: Repo,
    routine: Routine,
    notifier: Rc<common::monitors::FakeNotifier>,
}

fn private(cx: &mut TestAppContext) -> Private {
    private_with(cx, |_, _| {})
}

/// [`private`], with `prepare` queueing the fake's answers before the view
/// opens.
fn private_with(cx: &mut TestAppContext, prepare: impl FnOnce(&Routine, &FakeRoutines)) -> Private {
    let repo = Repo {
        id: RepoId::new(),
        path: "/src/private-path/shop-api".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: at("2027-01-10T08:00:00Z"),
    };
    let mut made = routine("private-label");
    made.spec = spec(serde_json::json!({
        "label": "private-label", "prompt": "private-prompt {\"a\": 1}",
        "schedule": {"zone": "Pacific/Chatham", "times": ["0 9 * * *"]},
        "repository": repo.id
    }));
    let fake = FakeRoutines::listing(vec![made.clone()], "2027-01-10T09:00:00Z");
    prepare(&made, &fake);
    let notifier = Rc::new(common::monitors::FakeNotifier::default());
    let mut options = ShellOptions {
        notifier: Some(notifier.clone()),
        routine_commands: Some(Rc::new(fake.clone())),
        folder_show: Some(Rc::new(NoFolders)),
        command_timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    options.model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: vec![repo.clone()],
        latest_seq: 1,
    });
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    click(cx, window, "full-view-routines");
    common::routines::open_routine(cx, window, made.id);
    Private {
        window,
        state,
        fake,
        repo,
        routine: made,
        notifier,
    }
}

#[gpui_kit::test]
fn the_log_holds_no_text_of_editing_or_run_now(cx: &mut TestAppContext) {
    let captured = capture();
    let opened = private(cx);
    // Editing, with a check whose problem is the daemon's sentence.
    opened.fake.answer_check(Ok(ScheduleCheck {
        problem: Some(RoutineProblem {
            field: RoutineField::Times,
            message: "private-sentence".into(),
        }),
        preset: None,
        next: Vec::new(),
        runs_a_day: 1,
        warnings: Vec::new(),
    }));
    opened
        .fake
        .answer_check(Err(api_error(422, "bad_routine", "private-sentence")));
    click(cx, opened.window, DETAIL_EDIT_ID);
    click(cx, opened.window, CUSTOM_ID);
    with_window(cx, opened.window, |window, cx| {
        window.input(" private-label", cx)
    });
    cx.executor().advance_clock(Duration::from_millis(400));
    frame(cx, opened.window);
    click(cx, opened.window, CANCEL_ID);
    // Run now: a preview whose message is private, then a refused run.
    opened.fake.answer_preview(Ok(RunPreview {
        message: "private-message".into(),
        repository: opened.repo.id,
        more_repositories: Vec::new(),
        place: Isolation::Worktree,
        records: 0,
        left_out: 0,
    }));
    opened
        .fake
        .answer_run(Err(api_error(409, "routine_working", "private-sentence")));
    click(cx, opened.window, DETAIL_RUN_NOW_ID);
    click(cx, opened.window, PREVIEW_RUN_ID);
    click(cx, opened.window, PREVIEW_CANCEL_ID);
    // The switcher, searched for the routine, and a step with ⌘].
    click(
        cx,
        opened.window,
        helmsmith_desktop_app::app::views::full_view_frame::ids::switcher_id(
            common::routines::ROUTINES,
        ),
    );
    with_window(cx, opened.window, |window, cx| {
        window.input("private-label", cx);
        window.press("escape", cx);
        window.press("cmd-]", cx);
    });
    frame(cx, opened.window);
    let _ = &opened.routine;
    assert_clean(&captured);
}

#[gpui_kit::test]
fn the_log_holds_no_text_of_history(cx: &mut TestAppContext) {
    use helmsmith_protocol::routine::{RoutineRunsPage, RunState};
    let captured = capture();
    let fake_runs = |routine: &Routine| {
        let mut ended = common::routines::run(routine.id, RunState::NotRun, "2027-01-10T08:50:00Z");
        ended.reason = Some("private-reason".into());
        let mut held = common::routines::run(routine.id, RunState::Held, "2027-01-10T09:50:00Z");
        held.reason = Some("private-reason".into());
        (ended, held)
    };
    let opened = private_with(cx, |made, fake| {
        let (ended, held) = fake_runs(made);
        fake.answer_runs(Ok(RoutineRunsPage {
            runs: vec![held, ended],
            more: false,
        }));
        fake.answer_cancel(Err(api_error(409, "run_not_held", "private-sentence")));
    });
    let held = opened
        .fake
        .sent()
        .iter()
        .any(|c| matches!(c, common::routines::RoutineCommand::Runs(..)));
    assert!(held, "History was read");
    let page_run = {
        use helmsmith_desktop_app::accessors::RoutinesOf as _;
        let _ = &opened.routine;
        opened.state.read_with(cx, |state, cx| {
            state
                .services()
                .routines()
                .read(cx)
                .model()
                .runs(opened.routine.id)
                .and_then(|held| held.runs.first().map(|run| run.id))
        })
    };
    if let Some(run) = page_run {
        click(
            cx,
            opened.window,
            helmsmith_desktop_app::app::views::run_history::history_cancel_id(run),
        );
    }
    assert_clean(&captured);
}

#[gpui_kit::test]
fn the_log_holds_no_worktree_path(cx: &mut TestAppContext) {
    use common::routines::RoutineCommand;
    use helmsmith_desktop_app::app::views::routine_work::{work_show_id, WORK_LINE_ID};
    use helmsmith_protocol::routine::{RoutineWork, RunState, WorkRun};
    let captured = capture();
    let mut closed = common::ui::agent("Mercury");
    closed.worktree_path = "/src/private-path/worktrees/mercury".into();
    let mut counted = None;
    let opened = private_with(cx, |made, fake| {
        let mut started = common::routines::run(made.id, RunState::Started, "2027-01-10T08:50:00Z");
        started.intent_id = Some(helmsmith_protocol::ids::IntentId::new());
        let run = WorkRun {
            run: started.id,
            created_at: started.created_at,
            intent: started.intent_id.unwrap_or_default(),
            agent: closed.id,
            agent_open: false,
        };
        counted = Some(run.run);
        fake.set_work(RoutineWork {
            waiting: vec![run],
            unread: Vec::new(),
            looked_at: 1,
            more: false,
        });
        fake.answer_agent(Ok(closed.clone()));
    });
    let run = counted.unwrap_or_else(|| panic!("a counted run"));
    click(cx, opened.window, WORK_LINE_ID);
    click(cx, opened.window, work_show_id(run));
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::RunAgent(closed.id)),
        1,
        "the worktree was shown"
    );
    assert_clean(&captured);
}

#[gpui_kit::test]
fn the_log_holds_no_text_of_notices(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::routines_watch::TELL_WINDOW;
    use helmsmith_protocol::event::EventKind;
    use helmsmith_protocol::routine::{RunReason, RunState};
    let captured = capture();
    let opened = private(cx);
    let mut started =
        common::routines::run(opened.routine.id, RunState::Started, "2027-01-10T08:50:00Z");
    started.label = "private-label".into();
    let mut failed =
        common::routines::run(opened.routine.id, RunState::Failed, "2027-01-10T08:51:00Z");
    failed.label = "private-label".into();
    failed.reason_code = Some(RunReason::SendRefused);
    failed.reason = Some("private-reason".into());
    for (seq, run) in (2..).zip([started, failed]) {
        opened.state.update(cx, |state, cx| {
            state.dispatch(
                common::monitors::event(seq, EventKind::RoutineRunUpdated(Box::new(run))),
                cx,
            );
        });
    }
    cx.executor().advance_clock(TELL_WINDOW);
    frame(cx, opened.window);
    let posted = opened.notifier.posted();
    assert_eq!(posted.len(), 2, "both were told");
    assert!(posted
        .iter()
        .any(|notice| notice.body.contains("private-reason")));
    assert_clean(&captured);
}

#[gpui_kit::test]
fn the_log_holds_no_text_of_the_mention(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::mention_menu::MENTION_MENU_ID;
    let captured = capture();
    let opened = private(cx);
    common::routines::new_routine(cx, opened.window);
    // Tab from Label to Prompt, as the form's order has it.
    with_window(cx, opened.window, |window, cx| window.press("tab", cx));
    frame(cx, opened.window);
    with_window(cx, opened.window, |window, cx| {
        window.input("private-prompt @chiefprivate", cx)
    });
    frame(cx, opened.window);
    with_window(cx, opened.window, |window, cx| {
        window.press("backspace", cx);
        for _ in 0.."private".len() - 1 {
            window.press("backspace", cx);
        }
    });
    frame(cx, opened.window);
    let shown = with_window(cx, opened.window, |window, _| {
        window.try_find(MENTION_MENU_ID).is_some()
    });
    assert!(shown, "the mention's menu was shown");
    with_window(cx, opened.window, |window, cx| window.press("escape", cx));
    frame(cx, opened.window);
    assert_clean(&captured);
    assert!(
        !captured.text().contains("chiefpriv"),
        "the typed query is not logged"
    );
}

#[gpui_kit::test]
fn the_log_holds_no_text_of_the_calendar(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::views::routines_view::MODE_CALENDAR_ID;
    use helmsmith_protocol::routine::{RunReason, RunState};
    let captured = capture();
    let opened = private_with(cx, |made, fake| {
        let mut skipped = common::routines::run(made.id, RunState::Skipped, "2027-01-12T13:50:00Z");
        skipped.label = "private-label".into();
        skipped.reason_code = Some(RunReason::LastRunWorking);
        skipped.reason = Some("private-reason".into());
        let mut span = common::routines::empty_span(&[]);
        span.runs.push(skipped);
        fake.set_span(span);
        fake.answer_span(Err(common::routines::api_error(
            503,
            "routines_unavailable",
            "private-sentence",
        )));
    });
    // From the routine's page back to the cards, where the switch is.
    click(
        cx,
        opened.window,
        helmsmith_desktop_app::app::views::full_view_frame::ids::crumb_id("routines"),
    );
    click(cx, opened.window, MODE_CALENDAR_ID);
    click(
        cx,
        opened.window,
        helmsmith_desktop_app::app::views::routines_calendar::TRY_AGAIN_ID,
    );
    let text = captured.text();
    assert!(text.contains("the calendar read"), "the read is logged");
    assert!(text.contains("runs=1"), "with its counts");
    assert_clean(&captured);
}
