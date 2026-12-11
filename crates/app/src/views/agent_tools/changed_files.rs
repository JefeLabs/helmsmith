//! The Changed files panel: what the active agent's branch changes.

use gpui_kit::{Context, FocusHandle, IntoElement, Render, Subscription, Window};

use super::{panel, redraw_on, refresh_button, FrameIds};
use super::{
    CHANGED_FILES_BAR_ID, CHANGED_FILES_REFRESH_ID, CHANGED_FILES_SENTENCE_ID,
    CHANGED_FILES_TITLE_ID,
};
use crate::agent_tools_vm::AgentTool;
use crate::shell::CHANGED_FILES_PANEL;
use crate::shell_state::ShellServices;

const IDS: FrameIds = FrameIds {
    title: CHANGED_FILES_TITLE_ID,
    bar: CHANGED_FILES_BAR_ID,
    sentence: CHANGED_FILES_SENTENCE_ID,
};

/// The Changed files panel in the right dock.
pub struct ChangedFilesPanel {
    services: ShellServices,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl ChangedFilesPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = redraw_on(&services, cx);
        Self {
            services,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }
}

agent_tool_panel!(
    ChangedFilesPanel,
    AgentTool::ChangedFiles,
    CHANGED_FILES_PANEL
);

impl Render for ChangedFilesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        panel(
            CHANGED_FILES_PANEL,
            &self.focus,
            AgentTool::ChangedFiles,
            (&IDS, AgentTool::ChangedFiles.label().into()),
            Some(refresh_button(CHANGED_FILES_REFRESH_ID)),
            &self.services,
            cx,
        )
    }
}
