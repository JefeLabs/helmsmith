//! Run now with its preview, and Pause and Resume from the detail: the
//! preview then the run, Cancel that runs nothing, a refusal in the preview,
//! a newer routine's Run now off, the view left open, Enter on the list, and
//! Escape giving the keyboard back to the Run now that opened it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::routines::{api_error, routine, run, studio_with_laptop, FakeRoutines, RoutineCommand};
use common::steps::{click, disabled, drawn, frame, label_of, with_window};
use common::ui::{agent, open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::routine_row::row_run_now_id;
use helmsmith_desktop_app::app::views::routines_view::{DETAIL_PAUSE_ID, DETAIL_RUN_NOW_ID};
use helmsmith_desktop_app::app::views::run_preview::{
    PREVIEW_ALSO_ID, PREVIEW_CANCEL_ID, PREVIEW_ID, PREVIEW_MESSAGE_ID, PREVIEW_PLACE_ID,
    PREVIEW_REPOSITORY_ID, PREVIEW_RUN_ID, PREVIEW_SAID_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Isolation, Repo, SourceControl};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::routine::{Routine, RunPreview, RunState};

const BUTTON: &str = "full-view-routines";

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: FakeRoutines,
    repo: Repo,
}

fn open(cx: &mut TestAppContext, routines: Vec<Routine>) -> Opened {
    let fake = FakeRoutines::listing(routines, "2027-01-10T09:00:00Z");
    let repo = Repo {
        id: RepoId::new(),
        path: "/src/shop-api".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: common::routines::at("2027-01-10T08:00:00Z"),
    };
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(Duration::from_secs(5)),
        connection_info: Some(common::ui::fake_connection()),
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
    let (window, shell) = open_shell_options(cx, options, (1200., 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    click(cx, window, BUTTON);
    Opened {
        window,
        shell,
        state,
        fake,
        repo,
    }
}

fn preview_of(repo: RepoId) -> RunPreview {
    RunPreview {
        message: "Plan the day for shop-api".into(),
        repository: repo,
        more_repositories: Vec::new(),
        place: Isolation::Worktree,
        records: 0,
        left_out: 0,
    }
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|e| e.focused() == Some(true))
    })
}

fn runs_sent(opened: &Opened) -> usize {
    opened.fake.count(|c| matches!(c, RoutineCommand::Run(_)))
}

#[gpui_kit::test]
fn run_now_previews_then_runs(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = open(cx, vec![start.clone()]);
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    click(cx, opened.window, DETAIL_RUN_NOW_ID);
    assert!(drawn(cx, opened.window, PREVIEW_ID));
    assert_eq!(
        label_of(cx, opened.window, PREVIEW_MESSAGE_ID).as_deref(),
        Some("Plan the day for shop-api")
    );
    assert_eq!(
        label_of(cx, opened.window, PREVIEW_REPOSITORY_ID).as_deref(),
        Some("Repository: shop-api")
    );
    assert_eq!(
        label_of(cx, opened.window, PREVIEW_PLACE_ID).as_deref(),
        Some("Works in: a worktree")
    );
    assert!(!drawn(cx, opened.window, PREVIEW_ALSO_ID));
    assert_eq!(runs_sent(&opened), 0, "nothing runs by the preview");
    let mut started = run(start.id, RunState::Started, "2027-01-10T09:01:00Z");
    started.automatic = false;
    opened.fake.answer_run(Ok(started.clone()));
    click(cx, opened.window, PREVIEW_RUN_ID);
    assert_eq!(
        opened.fake.count(|c| *c == RoutineCommand::Run(start.id)),
        1
    );
    assert!(!drawn(cx, opened.window, PREVIEW_ID), "the preview closed");
    let last = opened.state.read_with(cx, |state, cx| {
        use helmsmith_desktop_app::accessors::RoutinesOf as _;
        state
            .services()
            .routines()
            .read(cx)
            .model()
            .routine(start.id)
            .and_then(|routine| routine.last_run.clone())
    });
    assert_eq!(last, Some(started), "the answer is kept");
}

#[gpui_kit::test]
fn cancel_in_the_preview_runs_nothing(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Start of day")]);
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    click(cx, opened.window, DETAIL_RUN_NOW_ID);
    click(cx, opened.window, PREVIEW_CANCEL_ID);
    assert!(!drawn(cx, opened.window, PREVIEW_ID));
    assert_eq!(runs_sent(&opened), 0);
}

