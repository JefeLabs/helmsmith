//! Document tabs in the center: opened by agent and document, one tab for each, titled by the
//! document's name; closed with their agent; never brought back after a restart; and their
//! panels' reads, which reach the page. Headless (`#[gpui_kit::test]`): an offline shell with
//! a fake connection, its document panels a stand-in or the app's own over a fake of the
//! agent's reads and a recording host, no daemon, no screen, no web page.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use common::agent_tools::{FakeAgentTools, ToolCall};
use common::documents::{diff, document_ids, file, keeps_document, stand_in_documents};
use common::steps::{click, frame, with_window};
use common::tab_groups::{open_tabs_shell, TabsShell};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Placement;
use gpui_kit::{AppContext as _, TestAppContext};
use helmsmith_center_host::{
    CenterTabHost, DocumentContent, HostCall, RecordingHost, TabEvent, TabKind as HostTabKind,
};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::engine::Engine;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::pages::{center_page, PageView, PAGES_UNAVAILABLE};
use helmsmith_desktop_app::app::shell::{CloseActiveTab, ShellOptions, TabHostFactory};
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::document_panel::DOCUMENT_REFRESH_ID;
use helmsmith_desktop_app::ShellOptions as AppShellOptions;
use helmsmith_protocol::agent::{Agent, AgentState};
use helmsmith_protocol::agent_files::{DocumentRef, FileText};
use helmsmith_protocol::event::{Event, EventKind};

/// How long the shell waits after a change before it writes the layout.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// A shell holding `agents`, none of their tabs open, its documents on the stand-in.
fn shell_of(cx: &mut TestAppContext, agents: &[&Agent]) -> TabsShell {
    let shell = open_tabs_shell(cx, agents, &[]);
    stand_in_documents(cx, &shell);
    shell
}

/// The action that opens `document` of `agent`.
fn opens(agent: &Agent, document: DocumentRef) -> Action {
    Action::OpenDocument {
        agent: agent.id,
        document,
    }
}

