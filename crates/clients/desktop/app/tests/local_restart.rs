//! This computer's runtime's `Restart daemon…` on the start page, over a
//! fake `LocalDaemon` whose health the test sets and whose restart it
//! answers or holds: no process is signalled or started.
//!
//! The ruling on Question 14: a daemon of this very build is restarted too,
//! as a plain stop and start, after a question; another build at this
//! version is offered Restart; a newer daemon is never stopped.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::page::{
    choose_in_menu, click, current_shell, dialog_open, drawn, label, menu_lines, open_runtime_menu,
    open_with, press, shell_state, until,
};
use common::root::{no_remote, offline_shells};
use common::ui::allow_link_threads;
use futures::channel::oneshot;
use futures::future::BoxFuture;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use helmsmith_client::{EnsureError, LocalAsk, LocalHealth};
use helmsmith_desktop_app::app::app_root::{AppRoot, LocalDaemon};
use helmsmith_desktop_app::app::install_vm::{
    LOCAL_RESTART_TITLE, NO_ANSWER_TEXT, OTHER_BUILD_TEXT, RUNS_ELSEWHERE_TEXT, SAME_BUILD_TEXT,
};
use helmsmith_desktop_app::app::views::workspaces::{
    step_row_id, DAEMON_QUESTION_CANCEL_ID, DAEMON_QUESTION_CONFIRM_ID, DAEMON_QUESTION_TEXT_ID,
    DAEMON_QUESTION_TITLE_ID, PANEL_CLOSE_ID, STEPS_ENDING_ID, STEPS_ID, TRY_AGAIN_ID,
};
use helmsmith_desktop_app::app::workspaces::{workspace_folder, WorkspaceId};
use helmsmith_desktop_model::words::{NEWER_DAEMON_BANNER, RESTART_FAILED_BANNER};
use helmsmith_protocol::daemon::{DaemonVersion, Health};
use helmsmith_protocol::{PROTOCOL, WIRE_SCHEMA_HASH};
use serde_json::{json, Value};

const LAB: &str = "5b1c4d7e-0000-4000-8000-00000000c0de";
const RESTART: &str = "Restart daemon…";

/// The restart the fake answers: now, or when the test says.
type Held = oneshot::Receiver<Result<bool, EnsureError>>;

/// A `LocalDaemon` whose health is set and whose restart is answered from a
/// queue (`Ok(true)` when it is empty), or held until the test answers it.
#[derive(Default)]
struct FakeLocal {
    health: Mutex<Option<LocalHealth>>,
    /// What holds the home once a restart has answered, when set.
    after_restart: Mutex<Option<LocalHealth>>,
    /// What each restart was asked.
    asked: Mutex<Vec<LocalAsk>>,
    answers: Mutex<VecDeque<Result<bool, EnsureError>>>,
    held: Mutex<Option<Held>>,
    healths: AtomicUsize,
    restarts: AtomicUsize,
    homes: Mutex<Vec<PathBuf>>,
}

impl FakeLocal {
    fn with(health: Option<Health>) -> Arc<FakeLocal> {
        FakeLocal::reading(health.map_or(LocalHealth::Free, LocalHealth::Answers))
    }

    fn reading(read: LocalHealth) -> Arc<FakeLocal> {
        let fake = FakeLocal::default();
        *fake.health.lock().unwrap_or_else(|e| panic!("{e}")) = Some(read);
        Arc::new(fake)
    }

    fn set_health(&self, health: Option<Health>) {
        *self.health.lock().unwrap_or_else(|e| panic!("{e}")) =
            Some(health.map_or(LocalHealth::Free, LocalHealth::Answers));
    }

    fn asked(&self) -> Vec<LocalAsk> {
        self.asked.lock().unwrap_or_else(|e| panic!("{e}")).clone()
    }

    fn answer(&self, answer: Result<bool, EnsureError>) {
        self.answers
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .push_back(answer);
    }

    /// The next restart waits for the sender's answer.
    fn hold(&self) -> oneshot::Sender<Result<bool, EnsureError>> {
        let (tx, rx) = oneshot::channel();
        *self.held.lock().unwrap_or_else(|e| panic!("{e}")) = Some(rx);
        tx
    }

    fn restarts(&self) -> usize {
        self.restarts.load(Ordering::SeqCst)
    }
}

