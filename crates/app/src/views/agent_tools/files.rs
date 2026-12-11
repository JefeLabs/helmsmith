//! The Files panel: the active agent's folder.

use gpui_kit::{Context, FocusHandle, IntoElement, Render, Subscription, Window};

use super::{panel, redraw_on, refresh_button, FrameIds};
use super::{FILES_BAR_ID, FILES_REFRESH_ID, FILES_SENTENCE_ID, FILES_TITLE_ID};
use crate::agent_tools_vm::AgentTool;
use crate::shell::FILES_PANEL;
use crate::shell_state::ShellServices;

const IDS: FrameIds = FrameIds {
    title: FILES_TITLE_ID,
    bar: FILES_BAR_ID,
    sentence: FILES_SENTENCE_ID,
};

/// The Files panel in the right dock.
pub struct FilesPanel {
    services: ShellServices,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl FilesPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = redraw_on(&services, cx);
        Self {
            services,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }
}

agent_tool_panel!(FilesPanel, AgentTool::Files, FILES_PANEL);

impl Render for FilesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        panel(
            FILES_PANEL,
            &self.focus,
            AgentTool::Files,
            (&IDS, AgentTool::Files.label().into()),
            Some(refresh_button(FILES_REFRESH_ID)),
            &self.services,
            cx,
        )
    }
}
