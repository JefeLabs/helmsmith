//! The Flows view: the button on the left opens it over the center, it shows one flow at a
//! time in a page of its own, and runs that flow's editor. Headless (`#[gpui_kit::test]`),
//! with the flows' commands faked (`FakeFlows`), the pages faked (`FakePages`), whose test speaks
//! as the page, and the pages' host recording. Flows are made up: `implement-and-review`,
//! `review-and-ship`.

mod common;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use common::flows::{list, summary, FakeFlows, FlowCall, FlowReply};
use common::pages::FakePages;
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::TabsShell;
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, TestAppContext, VisualTestContext, WindowHandle};
use helmsmith_center_host::{
    HostCall, PageMessage, PageNews, RecordingHost, TabEvent, TabId, TabKind as HostTabKind,
};
use helmsmith_desktop_app::accessors::FlowsOf as _;
use helmsmith_desktop_app::app::flows_keep::{Draft, FlowFiles};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::TabHostFactory;
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::workspaces::RuntimeId;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_flows_desktop::views::flow_panel::{
    banner_button_id, close_flow, flow_on_screen, open_flow, FLOW_DISCARD_ID,
    FLOW_LIST_TRY_AGAIN_ID, FLOW_PLACE_ID, FLOW_PROBLEM_ID, FLOW_SAVE_ID, FLOW_STATE_ID,
    FLOW_TITLE_ID, FLOW_TYPED_ID, LIST_FAILED, NO_FLOWS,
};
use helmsmith_flows_model::editor::{texts, BannerAction};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::flow::{FlowPlace, FlowProblem, FlowRecord, SaveFlowRequest};
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage};
use serde_json::{json, Value};

/// The runtime the shell is of.
const RUNTIME: &str = "4f1c2a6e-8b1d-4c3e-9a7f-2d5e6b7c8a90";

/// The Flows button.
fn flows_button() -> ElementId {
    ElementId::Name("full-view-flows".into())
}

/// A shell with the app's features, its flows' commands `fake`, its files in a scratch
/// Workspace folder, its pages `FakePages` on a recording host.
struct View {
    shell: TabsShell,
    fake: Rc<FakeFlows>,
    host: Rc<RefCell<RecordingHost>>,
    pages: FakePages,
    _home: Option<tempfile::TempDir>,
}

fn runtime() -> RuntimeId {
    RuntimeId::parse(RUNTIME).unwrap_or_else(|| panic!("a runtime id"))
}

/// The flow files of the Workspace folder `folder`.
fn files(folder: &Path) -> FlowFiles {
    FlowFiles::new(folder, &runtime())
}

impl View {
    /// Opens the shell; `connected`: it is given a snapshot and the connection. `before` runs
    /// on the Workspace folder first, as a run before this one left it.
    fn open(cx: &mut TestAppContext, connected: bool, before: impl FnOnce(&Path)) -> View {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
        before(home.path());
        let mut view = View::open_at(cx, connected, home.path());
        view._home = Some(home);
        view
    }

