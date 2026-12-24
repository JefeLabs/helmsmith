//! What the Flows view logs as a flow is opened from its card, edited, refused on Save, left,
//! looked for in the switcher, stepped from with ⌘] and replaced by another: never the flow's
//! id, its description, a step, a page's message, the search's text or the daemon's sentence. Headless (`#[gpui_kit::test]`), with the flows' commands and the pages
//! faked.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log line, one record of
//! whether anyone wants it, shared by every thread, so a line another test's thread made
//! unwanted could be lost while this test listens.

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use common::flows::{list, summary, FakeFlows, FlowReply};
use common::pages::FakePages;
use common::steps::{click, frame, with_window};
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, TestAppContext};
use helmsmith_center_host::{
    HostCall, PageMessage, PageNews, RecordingHost, TabEvent, TabKind as HostTabKind,
};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::TabHostFactory;
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{card_id, switcher_id};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_flows_desktop::views::flow_panel::{open_flow, FLOW_SAVE_ID};
use helmsmith_protocol::flow::{FlowPlace, FlowRecord};
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage};
use serde_json::{json, Value};

/// Collects formatted `tracing` output.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
    }
}

const PRIVATE: &str = "private-flow-name";
const DESCRIPTION: &str = "quarterly payroll reconciliation";
const STEP: &str = "confidential-step";
const SENTENCE: &str = "The step confidential-step names no program.";

fn private_flow(steps: &[&str]) -> Value {
    let nodes: Vec<Value> = steps
        .iter()
        .map(|step| json!({ "id": step, "kind": "trigger", "config": { "kind": "manual" } }))
        .collect();
    json!({ "id": PRIVATE, "description": DESCRIPTION, "nodes": nodes, "edges": [] })
}

fn record(flow: Value) -> FlowRecord {
    FlowRecord {
        flow,
        place: FlowPlace::Main,
        branch: None,
        revision: "r1".into(),
        problem: None,
        not_run: Vec::new(),
        read_only: false,
    }
}

/// A connected shell: its flows' commands, its pages, its pages' host, its window and the shell.
type Connected = (
    Rc<FakeFlows>,
    FakePages,
    Rc<RefCell<RecordingHost>>,
    gpui_kit::WindowHandle<gpui_kit::base::Root>,
    gpui_kit::Entity<helmsmith_desktop_app::app::shell::Shell>,
);

/// A connected shell with the flows' commands and the pages faked, on a recording host.
fn connected_shell(cx: &mut TestAppContext) -> Connected {
    let fake = Rc::new(FakeFlows::default());
    let pages = FakePages::installed(cx);
    let shared = SharedHost::new(RecordingHost::default());
    let host: Rc<RefCell<RecordingHost>> = shared.handle();
    let tab_host: TabHostFactory =
        Box::new(move |_| Box::new(shared) as Box<dyn helmsmith_center_host::CenterTabHost>);
    let options = ShellOptions {
        connection_info: Some(fake_connection()),
        flow_commands: Some(fake.clone()),
        tab_host: Some(tab_host),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Snapshot {
                agents: Vec::new(),
                repos: Vec::new(),
                latest_seq: 1,
            },
            cx,
        );
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
    });
    frame(cx, window);

    (fake, pages, host, window, shell)
}

#[gpui_kit::test]
fn the_flows_view_logs_none_of_a_flow(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _listening = tracing::subscriber::set_default(subscriber);

    let (fake, pages, host, window, shell) = connected_shell(cx);

    let page = || -> HostTabKind {
        host.borrow()
            .calls()
            .iter()
            .rev()
            .find_map(|call| match call {
                HostCall::Open { spec, .. } => Some(spec.kind.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a page"))
    };
    let last_ask = || {
        host.borrow()
            .calls()
            .iter()
            .rev()
            .find_map(|call| match call {
                HostCall::PushEvent {
                    event: TabEvent::Flow(FlowPageEvent::Ask { ask, .. }),
                    ..
                } => Some(*ask),
                _ => None,
            })
    };
    let say = |cx: &mut TestAppContext, message: PageMessage| {
        let kind = page();
        cx.update(|cx| pages.say(&kind, PageNews::Said(message), cx));
        frame(cx, window);
    };

    // Opening.
    fake.queue_list(FlowReply::List(list(vec![
        summary(PRIVATE, "r1"),
        summary("zz-other", "r1"),
    ])));
    fake.queue(FlowReply::Record(record(private_flow(&["start"]))));
    click(cx, window, ElementId::Name("full-view-flows".into()));
    click(cx, window, card_id("flows", PRIVATE));
    say(cx, PageMessage::Ready);
    // Editing.
    say(
        cx,
        PageMessage::Flow(FlowPageMessage::Flow {
            round: 1,
            flow: private_flow(&["start", STEP]),
            ask: None,
            unapplied: false,
        }),
    );
    say(
        cx,
        PageMessage::Flow(FlowPageMessage::Typing {
            round: 1,
            text: Some(DESCRIPTION.into()),
        }),
    );
    // A refused save.
    fake.queue(FlowReply::refused(422, "invalid_flow", SENTENCE));
    click(cx, window, FLOW_SAVE_ID);
    let ask = last_ask().unwrap_or_else(|| panic!("asked"));
    say(
        cx,
        PageMessage::Flow(FlowPageMessage::Flow {
            round: 1,
            flow: private_flow(&["start", STEP]),
            ask: Some(ask),
            unapplied: false,
        }),
    );
    // Leaving, and coming back.
    fake.queue_list(FlowReply::List(list(vec![summary(PRIVATE, "r1")])));
    click(cx, window, ElementId::Name("full-view-flows".into()));
    click(cx, window, ElementId::Name("full-view-flows".into()));
    click(cx, window, card_id("flows", PRIVATE));
    // The switcher, searched for the flow, and a step to the next.
    click(cx, window, switcher_id("flows"));
    with_window(cx, window, |window, cx| {
        window.input("private-flow", cx);
        window.press("escape", cx);
        window.press("cmd-]", cx);
    });
    frame(cx, window);
    // Another flow.
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    cx.update(|cx| open_flow("zz-other", &services, cx));
    frame(cx, window);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    frame(cx, window);

    let text = captured.text();
    assert!(!text.is_empty(), "the view logged something");
    for word in ["private-flow", DESCRIPTION, STEP, SENTENCE, "zz-other"] {
        assert!(!text.contains(word), "the log holds {word:?}:\n{text}");
    }
}