impl LocalDaemon for FakeLocal {
    fn health(&self, home: &Path) -> BoxFuture<'static, LocalHealth> {
        self.healths.fetch_add(1, Ordering::SeqCst);
        self.homes
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .push(home.to_owned());
        let health = self
            .health
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .clone()
            .unwrap_or(LocalHealth::Free);
        Box::pin(async move { health })
    }

    fn restart(
        &self,
        _home: &Path,
        asked: LocalAsk,
    ) -> BoxFuture<'static, Result<bool, EnsureError>> {
        self.restarts.fetch_add(1, Ordering::SeqCst);
        self.asked
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .push(asked);
        if let Some(after) = self
            .after_restart
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .take()
        {
            *self.health.lock().unwrap_or_else(|e| panic!("{e}")) = Some(after);
        }
        let held = self.held.lock().unwrap_or_else(|e| panic!("{e}")).take();
        let answer = self
            .answers
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .pop_front()
            .unwrap_or(Ok(true));
        Box::pin(async move {
            match held {
                Some(held) => held.await.unwrap_or(Ok(true)),
                None => answer,
            }
        })
    }
}

/// A daemon's health of `protocol` and schema `hash` at this version, with
/// `agents` working and `busy` other work (`None`: it does not say).
fn health(protocol: u32, hash: &str, agents: usize, busy: Option<usize>) -> Option<Health> {
    let mut value = json!({
        "version": DaemonVersion::this_build().version, "protocol": protocol,
        "schema_hash": hash, "pid": 1, "running_agents": agents, "ws_clients": 0,
    });
    if let Some(busy) = busy {
        value["busy"] = json!(busy);
    }
    Some(serde_json::from_value(value).unwrap_or_else(|e| panic!("{e}")))
}

fn older(agents: usize, busy: Option<usize>) -> Option<Health> {
    health(PROTOCOL - 1, WIRE_SCHEMA_HASH, agents, busy)
}

