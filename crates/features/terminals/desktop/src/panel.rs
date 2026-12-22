//! An agent's terminal tab as a dock panel: the terminal's view, what it saves
//! (`{"agent", "slot", "terminal"}` under the panel name `Terminal`), and the tab's title.

use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState};
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use helmsmith_desktop::registry::{SavedTerminal, TerminalTabsInfo};
use helmsmith_desktop::shell_state::ShellServices;
use helmsmith_desktop::view_models::tab_title;
use helmsmith_desktop_model::center_tabs::terminal_title;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::MAX_TERMINALS_PER_AGENT;
use serde_json::json;

use crate::view::{activate, TerminalView};

/// Element id of agent `agent`'s terminal `slot`'s panel.
pub fn terminal_panel_id(agent: AgentId, slot: u8) -> ElementId {
    ElementId::Name(format!("terminal-panel-{agent}-{slot}").into())
}

pub struct TerminalPanel {
    agent: AgentId,
    slot: u8,
    view: Entity<TerminalView>,
    services: ShellServices,
    _subscriptions: Vec<Subscription>,
}

impl TerminalPanel {
    /// The persisted panel name. Never change it once shipped.
    pub const NAME: &'static str = "Terminal";

    /// Agent `agent`'s terminal tab `slot`, attached to `saved` when it is given.
    pub fn new(
        agent: AgentId,
        slot: u8,
        saved: Option<TerminalId>,
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = {
            let services = services.clone();
            cx.new(|cx| TerminalView::new(agent, slot, saved, services, window, cx))
        };
        let subscriptions = vec![
            cx.observe(&view, |_, _, cx| cx.notify()),
            // The tab's title follows the agent's.
            cx.observe(&services.tabs, |_, _, cx| cx.notify()),
        ];
        Self {
            agent,
            slot,
            view,
            services,
            _subscriptions: subscriptions,
        }
    }

    pub fn view(&self) -> &Entity<TerminalView> {
        &self.view
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }
}

/// What a saved terminal panel names: `{"agent": "<uuid>", "slot": n, "terminal": "<uuid>"?}`,
/// its slot below the most terminals an agent has.
pub fn terminal_saved_in(info: &PanelInfo) -> Option<SavedTerminal> {
    let PanelInfo::Panel(info) = info else {
        return None;
    };
    let agent = info.get("agent")?.as_str()?.parse().ok()?;
    let slot = u8::try_from(info.get("slot")?.as_u64()?).ok()?;
    if usize::from(slot) >= MAX_TERMINALS_PER_AGENT {
        return None;
    }
    let terminal = info
        .get("terminal")
        .and_then(|terminal| terminal.as_str()?.parse().ok());
    Some((agent, slot, terminal))
}

/// As the app registers the terminal tab: its name and how a saved panel is read.
pub fn terminal_tabs_info() -> TerminalTabsInfo {
    TerminalTabsInfo {
        name: TerminalPanel::NAME,
        tab_in: terminal_saved_in,
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        Self::NAME
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new(Self::NAME);
        let terminal = self.view.read(cx).terminal().map(|id| id.to_string());
        state.info = PanelInfo::panel(json!({
            "agent": self.agent.to_string(),
            "slot": self.slot,
            "terminal": terminal,
        }));
        state
    }
}

impl Panel for TerminalPanel {
    /// `Terminal · Mercury`, while the agent is known.
    fn tab_name(&self, cx: &App) -> Option<SharedString> {
        let agent = self.services.tabs.read(cx).agent(self.agent, cx)?;
        Some(terminal_title(&tab_title(&agent), self.slot).into())
    }
}

impl EventEmitter<PanelEvent> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle(cx)
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let services = self.services.clone();
        let tab = self.view.read(cx).tab();
        div()
            .id(terminal_panel_id(self.agent, self.slot))
            .test_support()
            .size_full()
            // A press anywhere in the terminal makes its tab the active one, as a chat's does.
            .capture_any_mouse_down(move |_, _, cx| activate(&services, tab, cx))
            .child(self.view.clone())
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::dock::PanelInfo;
    use helmsmith_protocol::ids::{AgentId, TerminalId};
    use serde_json::json;

    use super::terminal_saved_in;

    #[test]
    fn a_saved_terminal_names_its_agent_slot_and_terminal() {
        let (agent, terminal) = (AgentId::new(), TerminalId::new());
        let info = |value| PanelInfo::panel(value);
        let saved = info(
            json!({ "agent": agent.to_string(), "slot": 1, "terminal": terminal.to_string() }),
        );
        assert_eq!(terminal_saved_in(&saved), Some((agent, 1, Some(terminal))));
        let none = info(json!({ "agent": agent.to_string(), "slot": 0, "terminal": null }));
        assert_eq!(terminal_saved_in(&none), Some((agent, 0, None)));
        for refused in [
            json!({ "agent": agent.to_string(), "slot": 4 }),
            json!({ "agent": agent.to_string(), "slot": 300 }),
            json!({ "agent": "Mercury", "slot": 0 }),
            json!({ "slot": 0 }),
        ] {
            assert_eq!(terminal_saved_in(&info(refused)), None);
        }
        assert_eq!(terminal_saved_in(&PanelInfo::tabs(0)), None);
    }
}
