//! A shell's panes, each as its feature's own view: the shell gives a pane
//! by its id ([`Shell::pane`]) and names no feature's type, so each helper
//! here recovers its feature's view, and fails the test when the shell has
//! no such pane.

use gpui_kit::Entity;
use helmsmith_app::shell::{Shell, AGENTS_PANE};
use helmsmith_app::views::agents::AgentsPane;
use helmsmith_app::views::intents::IntentsPane;
use helmsmith_app::views::rail::RailEntry;

/// The view of `shell`'s pane `id`, as a `V`.
fn pane<V: 'static>(shell: &Shell, id: helmsmith_app::registry::PaneId, what: &str) -> Entity<V> {
    shell
        .pane(id)
        .unwrap_or_else(|| panic!("the shell has no {what} pane"))
        .downcast::<V>()
        .unwrap_or_else(|_| panic!("the {what} pane is not the {what} view"))
}

/// The left pane: the Workspace's agents.
pub fn agents_pane(shell: &Shell) -> Entity<AgentsPane> {
    pane(shell, AGENTS_PANE, "agents")
}

/// The Intents pane of the right dock.
pub fn intents_pane(shell: &Shell) -> Entity<IntentsPane> {
    pane(shell, RailEntry::Intents.pane(), "intents")
}