/// Local, open on this computer, and Lab, another Workspace on this computer.
fn list() -> Value {
    json!({"version": 1, "last_opened": "local", "workspaces": [
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop"}}]})
}

fn lab() -> WorkspaceId {
    WorkspaceId::parse(LAB).unwrap_or_else(|| panic!("{LAB} is a Workspace id"))
}

/// The root over `fake`, Local open, the page shown; `read_only` for a
/// window opened second.
fn open(
    cx: &mut TestAppContext,
    home: &Path,
    fake: &Arc<FakeLocal>,
    read_only: bool,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    allow_link_threads(cx);
    let mut remote = no_remote(home);
    remote.local = Some(fake.clone());
    let (shells, _) = offline_shells(home, |_| vec![]);
    let (window, root) = open_with(cx, home, list(), remote, shells, read_only);
    press(cx, window, "cmd-shift-o");
    (window, root)
}

/// Build box's runtime id, Local's second runtime in [`two_runtimes`].
const BUILD_BOX: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

/// Local, open, with this computer's runtime and the build box (ssh).
fn two_runtimes() -> Value {
    let build_box = json!({"id": BUILD_BOX, "name": "build box", "kind": "ssh",
        "destination": "build@box.example", "port": null, "home": "~/.helmsmith/runtime",
        "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
        "https_address": null});
    json!({"version": 1, "last_opened": "local", "workspaces": [
        {"id": "local", "name": "Local", "runtime": {"kind": "local"},
            "more_runtimes": [build_box]}]})
}

/// Chooses Restart daemon… on Workspace `id`'s runtime and waits for its
/// health to be read.
fn restart_item(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    fake: &Arc<FakeLocal>,
    id: &WorkspaceId,
) {
    let before = fake.healths.load(Ordering::SeqCst);
    open_runtime_menu(cx, window, id);
    choose_in_menu(cx, window, RESTART);
    until(cx, "the health read", |_| {
        fake.healths.load(Ordering::SeqCst) > before
    });
    cx.run_until_parked();
}

fn question(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (String, String) {
    assert!(dialog_open(cx, window), "a question is asked");
    (
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        label(cx, window, DAEMON_QUESTION_TEXT_ID),
    )
}

fn row_names(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut names = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for row in 0.. {
            let Some(found) = window.try_find(step_row_id(row)) else {
                break;
            };
            names.push(found.label().unwrap_or_default().to_owned());
        }
    })
    .unwrap_or_else(|e| panic!("{e}"));
    names
}

fn ended(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    drawn(cx, window, STEPS_ID) && drawn(cx, window, PANEL_CLOSE_ID)
}

fn until_ended(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    until(cx, "the steps to end", |cx| ended(cx, window));
}

/// Confirms the question and waits for the steps to end.
fn restart_and_wait(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until_ended(cx, window);
}

fn local() -> WorkspaceId {
    WorkspaceId::local()
}

#[gpui_kit::test]
fn this_computer_s_runtime_menu_has_restart_daemon(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let (window, _root) = open(cx, home.path(), &fake, false);
    open_runtime_menu(cx, window, &local());
    assert_eq!(menu_lines(cx, window), ["Edit…", RESTART]);
    press(cx, window, "escape");
    assert_eq!(
        fake.healths.load(Ordering::SeqCst),
        0,
        "nothing read before the press"
    );
}

#[gpui_kit::test]
fn restart_asks_first_and_cancel_stops_nothing(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    let (title, text) = question(cx, window);
    assert_eq!(title, LOCAL_RESTART_TITLE);
    assert_eq!(text, "Nothing is working in it.");
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    assert_eq!(fake.restarts(), 0, "Cancel stops nothing");
    assert!(!drawn(cx, window, STEPS_ID));
}

#[gpui_kit::test]
fn the_question_counts_work_in_flight(cx: &mut TestAppContext) {
    let cases = [
        (
            older(2, Some(0)),
            "2 agents are working in it. Their turns stop as when Helmsmith quits.",
        ),
        (
            older(0, Some(1)),
            "It is still finishing work, which stops.",
        ),
        (older(0, None), "It may still be finishing work."),
        (older(0, Some(0)), "Nothing is working in it."),
    ];
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(None);
    let (window, _root) = open(cx, home.path(), &fake, false);
    for (read, said) in cases {
        fake.set_health(read);
        restart_item(cx, window, &fake, &local());
        assert_eq!(question(cx, window).1, said);
        click(cx, window, DAEMON_QUESTION_CANCEL_ID);
        cx.run_until_parked();
    }
    assert_eq!(fake.restarts(), 0);
}

#[gpui_kit::test]
fn another_build_is_said_first(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(health(PROTOCOL, "0123456789abcdef", 1, Some(0)));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    assert_eq!(
        question(cx, window).1,
        format!(
            "{OTHER_BUILD_TEXT} 1 agent is working in it. Its turn stops as when Helmsmith quits."
        )
    );
    restart_and_wait(cx, window);
    assert_eq!(fake.restarts(), 1, "another build is restarted when asked");
}

#[gpui_kit::test]
fn a_newer_daemon_is_never_restarted(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(health(PROTOCOL + 1, WIRE_SCHEMA_HASH, 0, Some(0)));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    assert!(!dialog_open(cx, window), "no Restart is offered");
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NEWER_DAEMON_BANNER);
    assert!(drawn(cx, window, PANEL_CLOSE_ID), "Close alone");
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(row_names(cx, window).is_empty(), "no step");
    assert_eq!(fake.restarts(), 0);
}

#[gpui_kit::test]
fn a_daemon_that_turned_newer_is_not_stopped_at_the_press(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    fake.answer(Err(EnsureError::NewerDaemon {
        running: "9.9.9".into(),
    }));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    restart_and_wait(cx, window);
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NEWER_DAEMON_BANNER);
    let rows = row_names(cx, window);
    assert_eq!(
        rows[0],
        format!("Stop the daemon: failed, {NEWER_DAEMON_BANNER}")
    );
    assert_eq!(
        rows[1], "Start the daemon: pending",
        "no step after Stop runs"
    );
}

/// The ruling on Question 14: this very build's daemon is restarted too,
/// after a question that says what it stops.
#[gpui_kit::test]
fn this_build_s_daemon_is_restarted_when_asked(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(health(PROTOCOL, WIRE_SCHEMA_HASH, 1, Some(0)));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    assert_eq!(
        question(cx, window).1,
        format!(
            "{SAME_BUILD_TEXT} 1 agent is working in it. Its turn stops as when Helmsmith quits."
        )
    );
    restart_and_wait(cx, window);
    assert_eq!(fake.restarts(), 1);
    let rows = row_names(cx, window);
    assert_eq!(
        rows[..2],
        ["Stop the daemon: done", "Start the daemon: done"]
    );
}

