//! A shell's panes, each as its feature's own view: the shell gives a pane
//! by its id ([`Shell::pane`]) and names no feature's type, so each helper
//! here recovers its feature's view, and fails the test when the shell has
//! no such pane.

use gpui_kit::Entity;
use helmsmith_app::registry::WatchId;
use helmsmith_app::shell::{Shell, AGENTS_PANE, ALERTS_WATCH, OPERATIONS_WATCH};
use helmsmith_app::views::agents::AgentsPane;
use helmsmith_app::views::alerts_watch::AlertsWatch;
use helmsmith_app::views::intents::IntentsPane;
use helmsmith_app::views::operations_watch::OperationsWatch;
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

/// The entity of `shell`'s watch `id`, as a `W`.
fn watch<W: 'static>(shell: &Shell, id: WatchId, what: &str) -> Entity<W> {
    shell
        .watch(id)
        .unwrap_or_else(|| panic!("the shell has no {what} watch"))
        .downcast::<W>()
        .unwrap_or_else(|_| panic!("the {what} watch is not the {what} watch's type"))
}

/// The watch of the daemon's monitors and open alerts.
pub fn alerts_watch(shell: &Shell) -> Entity<AlertsWatch> {
    watch(shell, ALERTS_WATCH, "alerts")
}

/// The watch of the daemon's prompt-based operations.
pub fn operations_watch(shell: &Shell) -> Entity<OperationsWatch> {
    watch(shell, OPERATIONS_WATCH, "operations")
}
