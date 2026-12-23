//! A runtime's flows as a shell holds them: the list is read only when a
//! view asks, and again after each `flows_changed` once it was; an older
//! answer is dropped; drafts and canvas positions reach their files through
//! the persistence worker, and come back in a shell made again; a process
//! that does not hold the app home's lock writes none of them.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use chrono::Utc;
use common::flows::{flow, list, summary, FakeFlows, FlowCall, FlowReply};
use common::ui::open_shell_options;
use gpui_kit::{
    px, size, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions,
};
use helmsmith_desktop_app::accessors::FlowsOf;
use helmsmith_desktop_app::app::flows_keep::{Draft, FlowFiles, Saved};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::persistence::PersistenceWorker;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{
    FlowsState, HomeNotHeld, ShellDispatcher, ShellServices,
};
use helmsmith_desktop_app::app::workspaces::RuntimeId;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::flow_page::{FlowLayout, FlowPoint};

/// A runtime's id, made up.
const RUNTIME: &str = "6d1f0d4e-27a4-4f3c-9c1e-0b8f1f8b2c11";

fn runtime() -> RuntimeId {
    RuntimeId::parse(RUNTIME).unwrap_or_else(|| panic!("not a runtime's id"))
}

/// The options of an offline shell, connected at seq 0.
fn options(fake: &Rc<FakeFlows>, files: Option<FlowFiles>) -> ShellOptions {
    let mut options = ShellOptions {
        flow_commands: Some(fake.clone()),
        flow_files: files,
        ..Default::default()
    };
    options.model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 0,
    });
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    options
}

/// The shell's services, once its kept files are loaded.
fn open(cx: &mut TestAppContext, options: ShellOptions) -> ShellServices {
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| shell.services().clone())
}

fn flows(cx: &mut TestAppContext, services: &ShellServices) -> Entity<FlowsState> {
    cx.update(|_| services.flows())
}

/// `flows_changed`, as the link's pump hands it over.
fn flows_changed(cx: &mut TestAppContext, services: &ShellServices, seq: u64) {
    let event = Event {
        seq,
        at: Utc::now(),
        kind: EventKind::FlowsChanged {},
    };
    cx.update(|cx| ShellDispatcher::dispatch(services, Action::Event(event), cx));
    cx.run_until_parked();
}

fn draft(n: u32) -> Draft {
    Draft::new(
        Some(Saved {
            revision: "r1".into(),
            flow: flow("review-and-ship"),
        }),
        serde_json::json!({ "id": "review-and-ship", "nodes": [], "edges": [], "n": n }),
        Utc::now(),
    )
}

fn layout() -> FlowLayout {
    [("start".to_owned(), FlowPoint { x: 4.0, y: 2.0 })]
        .into_iter()
        .collect()
}

#[gpui_kit::test]
fn the_list_is_read_when_asked_and_after_a_change(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeFlows::default());
    let services = open(cx, options(&fake, None));
    let state = flows(cx, &services);
    // Nothing is read before a view asks, a change neither.
    flows_changed(cx, &services, 1);
    assert!(fake.calls.borrow().is_empty());
    assert_eq!(state.read_with(cx, |s, _| s.changes()), 1);

    fake.queue(FlowReply::List(list(vec![summary(
        "review-and-ship",
        "r1",
    )])));
    state.update(cx, |s, cx| s.read_list(cx));
    cx.run_until_parked();
    assert_eq!(*fake.calls.borrow(), vec![FlowCall::List]);
    state.read_with(cx, |s, _| {
        assert_eq!(s.list().map(|l| l.flows.len()), Some(1));
        assert!(!s.list_failed());
    });

    // Once it was read, a change reads it again.
    fake.queue(FlowReply::List(list(Vec::new())));
    flows_changed(cx, &services, 2);
    assert_eq!(*fake.calls.borrow(), vec![FlowCall::List, FlowCall::List]);
    state.read_with(cx, |s, _| {
        assert_eq!(s.changes(), 2);
        assert_eq!(s.list().map(|l| l.flows.len()), Some(0));
    });
}

#[gpui_kit::test]
fn a_failed_read_says_so_and_the_next_one_clears_it(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeFlows::default());
    let services = open(cx, options(&fake, None));
    let state = flows(cx, &services);
    fake.queue_list(FlowReply::refused(
        503,
        "flows_unavailable",
        "Flows are not kept here.",
    ));
    state.update(cx, |s, cx| s.read_list(cx));
    cx.run_until_parked();
    assert!(state.read_with(cx, |s, _| s.list_failed() && s.list().is_none()));
    fake.queue(FlowReply::List(list(Vec::new())));
    state.update(cx, |s, cx| s.read_list(cx));
    cx.run_until_parked();
    assert!(state.read_with(cx, |s, _| !s.list_failed() && s.list().is_some()));
}

#[gpui_kit::test]
fn an_older_answer_is_dropped(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeFlows::default());
    let services = open(cx, options(&fake, None));
    let state = flows(cx, &services);
    state.update(cx, |s, cx| s.read_list(cx));
    state.update(cx, |s, cx| s.read_list(cx));
    cx.run_until_parked();
    assert_eq!(fake.waiting(), 2);
    // The newer read answers first, then the older one.
    fake.answer_at(1, FlowReply::List(list(vec![summary("newer", "r2")])));
    cx.run_until_parked();
    fake.answer_at(0, FlowReply::List(list(vec![summary("older", "r1")])));
    cx.run_until_parked();
    let ids = state.read_with(cx, |s, _| {
        s.list()
            .map(|l| l.flows.iter().map(|f| f.id.clone()).collect::<Vec<_>>())
    });
    assert_eq!(ids, Some(vec!["newer".to_owned()]));
}

