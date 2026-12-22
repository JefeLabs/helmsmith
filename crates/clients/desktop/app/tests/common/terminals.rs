//! Terminal tabs as the shell's tests open them: a stand-in panel put where the center keeps
//! the terminal tabs, titled as the strip titles a terminal, saving itself as the app's
//! terminal panel does, and recording what made it and how often it was closed.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState};
use gpui_kit::{
    div, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, TestAppContext, Window,
};
use helmsmith_desktop_app::app::desktop_model::center_tabs::terminal_title;
use helmsmith_desktop_app::app::registry::{
    SavedTerminal, TabPane, TerminalTabs, TerminalTabsInfo,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use serde_json::json;

use super::tab_groups::TabsShell;

/// The name the stand-in saves itself under.
pub const STAND_IN_NAME: &str = "TerminalStandIn";

/// One terminal tab the stand-in made: its agent, its slot, the terminal it was given to
/// attach to (none for a new one), and the terminal it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    pub agent: AgentId,
    pub slot: u8,
    pub saved: Option<TerminalId>,
    pub terminal: TerminalId,
}

/// What the stand-in recorded.
#[derive(Default)]
pub struct Recorded {
    made: RefCell<Vec<Made>>,
    closed: Cell<usize>,
}

impl Recorded {
    /// Every tab made, in order.
    pub fn made(&self) -> Vec<Made> {
        self.made.borrow().clone()
    }

    /// How many tabs were closed.
    pub fn closed(&self) -> usize {
        self.closed.get()
    }
}

/// A terminal tab's panel that draws nothing.
pub struct StandIn {
    agent: AgentId,
    slot: u8,
    terminal: TerminalId,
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
        STAND_IN_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(STAND_IN_NAME);
        state.info = PanelInfo::panel(json!({
            "agent": self.agent.to_string(),
            "slot": self.slot,
            "terminal": self.terminal.to_string(),
        }));
        state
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

/// What a saved stand-in names: `{"agent", "slot", "terminal"}`.
pub fn stand_in_tab_in(info: &PanelInfo) -> Option<SavedTerminal> {
    let PanelInfo::Panel(info) = info else {
        return None;
    };
    let agent = info.get("agent")?.as_str()?.parse().ok()?;
    let slot = u8::try_from(info.get("slot")?.as_u64()?).ok()?;
    let terminal = info
        .get("terminal")
        .and_then(|terminal| terminal.as_str()?.parse().ok());
    Some((agent, slot, terminal))
}

/// Puts the stand-in where `slot` keeps the terminal tabs, titled by the names of `agents`;
/// what it records.
pub fn stand_in_terminals_at(slot: &TerminalTabs, agents: &[&Agent]) -> Rc<Recorded> {
    let recorded = Rc::new(Recorded::default());
    let names: HashMap<AgentId, String> = agents
        .iter()
        .map(|agent| (agent.id, agent.name.clone()))
        .collect();
    let record = recorded.clone();
    let info = TerminalTabsInfo {
        name: STAND_IN_NAME,
        tab_in: stand_in_tab_in,
    };
    *slot.borrow_mut() = Some((
        info,
        Box::new(move |agent, slot, saved, _, cx| {
            let terminal = saved.unwrap_or_else(TerminalId::new);
            record.made.borrow_mut().push(Made {
                agent,
                slot,
                saved,
                terminal,
            });
            let name = names.get(&agent).cloned().unwrap_or_default();
            let title = terminal_title(&name, slot).into();
            let panel = cx.new(|cx| StandIn {
                agent,
                slot,
                terminal,
                title,
                focus: cx.focus_handle(),
            });
            let closed = record.clone();
            TabPane::new(
                panel,
                Box::new(move |_| closed.closed.set(closed.closed.get() + 1)),
            )
        }),
    ));
    recorded
}

/// Puts the stand-in where `shell`'s center keeps the terminal tabs.
pub fn stand_in_terminals(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    agents: &[&Agent],
) -> Rc<Recorded> {
    let slot = cx.read(|cx| shell.shell.read(cx).center_panel().read(cx).terminal_tabs());
    stand_in_terminals_at(&slot, agents)
}
