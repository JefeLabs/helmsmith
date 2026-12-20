//! One open chat tab as a dock panel: the agent's chat with the agent bar above it, its own
//! focus, and what it saves (`{"agent": "<uuid>"}` under the panel name `Chat`). It never
//! zooms. While its agent is the active one, the chat's bounds are the web engine's
//! rectangle; a press in it makes its agent the active one.

use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState};
use gpui_kit::component::{v_flex, ElementExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::ids::AgentId;
use serde_json::json;

use crate::model::Action;
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::{report_center_bounds, ShellDispatcher, ShellServices};
use crate::view_models::tab_title;
use crate::views::agent_bar::AgentBar;
use crate::views::center::center_bounds_rect;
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
    chat_agent_in(&state.info)
}

/// The agent a chat's saved `info` names, `{"agent": "<uuid>"}`, whatever name the panel was
/// saved under: for a caller that has told a chat by its name already.
pub fn chat_agent_in(info: &PanelInfo) -> Option<AgentId> {
    let PanelInfo::Panel(info) = info else {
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
    told: Told,
    _subscriptions: Vec<Subscription>,
}

/// How many times a chat panel's own observers were told of the agents and
/// of the tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Told {
    pub agents: u32,
    pub tabs: u32,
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
            // The tab's title and the agent shown follow the agents.
            cx.observe(&services.agents(), |this, _, cx| {
                this.told.agents += 1;
                cx.notify();
            }),
            // Only the active agent's chat reports the center's bounds.
            cx.observe(&services.tabs, |this, _, cx| {
                this.told.tabs += 1;
                cx.notify();
            }),
        ];
        Self {
            agent,
            chat,
            bar,
            focus: cx.focus_handle(),
            services,
            told: Told::default(),
            _subscriptions: subscriptions,
        }
    }

    /// How many times the panel was told of the agents and of the tabs: its
    /// own observers' count, whatever else draws it again.
    pub fn told(&self) -> Told {
        self.told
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
        let agents = self.services.agents().read(cx);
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
        // Only the active agent's chat gives the web engine its rectangle.
        let tabs = &self.services.tabs;
        let report = (tabs.read(cx).active_agent() == Some(agent)).then(|| tabs.downgrade());
        let services = self.services.clone();
        v_flex()
            .id(chat_panel_id(agent))
            .test_support()
            .track_focus(&self.focus)
            // A press anywhere in the chat, its transcript or its box, makes its agent the
            // active one, so its group is the one last used. A focus change alone does not:
            // the toolkit moves the keyboard to another tab by itself when one closes.
            .capture_any_mouse_down(move |_, _, cx| {
                if services.tabs.read(cx).active_agent() != Some(agent) {
                    ShellDispatcher::dispatch(&services, Action::OpenTab(agent), cx);
                }
            })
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
                    .when_some(report, |this, tabs| {
                        this.on_prepaint(move |bounds, window, cx| {
                            let rect = center_bounds_rect(bounds, window);
                            report_center_bounds(&tabs, rect, cx);
                        })
                    })
                    .child(self.chat.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::dock::{PanelInfo, PanelState};
    use gpui_kit::Axis;
    use helmsmith_protocol::ids::AgentId;
    use serde_json::json;

    use super::{saved_agent, ChatPanel};

    fn saved(name: &str, info: PanelInfo) -> PanelState {
        let mut state = PanelState::new(name);
        state.info = info;
        state
    }

    /// A state saved under the chat's own name.
    fn chat(info: PanelInfo) -> PanelState {
        saved(ChatPanel::NAME, info)
    }

    #[test]
    fn saved_agent_reads_only_a_chat_that_names_its_agent_by_uuid() {
        let agent = AgentId::new();
        let uuid = agent.to_string();
        let named = chat(PanelInfo::panel(json!({ "agent": uuid })));
        assert_eq!(saved_agent(&named), Some(agent));

        let split = PanelInfo::stack(Vec::new(), Axis::Horizontal);
        let refused = [
            (
                "another panel's name",
                saved("Terminal", PanelInfo::panel(json!({ "agent": uuid }))),
            ),
            ("a group's state", chat(PanelInfo::tabs(0))),
            ("a split's state", chat(split)),
            ("no agent", chat(PanelInfo::panel(json!({ "other": uuid })))),
            (
                "an agent that is not a string",
                chat(PanelInfo::panel(json!({ "agent": 7 }))),
            ),
            (
                "an agent that is not a uuid",
                chat(PanelInfo::panel(json!({ "agent": "Mercury" }))),
            ),
        ];
        for (what, state) in refused {
            assert_eq!(saved_agent(&state), None, "{what}");
        }
    }
}
