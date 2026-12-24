//! The Flows view as its tests open it: a shell with the app's features, its flows' commands
//! faked ([`FakeFlows`]), its files in a scratch Workspace folder, and its pages faked
//! ([`FakePages`]) on a recording host. Flows are made up: `review-and-ship`,
//! `implement-and-review`.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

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
use helmsmith_desktop_app::app::views::full_view_frame::ids::{card_id, switcher_id};
use helmsmith_desktop_app::app::workspaces::RuntimeId;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_flows_desktop::views::flow_panel::{open_flow, FLOW_SAVE_ID};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::flow::{FlowPlace, FlowRecord, SaveFlowRequest};
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage};
use serde_json::{json, Value};

use super::flows::{list, summary, FakeFlows, FlowCall, FlowReply};
use super::pages::FakePages;
use super::steps::{click, frame, with_window};
use super::tab_groups::TabsShell;
use super::ui::{fake_connection, open_shell_options};

/// The runtime the shell is of.
pub const RUNTIME: &str = "4f1c2a6e-8b1d-4c3e-9a7f-2d5e6b7c8a90";

/// The Flows button.
pub fn flows_button() -> ElementId {
    ElementId::Name("full-view-flows".into())
}

/// The Flows view's id.
pub const FLOWS: &str = "flows";

/// Flow `id`'s card.
pub fn card(id: &str) -> ElementId {
    card_id(FLOWS, id)
}

/// A shell with the app's features, its flows' commands `fake`, its files in a scratch
/// Workspace folder, its pages `FakePages` on a recording host.
pub struct View {
    pub shell: TabsShell,
    pub fake: Rc<FakeFlows>,
    pub host: Rc<RefCell<RecordingHost>>,
    pub pages: FakePages,
    _home: Option<tempfile::TempDir>,
}

pub fn runtime() -> RuntimeId {
    RuntimeId::parse(RUNTIME).unwrap_or_else(|| panic!("a runtime id"))
}

/// The flow files of the Workspace folder `folder`.
pub fn files(folder: &Path) -> FlowFiles {
    FlowFiles::new(folder, &runtime())
}

impl View {
    /// Opens the shell; `connected`: it is given a snapshot and the connection. `before` runs
    /// on the Workspace folder first, as a run before this one left it.
    pub fn open(cx: &mut TestAppContext, connected: bool, before: impl FnOnce(&Path)) -> View {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
        before(home.path());
        let mut view = View::open_at(cx, connected, home.path());
        view._home = Some(home);
        view
    }

    /// Opens the shell on the Workspace folder `folder`.
    pub fn open_at(cx: &mut TestAppContext, connected: bool, folder: &Path) -> View {
        View::open_with(cx, connected, folder, None)
    }

