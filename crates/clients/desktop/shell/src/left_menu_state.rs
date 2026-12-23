//! The left menu's state, with no window: the person's choice (open or
//! icons only, whether they hid it, and which of its tabs shows: the agents
//! or the configurations), and a full view's own hiding of the menu,
//! which is never kept. Each of the person's acts says whether their choice
//! changed, so only a change is written for the Workspace.

use helmsmith_protocol::agent::AgentState;

use crate::view_models::LeftPaneMode;

/// The left menu's two tabs under the Workspace card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MenuTab {
    /// The agents list and New agent.
    #[default]
    Agents,
    /// The full views' buttons: the Workspace's configuration.
    Configs,
}

impl MenuTab {
    /// The kept spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            MenuTab::Agents => "agents",
            MenuTab::Configs => "configs",
        }
    }

    /// Reads [`MenuTab::as_str`]'s spelling; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "agents" => Some(MenuTab::Agents),
            "configs" => Some(MenuTab::Configs),
            _ => None,
        }
    }

    /// The tab's words.
    pub fn label(self) -> &'static str {
        match self {
            MenuTab::Agents => "Agents",
            MenuTab::Configs => "Configs",
        }
    }

    /// The other tab.
    pub fn other(self) -> Self {
        match self {
            MenuTab::Agents => MenuTab::Configs,
            MenuTab::Configs => MenuTab::Agents,
        }
    }
}

/// How many agents wait on the person: those done with their turn (waiting
/// for the next message) or waiting for input.
pub fn waiting_on_you(states: impl IntoIterator<Item = AgentState>) -> usize {
    states
        .into_iter()
        .filter(|state| matches!(state, AgentState::Done | AgentState::Waiting))
        .count()
}

/// The Agents tab's accessible name: its words, then how many agents wait
/// on the person when any do.
pub fn agents_tab_label(waiting: usize) -> String {
    match waiting {
        0 => MenuTab::Agents.label().to_owned(),
        n => format!("{}, {n} waiting on you", MenuTab::Agents.label()),
    }
}

/// Whether an act changed the person's choice, which is then written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Changed,
    Unchanged,
}

/// The left menu: open or icons only, hidden or shown, and hidden by a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftMenu {
    mode: LeftPaneMode,
    hidden: bool,
    hidden_by_view: bool,
    tab: MenuTab,
}

impl LeftMenu {
    /// The person's choice: `mode`, and hidden or not, on the Agents tab.
    pub fn new(mode: LeftPaneMode, hidden: bool) -> Self {
        Self {
            mode,
            hidden,
            hidden_by_view: false,
            tab: MenuTab::Agents,
        }
    }

    /// This menu on `tab`.
    pub fn with_tab(self, tab: MenuTab) -> Self {
        Self { tab, ..self }
    }

    /// Open or icons only, as the person chose.
    pub fn mode(&self) -> LeftPaneMode {
        self.mode
    }

    /// Whether the person hid the menu.
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Whether the menu is drawn hidden: the person's hiding or a view's.
    pub fn drawn_hidden(&self) -> bool {
        self.hidden || self.hidden_by_view
    }

    /// The tab that shows under the Workspace card.
    pub fn tab(&self) -> MenuTab {
        self.tab
    }

    /// The edge button: open, then icons only, then hidden; from hidden,
    /// open.
    pub fn cycle(&mut self) -> Kept {
        self.act(|menu, was_hidden| {
            if was_hidden {
                menu.hidden = false;
                menu.mode = LeftPaneMode::Expanded;
            } else if menu.mode == LeftPaneMode::Expanded {
                menu.mode = LeftPaneMode::Compact;
            } else {
                menu.hidden = true;
            }
        })
    }

    /// ⌘\: hidden, or shown as the mode it had.
    pub fn toggle_hidden(&mut self) -> Kept {
        self.act(|menu, was_hidden| menu.hidden = !was_hidden)
    }

    /// ⌘B and the tab strip's toggle: from hidden, shown as it was;
    /// otherwise the other mode.
    pub fn toggle_mode(&mut self) -> Kept {
        self.act(|menu, was_hidden| {
            if was_hidden {
                menu.hidden = false;
            } else {
                menu.mode = menu.mode.toggled();
            }
        })
    }

    /// The handle: shown, open.
    pub fn open(&mut self) -> Kept {
        self.act(|menu, _| {
            menu.hidden = false;
            menu.mode = LeftPaneMode::Expanded;
        })
    }

    /// Sets the mode, leaving hidden alone.
    pub fn set_mode(&mut self, mode: LeftPaneMode) -> Kept {
        let before = *self;
        self.mode = mode;
        self.kept(before)
    }

    /// A view opened that hides the menu (true), or one that does not or
    /// was left (false). Never the person's choice.
    pub fn view_hides(&mut self, hides: bool) {
        self.hidden_by_view = hides;
    }

    /// Shows `tab`.
    pub fn set_tab(&mut self, tab: MenuTab) -> Kept {
        if self.tab == tab {
            return Kept::Unchanged;
        }
        self.tab = tab;
        Kept::Changed
    }