    /// Opens the shell on the Workspace folder `folder`.
    fn open_at(cx: &mut TestAppContext, connected: bool, folder: &Path) -> View {
        let fake = Rc::new(FakeFlows::default());
        let pages = FakePages::installed(cx);
        let shared = SharedHost::new(RecordingHost::default());
        let host = shared.handle();
        let tab_host: TabHostFactory =
            Box::new(move |_| Box::new(shared) as Box<dyn helmsmith_center_host::CenterTabHost>);
        let options = ShellOptions {
            connection_info: Some(fake_connection()),
            flow_commands: Some(fake.clone()),
            flow_files: Some(files(folder)),
            tab_host: Some(tab_host),
            ..Default::default()
        };
        let (window, shell) = open_shell_options(cx, options, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let view = View {
            shell: TabsShell {
                window,
                shell,
                state,
            },
            fake,
            host,
            pages,
            _home: None,
        };
        if connected {
            view.connect(cx);
        }
        frame(cx, window);
        view
    }

    fn window(&self) -> WindowHandle<Root> {
        self.shell.window
    }

    /// The shell is given a snapshot and the connection.
    fn connect(&self, cx: &mut TestAppContext) {
        self.shell.dispatch(
            cx,
            Action::Snapshot {
                agents: Vec::new(),
                repos: Vec::new(),
                latest_seq: 1,
            },
        );
        self.shell
            .dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    }

    /// The flow pages opened on the host, in order: (id, kind).
    fn pages_opened(&self) -> Vec<(TabId, HostTabKind)> {
        self.host
            .borrow()
            .calls()
            .iter()
            .filter_map(|call| match call {
                HostCall::Open { spec, .. } if matches!(spec.kind, HostTabKind::Feature { .. }) => {
                    Some((spec.id, spec.kind.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// The last flow page opened.
    fn page(&self) -> (TabId, HostTabKind) {
        match self.pages_opened().last() {
            Some(page) => page.clone(),
            None => panic!("no flow page was opened"),
        }
    }

    /// What the app told page `id`, in order.
    fn told(&self, id: TabId) -> Vec<FlowPageEvent> {
        self.host
            .borrow()
            .calls()
            .iter()
            .filter_map(|call| match call {
                HostCall::PushEvent {
                    id: to,
                    event: TabEvent::Flow(event),
                } if *to == id => Some(event.clone()),
                _ => None,
            })
            .collect()
    }

    /// The last flow the page was opened with: (round, flow).
    fn last_open(&self) -> (u64, Value) {
        let (id, _) = self.page();
        let opened = self
            .told(id)
            .into_iter()
            .rev()
            .find_map(|event| match event {
                FlowPageEvent::Open { round, flow, .. } => Some((round, flow)),
                _ => None,
            });
        opened.unwrap_or_else(|| panic!("the page was opened with no flow"))
    }

    /// The last page opened says `news`.
    fn say(&self, cx: &mut TestAppContext, news: PageNews) {
        let (_, kind) = self.page();
        cx.update(|cx| self.pages.say(&kind, news, cx));
        frame(cx, self.window());
    }

    fn ready(&self, cx: &mut TestAppContext) {
        self.say(cx, PageNews::Said(PageMessage::Ready));
    }

    /// The page says the person's flow is now `flow`, in `round`.
    fn edit(&self, cx: &mut TestAppContext, round: u64, flow: Value) {
        self.say(
            cx,
            PageNews::Said(PageMessage::Flow(FlowPageMessage::Flow {
                round,
                flow,
                ask: None,
                unapplied: false,
            })),
        );
    }

    /// The draft kept for flow `id`.
    fn draft(&self, cx: &mut TestAppContext, id: &str) -> Option<Draft> {
        let flows = self
            .shell
            .shell
            .read_with(cx, |shell, _| shell.services().flows());
        flows.read_with(cx, |flows, _| {
            flows.kept().and_then(|kept| kept.drafts.get(id).cloned())
        })
    }

    fn name_of(&self, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        with_window(cx, self.window(), |window, _| {
            window
                .try_find(id)
                .and_then(|e| e.label().map(str::to_owned))
        })
    }

    fn texts_in(&self, cx: &mut TestAppContext, id: &'static str) -> Vec<String> {
        let id = ElementId::Name(id.into());
        with_window(cx, self.window(), |window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|text| text.path().contains(&id))
                .map(|text| text.text().to_owned())
                .collect()
        })
    }

    fn services(
        &self,
        cx: &TestAppContext,
    ) -> helmsmith_desktop_app::app::shell_state::ShellServices {
        self.shell
            .shell
            .read_with(cx, |shell, _| shell.services().clone())
    }

    /// Shows flow `id` in the view, as the picker does.
    fn show(&self, cx: &mut TestAppContext, id: &str) {
        let services = self.services(cx);
        cx.update(|cx| open_flow(id, &services, cx));
        frame(cx, self.window());
    }

    /// The daemon tells of a change to the flows.
    fn flows_changed(&self, cx: &mut TestAppContext, seq: u64) {
        self.shell.dispatch(
            cx,
            Action::Event(Event {
                seq,
                at: chrono::Utc::now(),
                kind: EventKind::FlowsChanged {},
            }),
        );
    }

    /// The saves sent, in order.
    fn saves(&self) -> Vec<(String, SaveFlowRequest)> {
        self.fake
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                FlowCall::Save(id, request) => Some((id, request)),
                _ => None,
            })
            .collect()
    }

    /// The ask the page was last told, of page `id`.
    fn last_ask(&self, id: TabId) -> Option<u64> {
        self.told(id)
            .into_iter()
            .rev()
            .find_map(|event| match event {
                FlowPageEvent::Ask { ask, .. } => Some(ask),
                _ => None,
            })
    }

    /// Page `kind` answers ask `ask` with `flow`.
    fn answer(
        &self,
        cx: &mut TestAppContext,
        kind: &HostTabKind,
        round: u64,
        ask: u64,
        flow: Value,
        unapplied: bool,
    ) {
        let news = PageNews::Said(PageMessage::Flow(FlowPageMessage::Flow {
            round,
            flow,
            ask: Some(ask),
            unapplied,
        }));
        cx.update(|cx| self.pages.say(kind, news, cx));
        frame(cx, self.window());
    }

    /// Page `kind` says `news`.
    fn say_on(&self, cx: &mut TestAppContext, kind: &HostTabKind, news: PageNews) {
        cx.update(|cx| self.pages.say(kind, news, cx));
        frame(cx, self.window());
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        with_window(cx, self.window(), |window, cx| window.press(key, cx));
        frame(cx, self.window());
    }

    fn view_open(&self, cx: &TestAppContext) -> bool {
        self.shell
            .shell
            .read_with(cx, |shell, cx| shell.full_view(cx))
            == Some("flows")
    }

    fn closed_page(&self, id: TabId) -> bool {
        self.host
            .borrow()
            .calls()
            .iter()
            .any(|call| *call == HostCall::Close(id))
    }

    fn reads_of(&self, id: &str) -> usize {
        let read = FlowCall::Read(id.into());
        self.fake
            .calls()
            .iter()
            .filter(|call| **call == read)
            .count()
    }
}

/// A version of flow `id` with the steps `steps`.
fn version(id: &str, steps: &[&str]) -> Value {
    let nodes: Vec<Value> = steps
        .iter()
        .map(|step| json!({ "id": step, "kind": "trigger", "config": { "kind": "manual" } }))
        .collect();
    json!({ "id": id, "nodes": nodes, "edges": [] })
}

const RS: &str = "review-and-ship";
const IR: &str = "implement-and-review";

/// Versions of review-and-ship.
#[allow(non_snake_case)]
fn A() -> Value {
    version(RS, &["start"])
}
#[allow(non_snake_case)]
fn B() -> Value {
    version(RS, &["start", "build"])
}
#[allow(non_snake_case)]
fn C() -> Value {
    version(RS, &["start", "review"])
}

/// A record of `flow`, on main at `revision`.
fn record(flow: Value, revision: &str) -> FlowRecord {
    FlowRecord {
        flow,
        place: FlowPlace::Main,
        branch: None,
        revision: revision.into(),
        problem: None,
        not_run: Vec::new(),
        read_only: false,
    }
}

/// A view on the runtime's flows `listed`, each at `r1`, opened and shown on the first: its
/// record `first` read, its page ready.
fn opened_on(cx: &mut TestAppContext, listed: &[&str], first: Value) -> View {
    let view = View::open(cx, true, |_| {});
    let summaries = listed.iter().map(|id| summary(id, "r1")).collect();
    view.fake.queue_list(FlowReply::List(list(summaries)));
    view.fake.queue(FlowReply::Record(record(first, "r1")));
    click(cx, view.window(), flows_button());
    view.ready(cx);
    view
}

/// review-and-ship opened at r1 holding A.
fn on_a(cx: &mut TestAppContext) -> View {
    opened_on(cx, &[RS], A())
}

/// Save pressed, and the page's answer `flow`: the save sent.
fn save_with(cx: &mut TestAppContext, view: &View, flow: Value) {
    click(cx, view.window(), FLOW_SAVE_ID);
    let (id, kind) = view.page();
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("Save asks the page"));
    view.answer(cx, &kind, view.last_open().0, ask, flow, false);
}

// ----------------------------------------------------------- reading and saving

#[gpui_kit::test]
fn a_flow_is_read_and_opened_in_its_page(cx: &mut TestAppContext) {
    let view = on_a(cx);
    assert_eq!(
        view.fake.calls()[..2],
        [FlowCall::List, FlowCall::Read(RS.into())]
    );
    assert_eq!(view.last_open(), (1, A()));
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship")
    );
    assert_eq!(view.texts_in(cx, FLOW_PLACE_ID), ["main"]);
}

#[gpui_kit::test]
fn save_asks_the_page_then_puts_with_the_revision(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    save_with(cx, &view, B());
    assert_eq!(
        view.saves(),
        [(
            RS.to_owned(),
            SaveFlowRequest {
                flow: B(),
                base_revision: Some("r1".into()),
                replace: false
            }
        )]
    );
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship")
    );
    assert!(view.draft(cx, RS).is_none(), "saved: no draft");
}

