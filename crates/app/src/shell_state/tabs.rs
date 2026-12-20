//! The center's tabs, the tab active and the agent selected: [`TabsState`],
//! the shell's own.
//!
//! For now it holds a copy the agents' state keeps up to date after each
//! change: what the tabs are, which is active, which agent is selected, each
//! tab's id in the web engine, and the center's bounds. The agents' state
//! still decides them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::Context;
use helmsmith_center_host::{PixelRect, TabId};
use helmsmith_protocol::ids::AgentId;

use crate::app_state::AppStateKey;

use super::domains::AppStateHolder;

/// What the tabs are as the agents' state last left them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TabsCopy {
    pub(crate) selected: Option<AgentId>,
    pub(crate) tabs: Vec<AgentId>,
    pub(crate) active: Option<AgentId>,
    pub(crate) tab_ids: HashMap<AgentId, TabId>,
    pub(crate) center_rect: Option<PixelRect>,
}

/// The center's tabs, the tab active and the agent selected, the shell's
/// own: for now a copy of what the agents' state holds.
pub struct TabsState {
    copy: TabsCopy,
    app_state: Rc<RefCell<AppStateHolder>>,
}

impl TabsState {
    pub(crate) fn new(app_state: Rc<RefCell<AppStateHolder>>) -> Self {
        Self {
            copy: TabsCopy::default(),
            app_state,
        }
    }

    /// The agent selected in the list.
    pub fn selected(&self) -> Option<AgentId> {
        self.copy.selected
    }

    /// The agents whose tabs are open, in the order they opened.
    pub fn tabs(&self) -> &[AgentId] {
        &self.copy.tabs
    }

    /// The active agent: the shown tab of the group of tabs the person last
    /// used.
    pub fn active_agent(&self) -> Option<AgentId> {
        self.copy.active
    }

    /// `agent`'s tab's id in the web engine, while its tab is open.
    pub fn tab_id(&self, agent: AgentId) -> Option<TabId> {
        self.copy.tab_ids.get(&agent).copied()
    }

    /// The center's bounds, once drawn.
    pub fn center_rect(&self) -> Option<PixelRect> {
        self.copy.center_rect
    }

    /// How this runtime's tabs were arranged when last saved.
    pub fn tab_layout(&self) -> Option<serde_json::Value> {
        self.app_state.borrow().state.tab_layout.clone()
    }

    /// Keeps `layout` as this runtime's arrangement of tabs, and saves it
    /// when it changed.
    pub fn set_tab_layout(&mut self, layout: serde_json::Value) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state.tab_layout.as_ref() == Some(&layout) {
            return;
        }
        holder.state.tab_layout = Some(layout);
        holder.save(AppStateKey::TabLayout);
    }

    /// Takes `copy` as what the tabs now are; tells its watchers when that
    /// changed.
    pub(crate) fn take_copy(&mut self, copy: TabsCopy, cx: &mut Context<Self>) {
        if self.copy != copy {
            self.copy = copy;
            cx.notify();
        }
    }
}