#[gpui_kit::test]
fn with_no_daemon_restart_only_starts(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(None);
    fake.answer(Ok(false));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    assert!(!dialog_open(cx, window), "nothing to ask about");
    until_ended(cx, window);
    let rows = row_names(cx, window);
    assert_eq!(rows[0], "Start the daemon: done");
    assert!(!rows.iter().any(|row| row.starts_with("Stop the daemon")));
    assert_eq!(fake.restarts(), 1);
}

#[gpui_kit::test]
fn restart_runs_its_steps_and_the_open_workspace_reconnects(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let (window, root) = open(cx, home.path(), &fake, false);
    let before = current_shell(cx, &root).entity_id();
    restart_item(cx, window, &fake, &local());
    restart_and_wait(cx, window);
    let rows = row_names(cx, window);
    assert_eq!(
        rows[..2],
        ["Stop the daemon: done", "Start the daemon: done"]
    );
    assert!(rows[2].starts_with("Connect: "), "{rows:?}");
    assert_ne!(
        current_shell(cx, &root).entity_id(),
        before,
        "the open Workspace was opened again"
    );
    assert_eq!(
        *fake.homes.lock().unwrap_or_else(|e| panic!("{e}")),
        [workspace_folder(home.path(), &local())],
        "the open Workspace's daemon home"
    );
}

#[gpui_kit::test]
fn restart_holds_the_open_workspace_s_link_off(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let answer = fake.hold();
    let (window, root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the restart to begin", |_| fake.restarts() == 1);
    cx.run_until_parked();
    let state = shell_state(cx, &root);
    // A test shell is offline, so it has no link to stop: the hold is what
    // can be seen.
    let held = state.read_with(cx, |state, cx| {
        state.services().connection.read(cx).held().is_some()
    });
    assert!(held, "the link is held off while it runs");
    assert!(!ended(cx, window));
    let _ = answer.send(Ok(true));
    until_ended(cx, window);
    let state = shell_state(cx, &root);
    let held = state.read_with(cx, |state, cx| {
        state.services().connection.read(cx).held().is_some()
    });
    assert!(!held, "the Workspace opened again holds nothing");
}

#[gpui_kit::test]
fn a_failed_restart_lets_the_link_go_again(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    fake.answer(Err(EnsureError::RestartStopFailed {
        source: Box::new(EnsureError::DaemonDidNotStop),
    }));
    let (window, root) = open(cx, home.path(), &fake, false);
    let before = current_shell(cx, &root).entity_id();
    restart_item(cx, window, &fake, &local());
    restart_and_wait(cx, window);
    assert_ne!(current_shell(cx, &root).entity_id(), before, "opened again");
    let state = shell_state(cx, &root);
    let held = state.read_with(cx, |state, cx| {
        state.services().connection.read(cx).held().is_some()
    });
    assert!(!held);
}

#[gpui_kit::test]
fn a_restart_of_a_workspace_not_open_has_no_connect_step(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let (window, root) = open(cx, home.path(), &fake, false);
    let before = current_shell(cx, &root).entity_id();
    restart_item(cx, window, &fake, &lab());
    restart_and_wait(cx, window);
    let rows = row_names(cx, window);
    assert_eq!(rows, ["Stop the daemon: done", "Start the daemon: done"]);
    assert_eq!(
        current_shell(cx, &root).entity_id(),
        before,
        "the open one is left as it is"
    );
    assert_eq!(
        *fake.homes.lock().unwrap_or_else(|e| panic!("{e}")),
        [workspace_folder(home.path(), &lab())]
    );
}

#[gpui_kit::test]
fn a_failed_stop_says_so_with_retry(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    fake.answer(Err(EnsureError::RestartStopFailed {
        source: Box::new(EnsureError::DaemonDidNotStop),
    }));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &lab());
    restart_and_wait(cx, window);
    let rows = row_names(cx, window);
    assert_eq!(
        rows[0],
        format!("Stop the daemon: failed, {RESTART_FAILED_BANNER}")
    );
    assert_eq!(
        rows[1], "Start the daemon: pending",
        "nothing more is tried"
    );
    assert!(drawn(cx, window, TRY_AGAIN_ID));
    assert_eq!(fake.restarts(), 1);
    click(cx, window, TRY_AGAIN_ID);
    until(cx, "the question again", |cx| dialog_open(cx, window));
    assert_eq!(fake.restarts(), 1, "Try again asks first");
}