#[gpui_kit::test]
fn cmd_s_saves(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    let (id, _) = view.page();
    view.press(cx, "cmd-s");
    assert!(
        view.last_ask(id).is_some(),
        "⌘S asks the page, as Save does"
    );
}

#[gpui_kit::test]
fn cmd_s_saves_right_after_the_button(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    save_with(cx, &view, B());
    view.edit(cx, 1, C());
    let (id, _) = view.page();
    let before = view.last_ask(id);
    view.press(cx, "cmd-s");
    assert_ne!(
        view.last_ask(id),
        before,
        "the keys work with the button focused"
    );
}

#[gpui_kit::test]
fn a_refusal_is_shown_in_the_view(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    let sentence = "A flow has at most 100 steps; this one has 101.";
    view.fake
        .queue(FlowReply::refused(422, "invalid_flow", sentence));
    save_with(cx, &view, B());
    assert_eq!(
        view.texts_in(cx, FLOW_PROBLEM_ID),
        [sentence],
        "in the daemon's words"
    );
    assert_eq!(
        view.draft(cx, RS).map(|d| d.flow),
        Some(B()),
        "the edits stay"
    );
}

#[gpui_kit::test]
fn an_invalid_saved_version_is_replaced_only_when_confirmed(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    let sentence = "The saved file is not a valid flow.";
    view.fake
        .queue(FlowReply::refused(409, "flow_replace_needed", sentence));
    save_with(cx, &view, B());
    assert_eq!(view.saves().len(), 1);
    let banner = view.texts_in(cx, "flow-banner");
    assert!(
        banner.contains(&format!("{sentence} {}", texts::REPLACE_LOST)),
        "{banner:?}"
    );
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    click(cx, view.window(), banner_button_id(BannerAction::Replace));
    let saves = view.saves();
    assert_eq!(saves.len(), 2);
    assert!(saves[1].1.replace, "the second PUT replaces");
}

