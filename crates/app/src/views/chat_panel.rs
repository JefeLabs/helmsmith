//! One open chat tab as a dock panel: the agent's chat with the agent bar above it, its own
//! focus, and what it saves (`{"agent": "<uuid>"}` under the panel name `Chat`). It never
//! zooms.

use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState};
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use serde_json::json;
use smithagents_core::ids::AgentId;

use crate::shell_state::ShellServices;
use crate::view_models::tab_title;
use crate::views::agent_bar::AgentBar;
use crate::views::chat::ChatView;

/// Element id of `agent`'s chat panel.
pub fn chat_panel_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("chat-panel-{agent}").into())
}

/// Element id of the area under the agent bar that holds `agent`'s chat.
pub fn chat_content_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("chat-content-{agent}").into())
}

/// The agent a saved panel names: `Some` only for a panel saved under `Chat` whose state is
/// `{"agent": "<uuid>"}`.
pub fn saved_agent(state: &PanelState) -> Option<AgentId> {
    if state.panel_name != ChatPanel::NAME {
        return None;
    }
    let PanelInfo::Panel(info) = &state.info else {
        return None;
    };
    info.get("agent")?.as_str()?.parse().ok()
}

pub struct ChatPanel {
    agent: AgentId,
    chat: Entity<ChatView>,
    /// The shell's one agent bar; the panel draws it for its own agent.
    bar: Entity<AgentBar>,
    focus: FocusHandle,
    services: ShellServices,
    _subscriptions: Vec<Subscription>,
}

impl ChatPanel {
    /// The persisted panel name. Never change it once shipped.
    pub const NAME: &'static str = "Chat";

    /// The panel of `agent`'s chat. Its chat starts with the draft the agent's last tab left.
    pub fn new(
        agent: AgentId,
        services: ShellServices,
        bar: Entity<AgentBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chat = {
            let services = services.clone();
            cx.new(|cx| ChatView::new(agent, services, window, cx))
        };
        let subscriptions = vec![
            cx.observe(&bar, |_, _, cx| cx.notify()),
            cx.observe(&services.agents, |_, _, cx| cx.notify()),
        ];
        Self {
            agent,
            chat,
            bar,
            focus: cx.focus_handle(),
            services,
            _subscriptions: subscriptions,
        }
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn chat(&self) -> &Entity<ChatView> {
        &self.chat
    }

    /// What the chat's box holds.
    pub fn composer_text(&self, cx: &App) -> String {
        self.chat.read(cx).composer().read(cx).value().to_string()
    }
}

impl BasePanel for ChatPanel {
    fn panel_name(&self) -> &'static str {
        Self::NAME
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(Self::NAME);
        state.info = PanelInfo::panel(json!({ "agent": self.agent.to_string() }));
        state
    }
}

impl Panel for ChatPanel {
    /// The agent's tab title, while the agents domain holds the agent.
    fn tab_name(&self, cx: &App) -> Option<SharedString> {
        let agents = self.services.agents.read(cx);
        agents
            .agent(self.agent)
            .map(|agent| tab_title(agent).into())
    }
}

impl EventEmitter<PanelEvent> for ChatPanel {}

impl Focusable for ChatPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ChatPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let agent = self.agent;
        let bar = self
            .bar
            .update(cx, |bar, cx| bar.element_for(agent, window, cx));
        v_flex()
            .id(chat_panel_id(agent))
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .children(bar)
            .child(
                div()
                    .id(chat_content_id(agent))
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.chat.clone()),
            )
    }
}
