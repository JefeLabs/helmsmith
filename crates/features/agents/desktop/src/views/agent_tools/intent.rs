//! The Intent panel: the intent the active agent works on, read-only. While the tool is
//! bright it draws what the [`AGENT_TOOLS_INTENT`] slot holds for that intent, under the
//! panel's frame. It reads the app's own intents list and asks the daemon nothing.

use gpui_kit::{
    Context, FocusHandle, IntoElement, ParentElement as _, Render, Subscription, Window,
};
use helmsmith_protocol::ids::IntentId;

use super::{active_agent_of, active_tool_light, panel, redraw_on, FrameIds};
use super::{AGENT_INTENT_BAR_ID, AGENT_INTENT_SENTENCE_ID, AGENT_INTENT_TITLE_ID};
use crate::agent_tools_vm::{AgentTool, ToolLight};
use crate::registry::{SlotContext, AGENT_TOOLS_INTENT};
use crate::shell::AGENT_INTENT_PANEL;
use crate::shell_state::ShellServices;

const IDS: FrameIds = FrameIds {
    title: AGENT_INTENT_TITLE_ID,
    bar: AGENT_INTENT_BAR_ID,
    sentence: AGENT_INTENT_SENTENCE_ID,
};
use crate::shell_state::agents::AgentsOf;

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

    /// The intent the panel draws: the active agent's, while the tool is bright (the app
    /// knows that intent).
    fn intent(&self, cx: &Context<Self>) -> Option<IntentId> {
        if active_tool_light(AgentTool::Intent, &self.services, cx) != ToolLight::Bright {
            return None;
        }
        active_agent_of(self.services.tabs.read(cx), self.services.agents().read(cx))?.intent_id
    }
}

agent_tool_panel!(IntentToolPanel, AgentTool::Intent, AGENT_INTENT_PANEL);

impl Render for IntentToolPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.intent(cx) {
            Some(intent) => {
                let context = SlotContext {
                    intent: Some(intent),
                    ..SlotContext::default()
                };
                self.services
                    .slots()
                    .render(AGENT_TOOLS_INTENT, &context, window, cx)
            }
            None => Vec::new(),
        };
        panel(
            AGENT_INTENT_PANEL,
            &self.focus,
            AgentTool::Intent,
            (&IDS, AgentTool::Intent.label().into()),
            None,
            &self.services,
            cx,
        )
        .children(body)
    }
}