#[gpui_kit::test]
fn a_newer_helmsmith_s_flow_is_read_only(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake
        .queue_list(FlowReply::List(list(vec![summary(RS, "r1")])));
    let sentence = "This flow was saved by a newer Helmsmith.";
    view.fake.queue(FlowReply::Record(FlowRecord {
        read_only: true,
        problem: Some(FlowProblem {
            path: "version".into(),
            message: sentence.into(),
        }),
        ..record(A(), "r1")
    }));
    click(cx, view.window(), flows_button());
    view.ready(cx);
    let (id, _) = view.page();
    let opened = view.told(id);
    assert!(
        matches!(
            opened.as_slice(),
            [FlowPageEvent::Open {
                read_only: true,
                ..
            }]
        ),
        "{opened:?}"
    );
    assert_eq!(view.texts_in(cx, FLOW_PROBLEM_ID), [sentence]);
    view.press(cx, "cmd-s");
    assert_eq!(view.last_ask(id), None, "nothing to save");
}

#[gpui_kit::test]
fn flows_changed_with_edits_shows_both_and_keeps_mine(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.fake.queue(FlowReply::Record(record(C(), "r2")));
    view.flows_changed(cx, 2);
    let (id, _) = view.page();
    let told = view.told(id);
    assert!(
        matches!(told.last(), Some(FlowPageEvent::Compare { .. })),
        "both versions: {told:?}"
    );
    assert!(view
        .texts_in(cx, "flow-banner")
        .contains(&texts::CONFLICT.to_owned()));
    click(cx, view.window(), banner_button_id(BannerAction::KeepMine));
    let told = view.told(id);
    assert!(
        matches!(told.last(), Some(FlowPageEvent::EndCompare { .. })),
        "{told:?} {:?}",
        view.texts_in(cx, "flow-banner")
    );
    assert!(view
        .texts_in(cx, "flow-banner")
        .contains(&texts::KEPT_MINE.to_owned()));
    assert_eq!(view.draft(cx, RS).map(|d| d.flow), Some(B()));
}

