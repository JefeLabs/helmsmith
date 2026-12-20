//! The views that draw the tabs, the active agent or the selection follow
//! the shell's tabs, and those that also draw the agents follow the agents'
//! state too: each is told when either changes alone. Counted per view, as
//! notifications (a test frame draws every view again whether it was told
//! or not), or, for the chat panel, which other routes draw again, as its
//! own observers' counts.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::panes::{agents_pane, chat_panel};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::{Entity, Subscription, TestAppContext};
use helmsmith_app::model::{Action, Connection};
use helmsmith_app::shell::Shell;
use helmsmith_desktop_app::accessors::AgentsOf;
use helmsmith_desktop_app::ShellOptions;

/// A shell connected with Ada, her tab open.
fn open(cx: &mut TestAppContext) -> Entity<Shell> {
    let ada = agent("Ada");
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
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| state.dispatch(Action::OpenTab(ada.id), cx));
    cx.run_until_parked();
    shell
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

/// The chat panel is drawn again by other routes too (its bar, the tabs'
/// area), so its own observers are counted: each is told when the tabs
/// alone, or the agents alone, are told.
#[gpui_kit::test]
fn the_chat_panel_s_own_watchers_follow_the_tabs_and_the_agents(cx: &mut TestAppContext) {
    let shell = open(cx);
    let (services, chat) = shell.read_with(cx, |shell, cx| {
        let services = shell.services().clone();
        let agent = services
            .tabs
            .read(cx)
            .active_agent()
            .unwrap_or_else(|| panic!("a tab is active"));
        let chat = chat_panel(shell.center_panel().read(cx), agent)
            .unwrap_or_else(|| panic!("the active agent's chat panel"));
        (services, chat)
    });
    let before = chat.read_with(cx, |chat, _| chat.told());
    services.tabs.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let after_tabs = chat.read_with(cx, |chat, _| chat.told());
    assert!(after_tabs.tabs > before.tabs, "the tabs were not told");
    services.agents().update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let after_agents = chat.read_with(cx, |chat, _| chat.told());
    assert!(
        after_agents.agents > after_tabs.agents,
        "the agents were not told"
    );
}
