//! What the shell and the document's panel log as a document tab opens, reads, shows its
//! content and closes: never its path, which is the person's own. Headless
//! (`#[gpui_kit::test]`): an offline shell with a fake connection, the app's own document
//! panel, and a fake of the agent's reads whose refusal quotes the path.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log line, one record of
//! whether anyone wants it, shared by every thread, so a line another test's thread made
//! unwanted could be lost while this test listens.

mod common;

use std::sync::{Arc, Mutex};

use common::agent_tools::FakeAgentTools;
use common::documents::{document_ids, file};
use common::steps::{click, frame};
use common::tab_groups::TabsShell;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::TestAppContext;
use helmsmith_center_host::DocumentContent;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::views::document_panel::DOCUMENT_REFRESH_ID;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent_files::FileText;
use std::rc::Rc;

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

#[gpui_kit::test]
fn document_tabs_log_no_path(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _listening = tracing::subscriber::set_default(subscriber);

    let mercury = agent("Mercury");
    let path = "src/secret-folder/private-name.rs";
    let tools = Rc::new(FakeAgentTools::default());
    // Each read is refused, its message quoting the path, as a daemon's might.
    for code in ["invalid_path", "program_held"] {
        let refused = FakeAgentTools::api_error(409, code, &format!("no such file: {path}"));
        tools.answer_file(mercury.id, path, Err(refused));
    }
    let options = ShellOptions {
        connection_info: Some(fake_connection()),
        agent_tool_commands: Some(tools.clone()),
        ..Default::default()
    };
    let (window, opened) = open_shell_options(cx, options, (1200., 800.));
    let state = opened.read_with(cx, |shell, _| shell.state().clone());
    let shell = TabsShell {
        window,
        shell: opened,
        state,
    };
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![mercury.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(
        cx,
        Action::OpenDocument {
            agent: mercury.id,
            document: file(path),
        },
    );
    // The second read, its refusal worded for the page.
    click(cx, shell.window, DOCUMENT_REFRESH_ID);
    frame(cx, shell.window);
    let id = document_ids(cx, &shell)[0];
    let tab = CenterTab::Document {
        agent: mercury.id,
        id,
    };
    let tabs = shell
        .state
        .read_with(cx, |state, _| state.services().tabs.clone());
    tabs.update(cx, |tabs, _| {
        tabs.show_document(
            tab,
            DocumentContent::File {
                name: "private-name.rs".into(),
                text: FileText::Text {
                    text: "secret-folder private-name".into(),
                    truncated: false,
                },
            },
        );
    });
    shell.dispatch(cx, Action::CloseTab(tab));
    drop(_listening);

    let log = captured.text();
    assert!(!log.is_empty(), "the shell logged its effects");
    assert!(
        log.contains("cannot read a document"),
        "the panel logged its failed reads"
    );
    assert!(
        !log.contains("secret-folder"),
        "no folder of the path is logged"
    );
    assert!(!log.contains("private-name"), "no file name is logged");
}