#[gpui_kit::test]
fn flows_changed_without_edits_shows_the_new_version(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.fake.queue(FlowReply::Record(record(C(), "r2")));
    view.flows_changed(cx, 2);
    assert_eq!(view.last_open(), (2, C()));
    assert!(view.texts_in(cx, "flow-banner").is_empty());
}

#[gpui_kit::test]
fn the_header_marks_unsaved_edits(cx: &mut TestAppContext) {
    let view = on_a(cx);
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship")
    );
    view.edit(cx, 1, B());
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship •")
    );
    click(cx, view.window(), FLOW_DISCARD_ID);
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship")
    );
    assert_eq!(
        view.last_open(),
        (2, A()),
        "Discard edits shows the saved version"
    );
}

#[gpui_kit::test]
fn a_press_in_its_page_makes_no_tab_active(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let (id, _) = view.page();
    let active = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            view.shell
                .state
                .read(cx)
                .services()
                .tabs
                .read(cx)
                .active_tab()
        })
    };
    let before = active(cx);
    view.host.borrow().page_activated(id);
    frame(cx, view.window());
    assert_eq!(active(cx), before, "no tab becomes active");
    assert!(view.view_open(cx), "the view stays open");
}

// ------------------------------------------------------------ one flow after another

/// review-and-ship opened holding A, implement-and-review listed beside it.
fn on_two(cx: &mut TestAppContext) -> View {
    opened_on(cx, &[IR, RS], version(IR, &["start"]))
}

#[gpui_kit::test]
fn showing_another_flow_keeps_the_edits(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let first = version(IR, &["start"]);
    let edited = version(IR, &["start", "build"]);
    let (first_id, first_kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    let ask = view
        .last_ask(first_id)
        .unwrap_or_else(|| panic!("the page is asked first"));
    view.answer(cx, &first_kind, 1, ask, edited.clone(), false);
    assert_eq!(
        view.draft(cx, IR).map(|d| d.flow),
        Some(edited.clone()),
        "the edit is kept"
    );
    assert_eq!(view.pages_opened().len(), 2);
    view.ready(cx);
    assert_eq!(view.last_open(), (1, A()));

    view.fake.queue(FlowReply::Record(record(first, "r1")));
    view.show(cx, IR);
    let (second_id, second_kind) = view.page();
    let _ = second_id;
    let (rs_id, rs_kind) = view.pages_opened()[1].clone();
    let ask = view.last_ask(rs_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &rs_kind, 1, ask, A(), false);
    let _ = second_kind;
    view.ready(cx);
    assert_eq!(view.last_open(), (1, edited), "the edits are back");
    let banner = view.texts_in(cx, "flow-banner");
    assert!(
        banner
            .iter()
            .any(|t| t.starts_with("Unsaved changes from ")),
        "{banner:?}"
    );
}

#[gpui_kit::test]
fn each_flow_shown_has_its_own_page(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first_id, first_kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, version(IR, &["start"]), false);
    let (second_id, second_kind) = view.page();
    assert_ne!(second_id, first_id, "another page");
    assert_ne!(second_kind, first_kind, "with another key");
    let closed = view
        .host
        .borrow()
        .calls()
        .iter()
        .any(|call| *call == HostCall::Close(first_id));
    assert!(closed, "the first page is closed");
}

#[gpui_kit::test]
fn a_late_edit_of_the_last_flow_never_lands_on_this_one(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let edited = version(IR, &["start", "build"]);
    let (first_id, first_kind) = view.page();
    view.edit(cx, 1, edited.clone());
    // Its save is sent and waits for the daemon.
    click(cx, view.window(), FLOW_SAVE_ID);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, edited.clone(), false);
    assert_eq!(view.fake.waiting(), 1, "the save waits");
    // Shown again, the close goes at once.
    view.show(cx, RS);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    assert!(view.closed_page(first_id));
    view.ready(cx);
    assert_eq!(view.last_open(), (1, A()), "both flows at round 1");

    view.fake
        .answer(FlowReply::Record(record(version(IR, &["late"]), "r9")));
    frame(cx, view.window());
    let message = |message| PageNews::Said(PageMessage::Flow(message));
    view.say_on(
        cx,
        &first_kind,
        message(FlowPageMessage::Flow {
            round: 1,
            flow: version(RS, &["late"]),
            ask: None,
            unapplied: false,
        }),
    );
    view.say_on(
        cx,
        &first_kind,
        message(FlowPageMessage::Layout {
            round: 1,
            layout: Default::default(),
        }),
    );
    view.say_on(
        cx,
        &first_kind,
        message(FlowPageMessage::Typing {
            round: 1,
            text: Some("late".into()),
        }),
    );
    assert!(
        view.draft(cx, RS).is_none(),
        "nothing lands on the flow shown"
    );
    assert_eq!(
        view.draft(cx, IR).map(|d| d.flow),
        Some(edited),
        "nor on the last one's draft"
    );
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship")
    );
}

