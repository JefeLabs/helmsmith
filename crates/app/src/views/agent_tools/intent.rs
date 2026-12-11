//! The Intent panel: the intent the active agent works on, read-only.

use gpui_kit::{Context, FocusHandle, IntoElement, Render, Subscription, Window};

use super::{panel, redraw_on, FrameIds};
use super::{AGENT_INTENT_BAR_ID, AGENT_INTENT_SENTENCE_ID, AGENT_INTENT_TITLE_ID};
use crate::agent_tools_vm::AgentTool;
use crate::shell::AGENT_INTENT_PANEL;
use crate::shell_state::ShellServices;

const IDS: FrameIds = FrameIds {
    title: AGENT_INTENT_TITLE_ID,
    bar: AGENT_INTENT_BAR_ID,
    sentence: AGENT_INTENT_SENTENCE_ID,
};

/// The Intent panel in the right dock. It has no refresh: the intent is the app's own.
pub struct IntentToolPanel {
    services: ShellServices,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl IntentToolPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = redraw_on(&services, cx);
        Self {
            services,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }
}

agent_tool_panel!(IntentToolPanel, AgentTool::Intent, AGENT_INTENT_PANEL);

impl Render for IntentToolPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        panel(
            AGENT_INTENT_PANEL,
            &self.focus,
            AgentTool::Intent,
            (&IDS, AgentTool::Intent.label().into()),
            None,
            &self.services,
            cx,
        )
    }
}
