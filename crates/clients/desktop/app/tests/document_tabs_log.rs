//! What the shell logs as a document tab opens, shows its content and closes: never its path,
//! which is the person's own. Headless (`#[gpui_kit::test]`): an offline shell with a fake
//! connection, its document panels a stand-in.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log line, one record of
//! whether anyone wants it, shared by every thread, so a line another test's thread made
//! unwanted could be lost while this test listens.

mod common;

use std::sync::{Arc, Mutex};

use common::documents::{document_ids, file, stand_in_documents};
use common::tab_groups::open_tabs_shell;
use common::ui::agent;
use gpui_kit::TestAppContext;
use helmsmith_center_host::DocumentContent;
use helmsmith_desktop_app::app::model::{Action, CenterTab};
use helmsmith_protocol::agent_files::FileText;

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
    let shell = open_tabs_shell(cx, &[&mercury], &[&mercury]);
    stand_in_documents(cx, &shell);
    let path = "src/secret-folder/private-name.rs";
    shell.dispatch(
        cx,
        Action::OpenDocument {
            agent: mercury.id,
            document: file(path),
        },
    );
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
        !log.contains("secret-folder"),
        "no folder of the path is logged"
    );
    assert!(!log.contains("private-name"), "no file name is logged");
}