#[gpui_kit::test]
fn text_that_is_not_valid_keeps_this_flow_once(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first_id, first_kind) = view.page();
    view.show(cx, RS);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, version(IR, &["start"]), true);
    assert_eq!(view.pages_opened().len(), 1, "this flow stays");
    assert_eq!(view.texts_in(cx, FLOW_PROBLEM_ID), [texts::UNAPPLIED]);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    assert_eq!(view.pages_opened().len(), 2, "choosing again goes on");
    view.ready(cx);
    assert_eq!(view.last_open(), (1, A()));
}

#[gpui_kit::test]
fn a_silent_page_does_not_block_showing_another_flow(cx: &mut TestAppContext) {
    let view = on_two(cx);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    assert_eq!(view.pages_opened().len(), 1, "the page is asked first");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    frame(cx, view.window());
    assert_eq!(view.pages_opened().len(), 2, "silence closes it");
}

// -------------------------------------------------------------- leaving and ending

#[gpui_kit::test]
fn leaving_the_view_keeps_the_edits(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let (id, kind) = view.page();
    click(cx, view.window(), flows_button());
    assert!(!view.view_open(cx), "left at once");
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("the field being typed in is asked for"));
    view.answer(cx, &kind, 1, ask, B(), true);
    assert_eq!(view.draft(cx, RS).map(|d| d.flow), Some(B()));
    assert!(view.texts_in(cx, FLOW_PROBLEM_ID).is_empty(), "no sentence");
}

#[gpui_kit::test]
fn edits_survive_a_restart(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let open = |cx: &mut TestAppContext| {
        let view = View::open_at(cx, true, home.path());
        view.fake
            .queue_list(FlowReply::List(list(vec![summary(RS, "r1")])));
        view.fake.queue(FlowReply::Record(record(A(), "r1")));
        click(cx, view.window(), flows_button());
        view.ready(cx);
        view
    };
    let first = open(cx);
    first.edit(cx, 1, B());
    let shell = first.shell.shell.clone();
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    let again = open(cx);
    assert_eq!(again.last_open(), (1, B()), "the edits from before");
    let banner = again.texts_in(cx, "flow-banner");
    assert!(
        banner
            .iter()
            .any(|t| t.starts_with("Unsaved changes from ")),
        "{banner:?}"
    );
}

#[gpui_kit::test]
fn a_page_that_ends_twice_keeps_the_edits_and_can_still_save(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.say(cx, PageNews::Ended { for_good: false });
    view.ready(cx);
    view.say(cx, PageNews::Ended { for_good: true });
    assert!(view
        .texts_in(cx, "flow-banner")
        .contains(&texts::STOPPED.to_owned()));
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    click(cx, view.window(), FLOW_SAVE_ID);
    assert_eq!(view.saves().last().map(|(_, r)| r.flow.clone()), Some(B()));
}

#[gpui_kit::test]
fn a_page_that_ended_twice_can_be_opened_again(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.say(
        cx,
        PageNews::Said(PageMessage::Flow(FlowPageMessage::Typing {
            round: 1,
            text: Some("half a prompt".into()),
        })),
    );
    view.say(cx, PageNews::Ended { for_good: true });
    let (first, _) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    click(cx, view.window(), banner_button_id(BannerAction::OpenAgain));
    let (second, _) = view.page();
    assert_ne!(first, second, "a new page");
    view.ready(cx);
    assert_eq!(view.last_open(), (1, B()), "with the edits");
    let typed = view.texts_in(cx, FLOW_TYPED_ID);
    assert!(typed.contains(&"half a prompt".to_owned()), "{typed:?}");
}

// ------------------------------------------------------------------------ opening

