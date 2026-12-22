//! Document tabs in the center: opened by agent and document, one tab for each, titled by the
//! document's name; closed with their agent; never brought back after a restart. Headless
//! (`#[gpui_kit::test]`): an offline shell with a fake connection, its document panels a
//! stand-in, no daemon, no screen, no web page.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::Path;
use std::time::Duration;

use chrono::Utc;
use common::documents::{diff, document_ids, file, keeps_document, stand_in_documents};
use common::steps::{frame, with_window};
use common::tab_groups::{open_tabs_shell, TabsShell};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::{AppContext as _, TestAppContext};
use helmsmith_center_host::TabKind as HostTabKind;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::pages::{center_page, PageView, PAGES_UNAVAILABLE};
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::agent_files::DocumentRef;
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
        match center_page(&kind, window, cx) {
            PageView::Unavailable(text) => Some(text.to_string()),
            PageView::Shown(_) => None,
        }
    });
    assert_eq!(said.as_deref(), Some(PAGES_UNAVAILABLE));
}