    /// Opens the shell on `folder`, given the file dialogs `dialogs`.
    pub fn open_with(
        cx: &mut TestAppContext,
        connected: bool,
        folder: &Path,
        dialogs: Option<helmsmith_flows_desktop::FlowFileDialogs>,
    ) -> View {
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
            flow_dialogs: dialogs,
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

    pub fn window(&self) -> WindowHandle<Root> {
        self.shell.window
    }

    /// The shell is given a snapshot and the connection.
    pub fn connect(&self, cx: &mut TestAppContext) {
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
    pub fn pages_opened(&self) -> Vec<(TabId, HostTabKind)> {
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
    pub fn page(&self) -> (TabId, HostTabKind) {
        match self.pages_opened().last() {
            Some(page) => page.clone(),
            None => panic!("no flow page was opened"),
        }
    }

    /// What the app told page `id`, in order.
    pub fn told(&self, id: TabId) -> Vec<FlowPageEvent> {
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
    pub fn last_open(&self) -> (u64, Value) {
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
    pub fn say(&self, cx: &mut TestAppContext, news: PageNews) {
        let (_, kind) = self.page();
        cx.update(|cx| self.pages.say(&kind, news, cx));
        frame(cx, self.window());
    }

    pub fn ready(&self, cx: &mut TestAppContext) {
        self.say(cx, PageNews::Said(PageMessage::Ready));
    }

    /// The page says the person's flow is now `flow`, in `round`.
    pub fn edit(&self, cx: &mut TestAppContext, round: u64, flow: Value) {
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
    pub fn draft(&self, cx: &mut TestAppContext, id: &str) -> Option<Draft> {
        let flows = self
            .shell
            .shell
            .read_with(cx, |shell, _| shell.services().flows());
        flows.read_with(cx, |flows, _| {
            flows.kept().and_then(|kept| kept.drafts.get(id).cloned())
        })
    }

    pub fn name_of(&self, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        with_window(cx, self.window(), |window, _| {
            window
                .try_find(id)
                .and_then(|e| e.label().map(str::to_owned))
        })
    }

    pub fn texts_in(&self, cx: &mut TestAppContext, id: &'static str) -> Vec<String> {
        self.texts_of(cx, ElementId::Name(id.into()))
    }

    /// The texts drawn inside `id`.
    pub fn texts_of(&self, cx: &mut TestAppContext, id: ElementId) -> Vec<String> {
        with_window(cx, self.window(), |window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|text| text.path().contains(&id))
                .map(|text| text.text().to_owned())
                .collect()
        })
    }

    pub fn services(
        &self,
        cx: &TestAppContext,
    ) -> helmsmith_desktop_app::app::shell_state::ShellServices {
        self.shell
            .shell
            .read_with(cx, |shell, _| shell.services().clone())
    }

    /// The title of the flow the page shows, as the header's switcher names it; none on the
    /// cards.
    pub fn title(&self, cx: &mut TestAppContext) -> Option<String> {
        let id = switcher_id(FLOWS);
        with_window(cx, self.window(), |window, _| {
            let label = window.try_find(id)?.label()?.to_owned();
            label
                .strip_suffix(", choose another flow")
                .map(str::to_owned)
        })
    }

    /// The cards' cursor: 0 is the add card, then the flows by id.
    pub fn cursor(&self, cx: &TestAppContext) -> usize {
        let frame = self
            .shell
            .shell
            .read_with(cx, |shell, _| shell.full_view_frame(FLOWS))
            .unwrap_or_else(|| panic!("the Flows view has its frame"));
        frame.read_with(cx, |frame, _| frame.cursor())
    }

    /// Whether the view shows its page (else its cards).
    pub fn on_page(&self, cx: &TestAppContext) -> bool {
        let chrome = self.services(cx).chrome;
        chrome.read_with(cx, |chrome, _| {
            chrome.full_view() == Some(FLOWS)
                && chrome.full_view_at()
                    == helmsmith_desktop_app::app::shell_state::FullViewAt::Page
        })
    }

    /// Opens flow `id` by its card.
    pub fn open_card(&self, cx: &mut TestAppContext, id: &str) {
        click(cx, self.window(), card(id));
    }

    /// Shows flow `id` in the view, as another feature does.
    pub fn show(&self, cx: &mut TestAppContext, id: &str) {
        let services = self.services(cx);
        cx.update(|cx| open_flow(id, &services, cx));
        frame(cx, self.window());
    }

    /// The daemon tells of a change to the flows.
    pub fn flows_changed(&self, cx: &mut TestAppContext, seq: u64) {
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
    pub fn saves(&self) -> Vec<(String, SaveFlowRequest)> {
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
    pub fn last_ask(&self, id: TabId) -> Option<u64> {
        self.told(id)
            .into_iter()
            .rev()
            .find_map(|event| match event {
                FlowPageEvent::Ask { ask, .. } => Some(ask),
                _ => None,
            })
    }

    /// Page `kind` answers ask `ask` with `flow`.
    pub fn answer(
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
    pub fn say_on(&self, cx: &mut TestAppContext, kind: &HostTabKind, news: PageNews) {
        cx.update(|cx| self.pages.say(kind, news, cx));
        frame(cx, self.window());
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        with_window(cx, self.window(), |window, cx| window.press(key, cx));
        frame(cx, self.window());
    }

    pub fn view_open(&self, cx: &TestAppContext) -> bool {
        self.shell
            .shell
            .read_with(cx, |shell, cx| shell.full_view(cx))
            == Some("flows")
    }

    pub fn closed_page(&self, id: TabId) -> bool {
        self.host
            .borrow()
            .calls()
            .iter()
            .any(|call| *call == HostCall::Close(id))
    }

    pub fn reads_of(&self, id: &str) -> usize {
        let read = FlowCall::Read(id.into());
        self.fake
            .calls()
            .iter()
            .filter(|call| **call == read)
            .count()
    }
}

/// A version of flow `id` with the steps `steps`.
pub fn version(id: &str, steps: &[&str]) -> Value {
    let nodes: Vec<Value> = steps
        .iter()
        .map(|step| json!({ "id": step, "kind": "trigger", "config": { "kind": "manual" } }))
        .collect();
    json!({ "id": id, "nodes": nodes, "edges": [] })
}

pub const RS: &str = "review-and-ship";
pub const IR: &str = "implement-and-review";

/// Versions of review-and-ship.
#[allow(non_snake_case)]
pub fn A() -> Value {
    version(RS, &["start"])
}
#[allow(non_snake_case)]
pub fn B() -> Value {
    version(RS, &["start", "build"])
}
#[allow(non_snake_case)]
pub fn C() -> Value {
    version(RS, &["start", "review"])
}

/// A record of `flow`, on main at `revision`.
pub fn record(flow: Value, revision: &str) -> FlowRecord {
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

/// A view on the runtime's flows `listed`, each at `r1`, opened and shown on the first by id
/// through its card: its record `first` read, its page ready.
pub fn opened_on(cx: &mut TestAppContext, listed: &[&str], first: Value) -> View {
    let view = View::open(cx, true, |_| {});
    let summaries = listed.iter().map(|id| summary(id, "r1")).collect();
    view.fake.queue_list(FlowReply::List(list(summaries)));
    view.fake.queue(FlowReply::Record(record(first, "r1")));
    click(cx, view.window(), flows_button());
    let smallest = listed
        .iter()
        .min()
        .unwrap_or_else(|| panic!("a flow to open"));
    view.open_card(cx, smallest);
    view.ready(cx);
    view
}

/// review-and-ship opened at r1 holding A.
pub fn on_a(cx: &mut TestAppContext) -> View {
    opened_on(cx, &[RS], A())
}

/// Save pressed, and the page's answer `flow`: the save sent.
pub fn save_with(cx: &mut TestAppContext, view: &View, flow: Value) {
    click(cx, view.window(), FLOW_SAVE_ID);
    let (id, kind) = view.page();
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("Save asks the page"));
    view.answer(cx, &kind, view.last_open().0, ask, flow, false);
}

/// review-and-ship opened holding A, implement-and-review listed beside it.
pub fn on_two(cx: &mut TestAppContext) -> View {
    opened_on(cx, &[IR, RS], version(IR, &["start"]))
}