#[gpui_kit::test]
fn the_first_opening_shows_the_first_flow_that_opens(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    let mut gone = summary("alpha", "r1");
    gone.deleted = true;
    view.fake.queue_list(FlowReply::List(list(vec![
        summary("zeta", "r1"),
        gone,
        summary("beta", "r1"),
    ])));
    view.fake
        .queue(FlowReply::Record(record(version("beta", &["start"]), "r1")));
    click(cx, view.window(), flows_button());
    assert_eq!(
        view.reads_of("beta"),
        1,
        "alpha is deleted and has no draft"
    );
    assert_eq!(view.reads_of("alpha"), 0);
}

#[gpui_kit::test]
fn opening_again_shows_the_flow_it_held(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first_id, first_kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, version(IR, &["start"]), false);
    view.ready(cx);
    click(cx, view.window(), flows_button());
    view.fake.queue_list(FlowReply::List(list(vec![
        summary(IR, "r1"),
        summary(RS, "r1"),
    ])));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    click(cx, view.window(), flows_button());
    assert_eq!(view.pages_opened().len(), 2, "the same page");
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: review-and-ship")
    );
    assert!(view.reads_of(RS) >= 2, "read again as it opens");
}

#[gpui_kit::test]
fn with_no_flows_it_says_so(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    click(cx, view.window(), flows_button());
    assert_eq!(view.texts_in(cx, FLOW_STATE_ID), [NO_FLOWS]);
    assert!(view.pages_opened().is_empty());
}

#[gpui_kit::test]
fn nothing_is_read_before_the_view_opens(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.flows_changed(cx, 2);
    with_window(cx, view.window(), |window, _| window.activate_window());
    frame(cx, view.window());
    assert!(view.fake.calls().is_empty(), "{:?}", view.fake.calls());
}

#[gpui_kit::test]
fn offline_the_window_becoming_active_reads_nothing(cx: &mut TestAppContext) {
    let view = View::open(cx, false, |_| {});
    click(cx, view.window(), flows_button());
    assert_eq!(view.texts_in(cx, FLOW_STATE_ID), [LIST_FAILED]);
    assert!(drawn(cx, view.window(), FLOW_LIST_TRY_AGAIN_ID));
    VisualTestContext::from_window(view.window().into(), cx).deactivate_window();
    with_window(cx, view.window(), |window, _| window.activate_window());
    frame(cx, view.window());
    assert!(view.fake.calls().is_empty(), "{:?}", view.fake.calls());
}

#[gpui_kit::test]
fn online_the_window_becoming_active_reads_again(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let before = view.fake.calls().len();
    VisualTestContext::from_window(view.window().into(), cx).deactivate_window();
    view.fake
        .queue_list(FlowReply::List(list(vec![summary(RS, "r1")])));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    with_window(cx, view.window(), |window, _| window.activate_window());
    frame(cx, view.window());
    let calls = view.fake.calls();
    assert_eq!(calls[before..], [FlowCall::List, FlowCall::Read(RS.into())]);
}

#[gpui_kit::test]
fn copy_and_close_from_outside_the_view(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let services = view.services(cx);
    let (id, kind) = view.page();
    let copy = cx.update(|cx| flow_on_screen(IR, &services, cx));
    let Some(copy) = copy else {
        panic!("the flow shown answers");
    };
    assert!(
        cx.update(|cx| flow_on_screen(RS, &services, cx)).is_none(),
        "another does not"
    );
    let ask = view.last_ask(id).unwrap_or_else(|| panic!("asked"));
    let edited = version(IR, &["start", "build"]);
    view.answer(cx, &kind, 1, ask, edited.clone(), false);
    let handed = futures::executor::block_on(copy);
    assert_eq!(handed.map(|(flow, _)| flow), Some(edited));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    cx.update(|cx| close_flow(IR, &services, cx));
    frame(cx, view.window());
    assert!(view.closed_page(id), "closed at once");
    assert_eq!(view.reads_of(RS), 1, "and the next one is shown");
}

#[gpui_kit::test]
fn a_page_that_reloads_gets_the_edits_back(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.say(cx, PageNews::Ended { for_good: false });
    view.ready(cx);
    assert_eq!(view.last_open(), (2, B()), "opened anew with the edit");
    assert_eq!(view.pages_opened().len(), 1, "on the same page");
}