#[gpui_kit::test]
fn a_refusal_is_shown_in_the_preview(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Start of day")]);
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    click(cx, opened.window, DETAIL_RUN_NOW_ID);
    let cap = "Start of day already ran 24 times today, its cap.";
    opened
        .fake
        .answer_run(Err(api_error(409, "routine_cap", cap)));
    click(cx, opened.window, PREVIEW_RUN_ID);
    assert_eq!(
        label_of(cx, opened.window, PREVIEW_SAID_ID).as_deref(),
        Some(cap)
    );
    assert!(
        drawn(cx, opened.window, PREVIEW_ID),
        "the preview stays open"
    );
    let day = "This runtime already started 50 routine runs and automatic operations today.";
    opened
        .fake
        .answer_run(Err(api_error(409, "routine_cap", day)));
    click(cx, opened.window, PREVIEW_RUN_ID);
    assert_eq!(
        label_of(cx, opened.window, PREVIEW_SAID_ID).as_deref(),
        Some(day)
    );

    let refused = open(cx, vec![routine("Triage")]);
    let working = "Triage's last run is still working.";
    refused
        .fake
        .answer_preview(Err(api_error(409, "routine_working", working)));
    click(cx, refused.window, DETAIL_RUN_NOW_ID);
    assert_eq!(
        label_of(cx, refused.window, PREVIEW_SAID_ID).as_deref(),
        Some(working)
    );
    assert!(
        disabled(cx, refused.window, PREVIEW_RUN_ID),
        "a refused preview runs nothing"
    );
}

#[gpui_kit::test]
fn run_now_is_off_for_a_newer_routine(cx: &mut TestAppContext) {
    let mut newer = routine("Nightly deps");
    newer.newer = true;
    let id = newer.id;
    let opened = open(cx, vec![newer]);
    assert!(disabled(cx, opened.window, DETAIL_RUN_NOW_ID));
    assert!(disabled(cx, opened.window, row_run_now_id(id)));
}

#[gpui_kit::test]
fn pause_and_resume_from_the_detail(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let id = start.id;
    let opened = open(cx, vec![start.clone()]);
    let mut paused = start.clone();
    paused.enabled = false;
    opened.fake.answer_routine(Ok(paused));
    click(cx, opened.window, DETAIL_PAUSE_ID);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Enabled(id, false)),
        1
    );
    assert_eq!(
        label_of(cx, opened.window, DETAIL_PAUSE_ID).as_deref(),
        Some("Resume")
    );
    opened.fake.answer_routine(Ok(start));
    click(cx, opened.window, DETAIL_PAUSE_ID);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Enabled(id, true)),
        1
    );
    assert_eq!(
        label_of(cx, opened.window, DETAIL_PAUSE_ID).as_deref(),
        Some("Pause")
    );
}

#[gpui_kit::test]
fn run_now_leaves_the_view_open(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = open(cx, vec![start.clone()]);
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    click(cx, opened.window, DETAIL_RUN_NOW_ID);
    opened
        .fake
        .answer_run(Ok(run(start.id, RunState::Started, "2027-01-10T09:01:00Z")));
    click(cx, opened.window, PREVIEW_RUN_ID);
    // The run's agent arrives and its tab opens underneath, as any started
    // agent's does.
    let made = agent("Mercury");
    opened.state.update(cx, |state, cx| {
        state.dispatch(
            Action::Snapshot {
                agents: vec![made.clone()],
                repos: vec![opened.repo.clone()],
                latest_seq: 2,
            },
            cx,
        );
        state.dispatch(Action::OpenTab(made.id), cx);
    });
    frame(cx, opened.window);
    let open = opened.shell.read_with(cx, |shell, cx| shell.full_view(cx));
    assert_eq!(open, Some("routines"), "the view stays");
}

#[gpui_kit::test]
fn enter_on_the_list_opens_the_preview(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Start of day")]);
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    press(cx, opened.window, "enter");
    assert!(drawn(cx, opened.window, PREVIEW_ID));
    assert_eq!(
        runs_sent(&opened),
        0,
        "nothing runs until the preview's Run now"
    );
    assert!(
        focused(cx, opened.window, PREVIEW_RUN_ID),
        "the preview has the keyboard on Run now"
    );
}

#[gpui_kit::test]
fn escape_closes_the_preview_and_focus_returns_to_run_now(cx: &mut TestAppContext) {
    let start = routine("Start of day");
    let opened = open(cx, vec![start.clone()]);
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    click(cx, opened.window, row_run_now_id(start.id));
    assert!(drawn(cx, opened.window, PREVIEW_ID));
    press(cx, opened.window, "escape");
    assert!(!drawn(cx, opened.window, PREVIEW_ID));
    assert!(
        focused(cx, opened.window, row_run_now_id(start.id)),
        "back on the row's Run now"
    );
    opened.fake.answer_preview(Ok(preview_of(opened.repo.id)));
    click(cx, opened.window, DETAIL_RUN_NOW_ID);
    press(cx, opened.window, "escape");
    assert!(
        focused(cx, opened.window, DETAIL_RUN_NOW_ID),
        "back on the detail's Run now"
    );
    assert_eq!(runs_sent(&opened), 0);
}