#[gpui_kit::test]
fn a_failed_start_says_so(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    fake.answer(Err(EnsureError::RestartStartFailed {
        source: Box::new(EnsureError::DaemonDidNotStop),
    }));
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &lab());
    restart_and_wait(cx, window);
    let rows = row_names(cx, window);
    assert_eq!(rows[0], "Stop the daemon: done");
    assert!(
        rows[1].starts_with("Start the daemon: failed, Helmsmith stopped its older background service but could not start this one"),
        "{rows:?}"
    );
}

#[gpui_kit::test]
fn a_second_window_cannot_restart(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let (window, _root) = open(cx, home.path(), &fake, true);
    open_runtime_menu(cx, window, &local());
    assert_eq!(
        menu_lines(cx, window),
        ["Edit…", RUNS_ELSEWHERE_TEXT, RESTART]
    );
    choose_in_menu(cx, window, RESTART);
    cx.run_until_parked();
    assert_eq!(
        fake.healths.load(Ordering::SeqCst),
        0,
        "a disabled item reads nothing"
    );
    assert_eq!(fake.restarts(), 0);
}

/// The review's C1: a first health read that gets no answer in time is never
/// "nothing runs". The person is asked, and the restart is asked as such.
#[gpui_kit::test]
fn a_slow_first_health_read_never_leads_to_an_unasked_stop(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::reading(LocalHealth::Silent {
        version: DaemonVersion::this_build().version,
    });
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    let (title, text) = question(cx, window);
    assert_eq!(title, LOCAL_RESTART_TITLE);
    assert_eq!(text, NO_ANSWER_TEXT);
    assert_eq!(fake.restarts(), 0, "nothing runs before Restart");
    restart_and_wait(cx, window);
    assert_eq!(fake.asked(), [LocalAsk::Silent]);
}

/// Nothing answered at the read, so the run only starts; a daemon answering
/// at the press is not stopped: the steps say so and the person is asked.
#[gpui_kit::test]
fn a_start_only_run_with_a_daemon_answering_stops_nothing(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(None);
    fake.answer(Err(EnsureError::NotAsAsked));
    *fake.after_restart.lock().unwrap_or_else(|e| panic!("{e}")) =
        older(2, Some(0)).map(LocalHealth::Answers);
    let (window, _root) = open(cx, home.path(), &fake, false);
    restart_item(cx, window, &fake, &local());
    until(cx, "the question anew", |cx| dialog_open(cx, window));
    assert_eq!(fake.asked(), [LocalAsk::StartOnly]);
    assert_eq!(
        question(cx, window).1,
        "2 agents are working in it. Their turns stop as when Helmsmith quits."
    );
    assert_eq!(fake.restarts(), 1, "nothing more ran unasked");
}

/// The review's I3: while this computer's daemon restarts and the open
/// Workspace shows another runtime, showing this computer's runtime makes
/// no shell whose link would reach for that daemon.
#[gpui_kit::test]
fn showing_this_computer_s_runtime_waits_for_its_restart(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::workspaces::RuntimeId;
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = FakeLocal::with(older(0, Some(0)));
    let answer = fake.hold();
    allow_link_threads(cx);
    let mut remote = no_remote(home.path());
    remote.local = Some(fake.clone());
    let (shells, _) = offline_shells(home.path(), |_| vec![]);
    let (window, root) = open_with(cx, home.path(), two_runtimes(), remote, shells, false);
    let build_box = RuntimeId::parse(BUILD_BOX).unwrap_or_else(|| panic!("a runtime id"));
    let this_computer = RuntimeId::of_workspace(&local());
    let show = |cx: &mut TestAppContext, runtime: &RuntimeId| {
        cx.update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| root.show_runtime(runtime, window, cx));
        })
        .unwrap_or_else(|e| panic!("{e}"));
        cx.run_until_parked();
    };
    show(cx, &build_box);
    press(cx, window, "cmd-shift-o");
    restart_item(cx, window, &fake, &local());
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the restart to begin", |_| fake.restarts() == 1);
    let before = current_shell(cx, &root).entity_id();
    show(cx, &this_computer);
    assert_eq!(
        current_shell(cx, &root).entity_id(),
        before,
        "no shell is made while its daemon restarts"
    );
    let _ = answer.send(Ok(true));
    until_ended(cx, window);
}
