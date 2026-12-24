//! The left menu's state, with no window: the person's choice (open or
//! icons only, whether they hid it, and which list it shows: the agents or
//! the Workspace's configurations), and a full view's own hiding of the menu,
//! which is never kept. Each of the person's acts says whether their choice
//! changed, so only a change is written for the Workspace.

use helmsmith_desktop_model::banners::{state_kind, StateKind};
use helmsmith_protocol::agent::AgentState;

use crate::view_models::LeftPaneMode;

/// The left menu's two lists under the Workspace card, which its header's
/// Configs toggle swaps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MenuList {
    /// The agents list and New agent.
    #[default]
    Agents,
    /// The full views' buttons: the Workspace's configuration.
    Configs,
}

impl MenuList {
    /// The kept spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            MenuList::Agents => "agents",
            MenuList::Configs => "configs",
        }
    }

    /// Reads [`MenuList::as_str`]'s spelling; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "agents" => Some(MenuList::Agents),
            "configs" => Some(MenuList::Configs),
            _ => None,
        }
    }

    /// The list's title.
    pub fn label(self) -> &'static str {
        match self {
            MenuList::Agents => "Agents",
            MenuList::Configs => "Configs",
        }
    }

    /// The other list.
    pub fn other(self) -> Self {
        match self {
            MenuList::Agents => MenuList::Configs,
            MenuList::Configs => MenuList::Agents,
        }
    }
}

/// The order of the Configs list, by full view id: the registered views
/// are shown in this order, and any other after them as registered.
pub const CONFIGS_ORDER: [&str; 10] = [
    "repositories",
    "runtimes",
    "integrations",
    "skills",
    "flows",
    "routines",
    "alerts",
    "views",
    "boards",
    "settings",
];

/// `items` in [`CONFIGS_ORDER`] by `id`; those it does not name keep their
/// order after the others.
pub fn in_configs_order<T>(mut items: Vec<T>, id: impl Fn(&T) -> &str) -> Vec<T> {
    items.sort_by_key(|item| {
        let id = id(item);
        CONFIGS_ORDER
            .iter()
            .position(|known| *known == id)
            .unwrap_or(CONFIGS_ORDER.len())
    });
    items
}

/// How many agents wait on the person: those done with their turn, which
/// wait for the person's next message, as the agents pane's rows read them
/// ([`state_kind`]). The daemon's `Waiting` is queued at the gate, not this.
pub fn waiting_on_you(states: impl IntoIterator<Item = AgentState>) -> usize {
    states
        .into_iter()
        .filter(|state| state_kind(*state) == StateKind::Done)
        .count()
}

/// The Agents title's accessible name: its words, then how many agents wait
/// on the person when any do.
pub fn agents_title_label(waiting: usize) -> String {
    match waiting {
        0 => MenuList::Agents.label().to_owned(),
        n => format!("{}, {n} waiting on you", MenuList::Agents.label()),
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
    list: MenuList,
}

impl LeftMenu {
    /// The person's choice: `mode`, and hidden or not, showing the agents.
    pub fn new(mode: LeftPaneMode, hidden: bool) -> Self {
        Self {
            mode,
            hidden,
            hidden_by_view: false,
            list: MenuList::Agents,
        }
    }

    /// This menu showing `list`.
    pub fn with_list(self, list: MenuList) -> Self {
        Self { list, ..self }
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

    /// The list that shows under the Workspace card.
    pub fn list(&self) -> MenuList {
        self.list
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

    /// The Configs toggle: the other list.
    pub fn toggle_list(&mut self) -> Kept {
        self.list = self.list.other();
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
    fn the_agents_show_first_and_the_toggle_swaps_the_list() {
        let mut menu = open();
        assert_eq!(menu.list(), MenuList::Agents);
        assert_eq!(menu.toggle_list(), Kept::Changed);
        assert_eq!(menu.list(), MenuList::Configs);
        assert_eq!(menu.toggle_list(), Kept::Changed);
        assert_eq!(menu.list(), MenuList::Agents);
        assert_eq!(MenuList::parse("configs"), Some(MenuList::Configs));
        assert_eq!(
            MenuList::parse(MenuList::Agents.as_str()),
            Some(MenuList::Agents)
        );
        assert_eq!(MenuList::parse("views"), None);
        assert_eq!(
            open().with_list(MenuList::Configs).list(),
            MenuList::Configs
        );
    }

    #[test]
    fn only_agents_done_with_their_turn_wait_on_you() {
        use helmsmith_protocol::agent::AgentState::*;
        assert_eq!(
            waiting_on_you([Idle, Working, Quiet, Waiting, Dead, Stopped, Blocked]),
            0,
            "Waiting is queued at the gate, not waiting on the person"
        );
        assert_eq!(waiting_on_you([Done, Working, Waiting, Done]), 2);
        assert_eq!(agents_title_label(0), "Agents");
        assert_eq!(agents_title_label(2), "Agents, 2 waiting on you");
    }

    #[test]
    fn the_configs_list_follows_one_order() {
        assert_eq!(
            CONFIGS_ORDER,
            [
                "repositories",
                "runtimes",
                "integrations",
                "skills",
                "flows",
                "routines",
                "alerts",
                "views",
                "boards",
                "settings"
            ]
        );
        let registered = vec!["routines", "lists", "flows", "skills", "boards"];
        assert_eq!(
            in_configs_order(registered, |id| id),
            ["skills", "flows", "routines", "boards", "lists"]
        );
    }
}