#[gpui_kit::test]
fn a_kept_draft_is_on_disk_after_the_worker_runs(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().expect("a temporary folder");
    let worker = Arc::new(PersistenceWorker::held());
    let files = FlowFiles::new(home.path(), &runtime()).with_worker(worker.clone());
    let fake = Rc::new(FakeFlows::default());
    let services = open(cx, options(&fake, Some(files)));
    let state = flows(cx, &services);
    assert!(state.read_with(cx, |s, _| s.kept().is_some() && !s.in_memory()));

    state.update(cx, |s, cx| {
        s.keep_draft("review-and-ship", Some(draft(1)), cx)
    });
    state.update(cx, |s, _| s.keep_layout("review-and-ship", Some(layout())));
    let file = draft_file(home.path());
    assert!(!file.exists(), "written by the worker, not at once");
    assert!(state.read_with(cx, |s, _| {
        s.kept()
            .is_some_and(|k| k.drafts.contains_key("review-and-ship"))
    }));
    worker.drain();
    assert!(file.is_file());

    // A shell made again on the same folder has them back.
    let again = FlowFiles::new(home.path(), &runtime()).with_worker(worker);
    let services = open(cx, options(&fake, Some(again)));
    let state = flows(cx, &services);
    state.read_with(cx, |s, _| {
        let kept = s.kept().expect("loaded");
        assert_eq!(
            kept.drafts.get("review-and-ship"),
            Some(&draft_like(1, kept))
        );
        assert_eq!(kept.layouts.get("review-and-ship"), Some(&layout()));
    });
}

/// The kept draft, whose time is the one it was written with.
fn draft_like(n: u32, kept: &helmsmith_desktop_app::app::flows_keep::Kept) -> Draft {
    let mut expected = draft(n);
    if let Some(found) = kept.drafts.get("review-and-ship") {
        expected.saved_at = found.saved_at;
    }
    expected
}

fn draft_file(home: &Path) -> std::path::PathBuf {
    home.join("app-flows")
        .join(RUNTIME)
        .join("drafts")
        .join("review-and-ship.json")
}

#[gpui_kit::test]
fn an_emptied_draft_leaves_the_kept_files(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().expect("a temporary folder");
    let files = FlowFiles::new(home.path(), &runtime());
    let fake = Rc::new(FakeFlows::default());
    let services = open(cx, options(&fake, Some(files)));
    let state = flows(cx, &services);
    state.update(cx, |s, cx| {
        s.keep_draft("review-and-ship", Some(draft(1)), cx)
    });
    state.update(cx, |s, cx| s.keep_draft("review-and-ship", None, cx));
    assert!(state.read_with(cx, |s, _| s.kept().is_some_and(|k| k.drafts.is_empty())));
    assert_eq!(
        std::fs::read_to_string(draft_file(home.path())).expect("the draft's file"),
        "null"
    );
}

/// A shell built as the app's root builds one in a process that does not
/// hold the app home's lock: the flows' files and the mark that the home is
/// not held, among what it is given.
fn open_not_held(cx: &mut TestAppContext, home: &Path, fake: &Rc<FakeFlows>) -> ShellServices {
    let mut shell_options: helmsmith_desktop_app::app::shell::ShellOptions =
        options(fake, Some(FlowFiles::new(home, &runtime()))).into();
    shell_options.given.set(HomeNotHeld);
    shell_options.features = Some(helmsmith_desktop_app::FEATURES);
    let shell = cx.update(|cx| {
        gpui_kit::init(cx);
        helmsmith_desktop_app::init(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        };
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let (_window, shell) = gpui_kit::open_window(window_options, cx, |window, cx| {
            cx.new(|cx| Shell::new(shell_options, window, cx))
        })
        .unwrap_or_else(|e| panic!("the shell's window did not open: {e}"));
        shell
    });
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| shell.services().clone())
}

#[gpui_kit::test]
fn a_process_without_the_home_s_lock_keeps_drafts_in_memory(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().expect("a temporary folder");
    let fake = Rc::new(FakeFlows::default());
    let services = open_not_held(cx, home.path(), &fake);
    let state = flows(cx, &services);
    assert!(state.read_with(cx, |s, _| s.in_memory()));
    state.update(cx, |s, cx| {
        s.keep_draft("review-and-ship", Some(draft(1)), cx)
    });
    state.update(cx, |s, _| s.keep_layout("review-and-ship", Some(layout())));
    assert!(state.read_with(cx, |s, _| {
        s.kept()
            .is_some_and(|k| k.drafts.contains_key("review-and-ship"))
    }));
    assert!(!home.path().join("app-flows").exists());
}

/// The app's own features give each shell its runtime's flow files, in
/// the Workspace's folder: what the root's shells get.
#[test]
fn the_app_gives_each_runtime_its_flow_files() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
    let given = (helmsmith_desktop_app::FEATURES.given)(home.path(), &runtime());
    let files = given
        .get::<FlowFiles>()
        .unwrap_or_else(|| panic!("no flow files were given"));
    assert!(!files.is_in_memory());
    files.write_draft("review-and-ship", Some(&draft(1)));
    assert!(draft_file(home.path()).is_file());
}
