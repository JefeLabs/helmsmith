//! The views that draw the tabs, the active agent or the selection follow
//! the shell's tabs, and those that also draw the agents follow the agents'
//! state too: each is told when either changes alone. Counted per view, as
//! notifications (a test frame draws every view again whether it was told
//! or not); the chat panel, which other routes notify too, stands alone.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::panes::agents_pane;
use common::steps::with_window;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, Subscription, TestAppContext, WindowHandle};
use helmsmith_desktop_app::accessors::AgentsOf;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::views::agent_bar::AgentBar;
use helmsmith_desktop_app::app::views::chat_panel::ChatPanel;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::Agent;

/// A shell connected with Ada, her tab open.
fn open(cx: &mut TestAppContext) -> Entity<Shell> {
    open_with(cx, &agent("Ada")).1
}

/// A shell connected with `ada`, her tab open, and its window.
fn open_with(cx: &mut TestAppContext, ada: &Agent) -> (WindowHandle<Root>, Entity<Shell>) {
    let mut options = ShellOptions {
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    options.model.apply(Action::Snapshot {
        agents: vec![ada.clone()],
        repos: Vec::new(),
        latest_seq: 0,
    });
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| state.dispatch(Action::OpenTab(ada.id), cx));
    cx.run_until_parked();
    (window, shell)
}

/// Counts the notifications of `entity` into `count`, for as long as the
/// subscription is kept.
fn counted<T: 'static>(
    cx: &mut TestAppContext,
    entity: &Entity<T>,
    count: &Rc<Cell<u32>>,
) -> Subscription {
    let count = count.clone();
    cx.update(|cx| cx.observe(entity, move |_, _| count.set(count.get() + 1)))
}

/// The views that follow the tabs told while `change` ran, by name, each
/// with how many times.
fn told_when(
    cx: &mut TestAppContext,
    shell: &Entity<Shell>,
    change: impl FnOnce(&mut TestAppContext),
) -> Vec<(&'static str, u32)> {
    let (center, pane) = shell.read_with(cx, |shell, _| {
        (shell.center_panel().clone(), agents_pane(shell))
    });
    let counts: [Rc<Cell<u32>>; 3] = Default::default();
    let _watches = [
        counted(cx, shell, &counts[0]),
        counted(cx, &center, &counts[1]),
        counted(cx, &pane, &counts[2]),
    ];
    change(cx);
    cx.run_until_parked();
    ["shell", "center", "agents pane"]
        .into_iter()
        .zip(counts.iter().map(|count| count.get()))
        .collect()
}

#[gpui_kit::test]
fn every_view_that_draws_the_tabs_follows_the_shell_s_tabs(cx: &mut TestAppContext) {
    let shell = open(cx);
    let tabs = shell.read_with(cx, |shell, _| shell.services().tabs.clone());
    let told = told_when(cx, &shell, |cx| tabs.update(cx, |_, cx| cx.notify()));
    for (view, times) in told {
        assert!(times > 0, "{view} was not told of the tabs");
    }
}

#[gpui_kit::test]
fn every_view_that_draws_the_agents_follows_the_agents_state(cx: &mut TestAppContext) {
    let shell = open(cx);
    let agents = shell.read_with(cx, |shell, _| shell.services().agents());
    let told = told_when(cx, &shell, |cx| agents.update(cx, |_, cx| cx.notify()));
    for (view, times) in told {
        assert!(times > 0, "{view} was not told of the agents");
    }
}

/// A chat panel is notified by its own watches when the tabs alone, or the
/// agents alone, change. In the center every tab panel is notified by the
/// tabs' area too, and the panel by its bar, which follows the tabs; so the
/// panel here stands alone, outside the center, with the bar of a second
/// shell, and only its own watches can notify it.
#[gpui_kit::test]
fn a_chat_panel_s_own_watches_notify_it(cx: &mut TestAppContext) {
    let ada = agent("Ada");
    let (window, shell) = open_with(cx, &ada);
    let (_, other) = open_shell_options(cx, ShellOptions::default(), (800., 600.));
    cx.run_until_parked();
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let other_services = other.read_with(cx, |shell, _| shell.services().clone());
    let panel = with_window(cx, window, |window, cx| {
        let bar = cx.new(|cx| AgentBar::new(other_services, cx));
        cx.new(|cx| ChatPanel::new(ada.id, services.clone(), bar, window, cx))
    });
    cx.run_until_parked();
    let count: Rc<Cell<u32>> = Rc::default();
    let _watch = counted(cx, &panel, &count);

    services.tabs.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(count.get() > 0, "the panel was not notified of the tabs");

    count.set(0);
    services.agents().update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(count.get() > 0, "the panel was not notified of the agents");
}
