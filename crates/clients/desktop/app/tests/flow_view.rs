//! The Flows view: the button on the left opens it over the center, it shows one flow at a
//! time in a page of its own, and runs that flow's editor. Headless (`#[gpui_kit::test]`),
//! with the flows' commands faked (`FakeFlows`), the pages faked (`FakePages`), whose test speaks
//! as the page, and the pages' host recording. Flows are made up: `implement-and-review`,
//! `review-and-ship`.

mod common;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use common::flows::{flow, list, summary, FakeFlows, FlowCall, FlowReply};
use common::pages::FakePages;
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::TabsShell;
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, TestAppContext, WindowHandle};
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
    banner_button_id, FLOW_LIST_TRY_AGAIN_ID, FLOW_PLACE_ID, FLOW_STATE_ID, FLOW_TITLE_ID,
    LIST_FAILED, START_FLOW,
};
use helmsmith_flows_model::editor::{texts, BannerAction};
use helmsmith_flows_model::new_flow::{new_flow, Start};
use helmsmith_protocol::flow::{FlowPlace, FlowRecord};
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
    _home: tempfile::TempDir,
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
        let fake = Rc::new(FakeFlows::default());
        let pages = FakePages::installed(cx);
        let shared = SharedHost::new(RecordingHost::default());
        let host = shared.handle();
        let tab_host: TabHostFactory =
            Box::new(move |_| Box::new(shared) as Box<dyn helmsmith_center_host::CenterTabHost>);
        let options = ShellOptions {
            connection_info: Some(fake_connection()),
            flow_commands: Some(fake.clone()),
            flow_files: Some(files(home.path())),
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
            _home: home,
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

    fn reads_of(&self, id: &str) -> usize {
        let read = FlowCall::Read(id.into());
        self.fake
            .calls()
            .iter()
            .filter(|call| **call == read)
            .count()
    }
}

/// The start's flow, as New flow makes it.
fn the_start() -> Value {
    new_flow(START_FLOW, Start::ImplementAndReview)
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

/// The daemon's answer that no flow of that id is kept.
fn not_found() -> FlowReply {
    FlowReply::refused(404, "flow_not_found", "No flow of that id is kept here.")
}

/// The start's flow with one more step.
fn edited() -> Value {
    let mut flow = the_start();
    if let Some(nodes) = flow.get_mut("nodes").and_then(Value::as_array_mut) {
        nodes.push(json!({ "id": "notes", "kind": "trigger", "config": { "kind": "manual" } }));
    }
    flow
}

/// A view opened on the start made anew: no flows listed, none kept.
fn on_a_new_start(cx: &mut TestAppContext) -> View {
    let view = View::open(cx, true, |_| {});
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    view.fake.queue(not_found());
    click(cx, view.window(), flows_button());
    view.ready(cx);
    view
}

#[gpui_kit::test]
fn the_button_opens_the_start(cx: &mut TestAppContext) {
    let view = on_a_new_start(cx);
    assert_eq!(view.fake.calls()[0], FlowCall::List, "the list is read");
    assert_eq!(view.reads_of(START_FLOW), 1, "then the start is read");
    let draft = view
        .draft(cx, START_FLOW)
        .unwrap_or_else(|| panic!("the start is kept as a draft"));
    assert!(draft.base.is_none(), "never saved");
    assert_eq!(draft.flow, the_start());
    assert_eq!(view.pages_opened().len(), 1, "one page");
    assert_eq!(view.last_open(), (1, the_start()), "drawn in it");
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: implement-and-review •")
    );
    assert_eq!(view.texts_in(cx, FLOW_PLACE_ID), [texts::NOT_SAVED_YET]);
}

#[gpui_kit::test]
fn opening_again_keeps_what_was_drawn(cx: &mut TestAppContext) {
    let view = on_a_new_start(cx);
    view.edit(cx, 1, edited());
    let kept = view.draft(cx, START_FLOW).map(|draft| draft.flow);
    assert_eq!(kept, Some(edited()), "the edit is kept at once");

    click(cx, view.window(), flows_button());
    click(cx, view.window(), flows_button());
    assert_eq!(view.pages_opened().len(), 1, "the same page");
    let (id, _) = view.page();
    assert_eq!(view.told(id).len(), 1, "told nothing anew");
    let kept = view.draft(cx, START_FLOW).map(|draft| draft.flow);
    assert_eq!(kept, Some(edited()), "the edit stays");
    assert_eq!(view.fake.calls().len(), 2, "nothing more is read");
}

#[gpui_kit::test]
fn a_flow_of_that_name_is_opened_not_replaced(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake
        .queue_list(FlowReply::List(list(vec![summary(START_FLOW, "r1")])));
    let saved = flow(START_FLOW);
    view.fake
        .queue(FlowReply::Record(record(saved.clone(), "r1")));
    click(cx, view.window(), flows_button());
    view.ready(cx);
    assert_eq!(view.last_open(), (1, saved), "the runtime's own flow");
    assert!(view.draft(cx, START_FLOW).is_none(), "no draft is made");
    assert_eq!(
        view.name_of(cx, FLOW_TITLE_ID).as_deref(),
        Some("Flow: implement-and-review")
    );
    assert_eq!(view.texts_in(cx, FLOW_PLACE_ID), ["main"]);
}

#[gpui_kit::test]
fn offline_it_says_so_and_opens_on_connecting(cx: &mut TestAppContext) {
    // With no draft: the view's own sentence.
    let view = View::open(cx, false, |_| {});
    click(cx, view.window(), flows_button());
    assert_eq!(view.texts_in(cx, FLOW_STATE_ID), [LIST_FAILED]);
    assert!(drawn(cx, view.window(), FLOW_LIST_TRY_AGAIN_ID));
    assert!(view.pages_opened().is_empty(), "no page yet");
    assert!(view.fake.calls().is_empty(), "nothing is read offline");
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    view.fake.queue(not_found());
    view.connect(cx);
    view.ready(cx);
    assert_eq!(view.last_open(), (1, the_start()), "it goes on by itself");

    // With a draft: the editor's banner.
    let view = View::open(cx, false, |folder| {
        let draft = Draft::new(None, edited(), chrono::Utc::now());
        files(folder).write_draft(START_FLOW, Some(&draft));
    });
    click(cx, view.window(), flows_button());
    view.ready(cx);
    let (id, _) = view.page();
    assert!(view.told(id).is_empty(), "nothing is drawn before a read");
    let banner = view.texts_in(cx, "flow-banner");
    assert!(
        banner.iter().any(|text| text == texts::READ_FAILED),
        "{banner:?}"
    );
    assert!(drawn(
        cx,
        view.window(),
        banner_button_id(BannerAction::TryAgain)
    ));
    view.fake.queue(not_found());
    view.connect(cx);
    assert_eq!(view.last_open(), (1, edited()), "the draft, once read");
    assert!(view.texts_in(cx, "flow-banner").is_empty());
}

#[gpui_kit::test]
fn a_page_that_reloads_gets_the_edits_back(cx: &mut TestAppContext) {
    let view = on_a_new_start(cx);
    view.edit(cx, 1, edited());
    view.say(cx, PageNews::Ended { for_good: false });
    view.ready(cx);
    assert_eq!(view.last_open(), (2, edited()), "opened anew with the edit");
    assert_eq!(view.pages_opened().len(), 1, "on the same page");
    let draft = view.draft(cx, START_FLOW);
    assert_eq!(draft.map(|d| d.flow), Some(edited()));
}
