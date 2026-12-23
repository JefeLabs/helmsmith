//! Document tabs as the shell's tests open them: a stand-in panel put where the center keeps
//! the maker of document tabs, titled as the strip titles a document, and the documents the
//! tests open.

use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent};
use gpui_kit::{
    div, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, TestAppContext, Window,
};
use helmsmith_desktop_app::app::desktop_model::center_tabs::document_title;
use helmsmith_desktop_app::app::model::{CenterTab, DocumentId};
use helmsmith_desktop_app::app::registry::TabPane;
use helmsmith_protocol::agent_files::DocumentRef;

use super::tab_groups::TabsShell;

/// The file at `path`.
pub fn file(path: &str) -> DocumentRef {
    DocumentRef::File { path: path.into() }
}

/// The diff of `path` in working copy `copy`.
pub fn diff(copy: &str, path: &str) -> DocumentRef {
    DocumentRef::Diff {
        copy: copy.into(),
        path: path.into(),
        from: None,
    }
}

/// A document tab's panel that draws nothing, titled as the strip titles its document.
pub struct StandIn {
    title: SharedString,
    focus: FocusHandle,
}

impl Render for StandIn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl BasePanel for StandIn {
    fn panel_name(&self) -> &'static str {
        "DocumentStandIn"
    }
}

impl Panel for StandIn {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.title.clone())
    }
}

impl EventEmitter<PanelEvent> for StandIn {}

impl Focusable for StandIn {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Puts the stand-in where `shell`'s center keeps the maker of document tabs.
pub fn stand_in_documents(cx: &mut TestAppContext, shell: &TabsShell) {
    let slot = cx.read(|cx| shell.shell.read(cx).center_panel().read(cx).document_tabs());
    *slot.borrow_mut() = Some(Box::new(|_, _, document, _, cx| {
        let title = document_title(&document).into();
        let panel = cx.new(|cx| StandIn {
            title,
            focus: cx.focus_handle(),
        });
        TabPane::new(panel, Box::new(|_| {}))
    }));
}

/// The numbers of `shell`'s open document tabs, in order.
pub fn document_ids(cx: &TestAppContext, shell: &TabsShell) -> Vec<DocumentId> {
    cx.read(|cx| {
        let state = shell.state.read(cx);
        let services = state.services();
        services
            .tabs
            .read(cx)
            .tabs()
            .iter()
            .filter_map(|tab| match tab {
                CenterTab::Document { id, .. } => Some(*id),
                CenterTab::Chat(_) | CenterTab::Terminal { .. } => None,
            })
            .collect()
    })
}

/// Whether `shell`'s tabs still keep the document of tab `id`.
pub fn keeps_document(cx: &TestAppContext, shell: &TabsShell, id: DocumentId) -> bool {
    cx.read(|cx| {
        let state = shell.state.read(cx);
        state.services().tabs.read(cx).document(id).is_some()
    })
}