#[gpui_kit::test]
fn opening_a_document_adds_an_active_tab_titled_by_its_name(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let shell = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    assert_eq!(shell.text(cx), "[Mercury,login.rs*]");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn opening_an_open_document_activates_it(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let shell = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    assert_eq!(
        shell.text(cx),
        "[Mercury*,login.rs]",
        "the chat is active again"
    );
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    assert_eq!(shell.text(cx), "[Mercury,login.rs*]");
    assert_eq!(document_ids(cx, &shell).len(), 1);
}

#[gpui_kit::test]
fn a_file_and_its_diff_are_two_tabs(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let shell = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    shell.dispatch(cx, opens(&mercury, diff("alpha", "src/login.rs")));
    assert_eq!(shell.text(cx), "[login.rs,login.rs (diff)*]");
}

#[gpui_kit::test]
fn closing_an_agent_closes_its_documents(cx: &mut TestAppContext) {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let shell = shell_of(cx, &[&mercury, &venus]);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    shell.dispatch(cx, opens(&mercury, diff("alpha", "src/login.rs")));
    let ids = document_ids(cx, &shell);
    assert_eq!(ids.len(), 2);
    shell.dispatch(
        cx,
        Action::Event(Event {
            seq: 2,
            at: Utc::now(),
            kind: EventKind::AgentClosed {
                agent_id: mercury.id,
            },
        }),
    );
    assert_eq!(shell.text(cx), "[Venus*]");
    assert!(ids.iter().all(|id| !keeps_document(cx, &shell, *id)));
}

#[gpui_kit::test]
fn closing_a_document_tab_forgets_its_document(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let shell = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    let ids = document_ids(cx, &shell);
    let tab = CenterTab::Document {
        agent: mercury.id,
        id: ids[0],
    };
    shell.dispatch(cx, Action::CloseTab(tab));
    assert_eq!(shell.text(cx), "[Mercury*]");
    assert!(!keeps_document(cx, &shell, ids[0]));
}

/// Opens the shell over `home`, connected, holding `agents`, its documents on the stand-in.
fn open_over(cx: &mut TestAppContext, home: &Path, agents: &[&Agent]) -> TabsShell {
    let options = ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let opened = TabsShell {
        window,
        shell,
        state,
    };
    stand_in_documents(cx, &opened);
    opened.dispatch(
        cx,
        Action::Snapshot {
            agents: agents.iter().map(|agent| (*agent).clone()).collect(),
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    opened
}

/// Shuts `shell` down and closes its window.
fn close(cx: &mut TestAppContext, shell: TabsShell) {
    shell
        .shell
        .update(cx, |shell, cx| shell.shut_down(None, cx));
    let window = shell.window;
    drop(shell);
    let closed = cx.update_window(window.into(), |_, window, _| window.remove_window());
    if let Err(e) = closed {
        panic!("the shell's window: {e}");
    }
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_document_tab_does_not_come_back_after_a_restart(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mercury = agent("Mercury");
    let shell = open_over(cx, home.path(), &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, file("src/login.rs")));
    assert_eq!(shell.text(cx), "[Mercury,login.rs*]");
    cx.executor().advance_clock(LAYOUT_SAVE_DELAY * 2);
    cx.run_until_parked();
    close(cx, shell);

    let again = open_over(cx, home.path(), &[&mercury]);
    assert_eq!(again.text(cx), "[Mercury*]");
}

#[gpui_kit::test]
fn with_no_pages_a_document_says_so(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let shell = shell_of(cx, &[&mercury]);
    let kind = HostTabKind::Document {
        agent_id: mercury.id.to_string(),
        document: file("src/login.rs"),
    };
    let said = with_window(cx, shell.window, |window, cx| {
        match center_page(&kind, gpui_kit::black(), window, cx) {
            PageView::Unavailable(text) => Some(text.to_string()),
            PageView::Shown(_) => None,
        }
    });
    assert_eq!(said.as_deref(), Some(PAGES_UNAVAILABLE));
}

/// A shell holding Mercury, connected, whose document panels are the app's own: their reads
/// answered by `tools`, their pages on a recording host.
struct Reading {
    /// The engine the shell's host is on, as under the app's root.
    _engine: Option<Engine>,
    shell: TabsShell,
    mercury: Agent,
    /// Another agent, whose chat is a tab beside the documents.
    venus: Agent,
    tools: Rc<FakeAgentTools>,
    host: Rc<RefCell<RecordingHost>>,
    seq: Cell<u64>,
}

impl Reading {
    fn open(cx: &mut TestAppContext) -> Reading {
        Reading::open_on(cx, false)
    }

    /// The shell's host on an engine, as the app's root gives it: its tabs numbered by the
    /// engine on the host.
    fn open_on_engine(cx: &mut TestAppContext) -> Reading {
        Reading::open_on(cx, true)
    }

    fn open_on(cx: &mut TestAppContext, on_engine: bool) -> Reading {
        let (mercury, venus) = (agent("Mercury"), agent("Venus"));
        let tools = Rc::new(FakeAgentTools::default());
        let host = SharedHost::new(RecordingHost::default());
        let handle = host.handle();
        let (engine, tab_host): (Option<Engine>, TabHostFactory) = if on_engine {
            let engine = Engine::new(Box::new(host));
            let shells = engine.clone();
            let tab_host: TabHostFactory =
                Box::new(move |_| Box::new(shells.shell_host()) as Box<dyn CenterTabHost>);
            (Some(engine), tab_host)
        } else {
            let tab_host: TabHostFactory =
                Box::new(move |_| Box::new(host) as Box<dyn CenterTabHost>);
            (None, tab_host)
        };
        let options = AppShellOptions {
            connection_info: Some(fake_connection()),
            agent_tool_commands: Some(tools.clone()),
            tab_host: Some(tab_host),
            engine: engine.clone(),
            ..Default::default()
        };
        let (window, shell) = open_shell_options(cx, options, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let shell = TabsShell {
            window,
            shell,
            state,
        };
        shell.dispatch(
            cx,
            Action::Snapshot {
                agents: vec![mercury.clone(), venus.clone()],
                repos: Vec::new(),
                latest_seq: 1,
            },
        );
        shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
        Reading {
            _engine: engine,
            shell,
            mercury,
            venus,
            tools,
            host: handle,
            seq: Cell::new(2),
        }
    }

    /// Opens Mercury's `src/login.rs`.
    fn open_login(&self, cx: &mut TestAppContext) {
        self.shell
            .dispatch(cx, opens(&self.mercury, file("src/login.rs")));
    }

    /// The reads of `src/login.rs` made so far.
    fn login_reads(&self) -> usize {
        let read = ToolCall::File(self.mercury.id, "src/login.rs".into());
        self.tools
            .calls()
            .iter()
            .filter(|call| **call == read)
            .count()
    }

    /// The contents pushed to the pages so far, in order.
    fn pushed(&self) -> Vec<DocumentContent> {
        self.host
            .borrow()
            .calls()
            .iter()
            .filter_map(|call| match call {
                HostCall::PushEvent {
                    event: TabEvent::Document(content),
                    ..
                } => Some(content.clone()),
                _ => None,
            })
            .collect()
    }

    /// Mercury's state told by the daemon, the next event in sequence.
    fn set_state(&self, cx: &mut TestAppContext, state: AgentState) {
        let seq = self.seq.replace(self.seq.get() + 1);
        let kind = EventKind::AgentUpdated(Agent {
            state,
            ..self.mercury.clone()
        });
        self.shell.dispatch(
            cx,
            Action::Event(Event {
                seq,
                at: Utc::now(),
                kind,
            }),
        );
    }
}

/// `src/login.rs`'s content, holding `text`.
fn login_text(text: &str) -> DocumentContent {
    DocumentContent::File {
        name: "login.rs".into(),
        text: FileText::Text {
            text: text.into(),
            truncated: false,
        },
    }
}

fn text(text: &str) -> FileText {
    FileText::Text {
        text: text.into(),
        truncated: false,
    }
}

#[gpui_kit::test]
fn a_document_reads_its_file_and_shows_it(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    r.tools
        .answer_file(r.mercury.id, "src/login.rs", Ok(text("fn login() {}")));
    r.open_login(cx);
    assert_eq!(r.login_reads(), 1);
    assert_eq!(r.pushed().last(), Some(&login_text("fn login() {}")));
}

#[gpui_kit::test]
fn a_document_reads_again_when_its_agent_s_turn_ends(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    r.open_login(cx);
    assert_eq!(r.login_reads(), 1);
    r.set_state(cx, AgentState::Working);
    assert_eq!(r.login_reads(), 1, "a turn starting reads nothing");
    r.tools
        .answer_file(r.mercury.id, "src/login.rs", Ok(text("changed")));
    r.set_state(cx, AgentState::Idle);
    assert_eq!(r.login_reads(), 2);
    assert_eq!(r.pushed().last(), Some(&login_text("changed")));
}

#[gpui_kit::test]
fn refresh_reads_again(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    r.open_login(cx);
    r.tools
        .answer_file(r.mercury.id, "src/login.rs", Ok(text("again")));
    click(cx, r.shell.window, DOCUMENT_REFRESH_ID);
    frame(cx, r.shell.window);
    assert_eq!(r.login_reads(), 2);
    assert_eq!(r.pushed().last(), Some(&login_text("again")));
}

#[gpui_kit::test]
fn a_held_program_s_sentence_is_shown(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    let held = FakeAgentTools::api_error(409, "program_held", "Claude Code is held.");
    r.tools.answer_file(r.mercury.id, "src/login.rs", Err(held));
    r.open_login(cx);
    assert_eq!(
        r.pushed().last(),
        Some(&DocumentContent::Failed {
            message: "Claude Code is held.".into()
        })
    );
}

#[gpui_kit::test]
fn an_older_answer_is_dropped(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    r.tools.hold_documents();
    r.open_login(cx);
    click(cx, r.shell.window, DOCUMENT_REFRESH_ID);
    frame(cx, r.shell.window);
    assert_eq!(r.login_reads(), 2);
    // The first read answers last: only the second's answer reaches the page.
    r.tools
        .release_file(r.mercury.id, "src/login.rs", Ok(text("older")));
    frame(cx, r.shell.window);
    assert!(r.pushed().is_empty(), "the older answer is dropped");
    r.tools
        .release_file(r.mercury.id, "src/login.rs", Ok(text("newer")));
    frame(cx, r.shell.window);
    assert_eq!(r.pushed(), [login_text("newer")]);
}

#[gpui_kit::test]
fn a_page_that_took_the_pointer_makes_its_tab_active_and_cmd_w_closes_it(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    r.open_login(cx);
    r.shell.dispatch(cx, Action::OpenTab(r.venus.id));
    // Venus's chat in a group of its own, on the right, the active one.
    r.shell.split(cx, &r.venus, 0, Placement::Right);
    r.shell.dispatch(cx, Action::OpenTab(r.venus.id));
    assert_eq!(r.shell.text(cx), "H([login.rs*] | [Venus*])");
    let login = CenterTab::Document {
        agent: r.mercury.id,
        id: document_ids(cx, &r.shell)[0],
    };
    let active = |cx: &mut TestAppContext| {
        cx.read(|cx| r.shell.state.read(cx).services().tabs.read(cx).active_tab())
    };
    assert_eq!(active(cx), Some(CenterTab::Chat(r.venus.id)));

    // A press in the document's page, which only the page sees, as its host tells it.
    let host_id = cx.read(|cx| {
        r.shell
            .state
            .read(cx)
            .services()
            .tabs
            .read(cx)
            .tab_id(login)
    });
    let Some(host_id) = host_id else {
        panic!("the document's tab is open on the host");
    };
    r.host.borrow().page_activated(host_id);
    frame(cx, r.shell.window);
    assert_eq!(
        active(cx),
        Some(login),
        "the document's tab is the active one"
    );

    let closed = cx.update_window(r.shell.window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(CloseActiveTab), cx);
    });
    if let Err(e) = closed {
        panic!("the shell's window: {e}");
    }
    frame(cx, r.shell.window);
    assert_eq!(
        r.shell.text(cx),
        "[Venus*]",
        "⌘W closed the document, not Venus"
    );
}

#[gpui_kit::test]
fn a_page_of_the_active_tab_changes_nothing(cx: &mut TestAppContext) {
    let r = Reading::open(cx);
    r.open_login(cx);
    let login = CenterTab::Document {
        agent: r.mercury.id,
        id: document_ids(cx, &r.shell)[0],
    };
    let host_id = cx.read(|cx| {
        r.shell
            .state
            .read(cx)
            .services()
            .tabs
            .read(cx)
            .tab_id(login)
    });
    let Some(host_id) = host_id else {
        panic!("the document's tab is open on the host");
    };
    let reads = r.login_reads();
    r.host.borrow().page_activated(host_id);
    frame(cx, r.shell.window);
    assert_eq!(r.shell.text(cx), "[login.rs*]");
    assert_eq!(r.login_reads(), reads, "nothing is read again");
}

#[gpui_kit::test]
fn a_page_s_activation_on_the_app_s_engine_makes_its_tab_active(cx: &mut TestAppContext) {
    let r = Reading::open_on_engine(cx);
    r.open_login(cx);
    r.shell.dispatch(cx, Action::OpenTab(r.venus.id));
    r.shell.split(cx, &r.venus, 0, Placement::Right);
    r.shell.dispatch(cx, Action::OpenTab(r.venus.id));
    assert_eq!(r.shell.text(cx), "H([login.rs*] | [Venus*])");
    // The number the engine gave the document's page on the host, which the page says.
    let opened = r.host.borrow().calls().iter().find_map(|call| match call {
        HostCall::Open { spec, .. } if matches!(spec.kind, HostTabKind::Document { .. }) => {
            Some(spec.id)
        }
        _ => None,
    });
    let Some(engine_id) = opened else {
        panic!("the document's page was opened on the host");
    };

    r.host.borrow().page_activated(engine_id);
    frame(cx, r.shell.window);
    let login = CenterTab::Document {
        agent: r.mercury.id,
        id: document_ids(cx, &r.shell)[0],
    };
    let active = cx.read(|cx| r.shell.state.read(cx).services().tabs.read(cx).active_tab());
    assert_eq!(active, Some(login), "the document's tab is the active one");

    let closed = cx.update_window(r.shell.window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(CloseActiveTab), cx);
    });
    if let Err(e) = closed {
        panic!("the shell's window: {e}");
    }
    frame(cx, r.shell.window);
    assert_eq!(
        r.shell.text(cx),
        "[Venus*]",
        "⌘W closed the document, not Venus"
    );
}