    /// One of the person's acts on the menu as drawn: a view's hiding ends
    /// first, and counts as hidden for the act.
    fn act(&mut self, change: impl FnOnce(&mut Self, bool)) -> Kept {
        let before = *self;
        let was_hidden = self.drawn_hidden();
        self.hidden_by_view = false;
        change(self, was_hidden);
        self.kept(before)
    }

    fn kept(&self, before: Self) -> Kept {
        if (self.mode, self.hidden) == (before.mode, before.hidden) {
            Kept::Unchanged
        } else {
            Kept::Changed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> LeftMenu {
        LeftMenu::new(LeftPaneMode::Expanded, false)
    }

    fn drawn(menu: &LeftMenu) -> (LeftPaneMode, bool) {
        (menu.mode(), menu.drawn_hidden())
    }

    #[test]
    fn the_button_cycles_open_icons_hidden() {
        let mut menu = open();
        assert_eq!(menu.cycle(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, false));
        assert_eq!(menu.cycle(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, true));
        assert!(menu.hidden());
        assert_eq!(menu.cycle(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Expanded, false));
    }

    #[test]
    fn cmd_backslash_brings_back_the_mode_it_had() {
        let mut menu = LeftMenu::new(LeftPaneMode::Compact, false);
        assert_eq!(menu.toggle_hidden(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, true));
        assert_eq!(menu.toggle_hidden(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, false));
    }

    #[test]
    fn cmd_b_from_hidden_shows_it_as_it_was() {
        let mut menu = LeftMenu::new(LeftPaneMode::Compact, true);
        assert_eq!(menu.toggle_mode(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, false));
        assert_eq!(menu.toggle_mode(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Expanded, false));
    }

    #[test]
    fn the_handle_opens_it() {
        let mut menu = LeftMenu::new(LeftPaneMode::Compact, true);
        assert_eq!(menu.open(), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Expanded, false));
        assert_eq!(menu.open(), Kept::Unchanged);
    }

    #[test]
    fn a_view_s_hiding_is_never_kept() {
        let mut menu = open();
        menu.view_hides(true);
        assert!(menu.drawn_hidden());
        assert!(!menu.hidden(), "the person's choice is still shown");
        menu.view_hides(false);
        assert_eq!(drawn(&menu), (LeftPaneMode::Expanded, false));
    }

    #[test]
    fn an_act_while_a_view_hides_it_ends_that_first() {
        let mut menu = open();
        menu.view_hides(true);
        assert_eq!(menu.toggle_hidden(), Kept::Unchanged);
        assert_eq!(drawn(&menu), (LeftPaneMode::Expanded, false));

        let mut menu = LeftMenu::new(LeftPaneMode::Compact, false);
        menu.view_hides(true);
        assert_eq!(menu.toggle_mode(), Kept::Unchanged, "shown as it was");
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, false));

        let mut menu = LeftMenu::new(LeftPaneMode::Compact, false);
        menu.view_hides(true);
        assert_eq!(menu.cycle(), Kept::Changed, "from hidden, open");
        assert_eq!(drawn(&menu), (LeftPaneMode::Expanded, false));
    }

    #[test]
    fn setting_the_mode_leaves_hidden_alone() {
        let mut menu = LeftMenu::new(LeftPaneMode::Expanded, true);
        assert_eq!(menu.set_mode(LeftPaneMode::Compact), Kept::Changed);
        assert_eq!(drawn(&menu), (LeftPaneMode::Compact, true));
        assert_eq!(menu.set_mode(LeftPaneMode::Compact), Kept::Unchanged);
    }

    #[test]
    fn the_agents_tab_shows_first_and_a_change_is_kept() {
        let mut menu = open();
        assert_eq!(menu.tab(), MenuTab::Agents);
        assert_eq!(menu.set_tab(MenuTab::Configs), Kept::Changed);
        assert_eq!(menu.tab(), MenuTab::Configs);
        assert_eq!(menu.set_tab(MenuTab::Configs), Kept::Unchanged);
        assert_eq!(MenuTab::parse("configs"), Some(MenuTab::Configs));
        assert_eq!(
            MenuTab::parse(MenuTab::Agents.as_str()),
            Some(MenuTab::Agents)
        );
        assert_eq!(MenuTab::parse("views"), None);
        assert_eq!(open().with_tab(MenuTab::Configs).tab(), MenuTab::Configs);
    }

    #[test]
    fn agents_done_or_waiting_wait_on_you() {
        use helmsmith_protocol::agent::AgentState::*;
        assert_eq!(
            waiting_on_you([Idle, Working, Quiet, Dead, Stopped, Blocked]),
            0
        );
        assert_eq!(waiting_on_you([Done, Working, Waiting, Done]), 3);
        assert_eq!(agents_tab_label(0), "Agents");
        assert_eq!(agents_tab_label(2), "Agents, 2 waiting on you");
    }
}
