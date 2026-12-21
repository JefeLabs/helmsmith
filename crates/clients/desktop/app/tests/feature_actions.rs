//! What the features' actions and the daemon's events do once the shell has
//! them, as the link's pump hands them over and as the test facade does:
//! which states are told, the seq rule, and the events one feature's model
//! passes on to another's. Everything is read from the plugins domain,
//! which holds the plugins, the runs, the monitors and the operations.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::action_runs::proposed;
use common::monitors::{alert, event, monitor};
use common::operations::{automatic, call, loaded};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::{Entity, Subscription, TestAppContext};
use helmsmith_desktop_app::app::action_runs::ActionRunsAction;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::monitors::MonitorsAction;
use helmsmith_desktop_app::app::operations::{OperationsAction, OperationsRead};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::shell_state::{PluginsState, ShellDispatcher, ShellState};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::monitor::{Alert, Monitor};
use helmsmith_protocol::plugin::PluginStatus;
use helmsmith_protocol::prompt_operation::CallState;

/// An offline shell, connected, and its state.
fn open_connected(cx: &mut TestAppContext) -> Entity<ShellState> {
    let mut options = ShellOptions::default();
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| shell.state().clone())
}

fn plugins(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Entity<PluginsState> {
    state.read_with(cx, |state, _| state.services().plugins().clone())
}

/// Counts the notifications of `entity` for as long as the subscription is
/// kept.
fn counted<T: 'static>(
    cx: &mut TestAppContext,
    entity: &Entity<T>,
) -> (Rc<Cell<u32>>, Subscription) {
    let seen = Rc::new(Cell::new(0));
    let counter = seen.clone();
    let subscription =
        cx.update(|cx| cx.observe(entity, move |_, _| counter.set(counter.get() + 1)));
    (seen, subscription)
}

/// Which states were told of an action: the facade, and the plugins domain.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    shell: bool,
    plugins: bool,
}

const BOTH: Told = Told {
    shell: true,
    plugins: true,
};
const NEITHER: Told = Told {
    shell: false,
    plugins: false,
};
use helmsmith_desktop_app::accessors::{MonitorsIn, OperationsIn, PluginsOf};

/// Hands `action` to the domains as the link's pump does.
fn pumped(cx: &mut TestAppContext, state: &Entity<ShellState>, action: Action) -> Told {
    let services = state.read_with(cx, |state, _| state.services().clone());
    let (shell, _shell) = counted(cx, state);
    let (plugins, _plugins) = counted(cx, &services.plugins());
    cx.update(|cx| ShellDispatcher::dispatch(&services, action, cx));
    Told {
        shell: shell.get() > 0,
        plugins: plugins.get() > 0,
    }
}

/// Hands `action` to the domains as the test facade does.
fn handed(cx: &mut TestAppContext, state: &Entity<ShellState>, action: Action) -> Told {
    let plugins_state = plugins(cx, state);
    let (shell, _shell) = counted(cx, state);
    let (plugins, _plugins) = counted(cx, &plugins_state);
    state.update(cx, |state, cx| state.dispatch(action, cx));
    Told {
        shell: shell.get() > 0,
        plugins: plugins.get() > 0,
    }
}

#[gpui_kit::test]
fn a_monitors_mark_tells_both_states_once_through_the_pump(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    assert_eq!(pumped(cx, &state, monitors_read_started()), NEITHER);
    assert_eq!(pumped(cx, &state, monitors_stale()), BOTH);
    assert_eq!(
        pumped(cx, &state, monitors_stale()),
        NEITHER,
        "already marked"
    );
    let marked = plugins(cx, &state).read_with(cx, |p, _| p.monitors().reread_wanted());
    assert!(marked);
}

#[gpui_kit::test]
fn a_follow_ups_mark_tells_both_states_once_through_the_pump(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    assert_eq!(pumped(cx, &state, operations_read_started(1)), BOTH);
    assert_eq!(pumped(cx, &state, follow_ups_stale()), BOTH);
    assert_eq!(
        pumped(cx, &state, follow_ups_stale()),
        NEITHER,
        "already marked"
    );
    let marked = plugins(cx, &state).read_with(cx, |p, _| p.operations().reread_wanted());
    assert!(marked);
}

#[gpui_kit::test]
fn a_mark_tells_the_plugins_domain_once_through_the_facade(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    // The facade is told as the link's pump tells it: a first mark changed
    // the plugins domain.
    assert_eq!(handed(cx, &state, monitors_stale()), BOTH);
    assert_eq!(
        handed(cx, &state, monitors_stale()),
        NEITHER,
        "already marked"
    );
    handed(cx, &state, operations_read_started(1));
    assert_eq!(handed(cx, &state, follow_ups_stale()), BOTH);
    assert_eq!(
        handed(cx, &state, follow_ups_stale()),
        NEITHER,
        "already marked"
    );
}

#[gpui_kit::test]
fn a_load_tells_both_states_and_the_same_load_again_neither(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    let load = || monitors_loaded(vec![monitor("m1")], vec![alert(1, "m1")]);
    assert_eq!(pumped(cx, &state, load()), BOTH);
    assert_eq!(pumped(cx, &state, load()), NEITHER);
    let state = open_connected(cx);
    assert_eq!(handed(cx, &state, load()), BOTH);
    assert_eq!(handed(cx, &state, load()), NEITHER);
}

#[gpui_kit::test]
fn a_replayed_alert_raised_is_dropped_by_the_seq_rule(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    pumped(cx, &state, monitors_loaded(vec![monitor("m1")], vec![]));
    let raised = |n| event(10, EventKind::AlertRaised(alert(n, "m1")));
    pumped(cx, &state, raised(2));
    // The same seq again, as a reconnect replays it, with another alert.
    assert_eq!(pumped(cx, &state, raised(3)), NEITHER);
    let (alerts, news) = plugins(cx, &state).read_with(cx, |p, _| {
        (p.monitors().alerts().len(), p.monitors().news().len())
    });
    assert_eq!((alerts, news), (1, 1));
}

#[gpui_kit::test]
fn a_plugin_s_update_marks_the_operations_from_its_old_status(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    for action in [
        plugins_loaded(vec![github_status()]),
        operations_read_started(1),
        operations_read(loaded()),
    ] {
        pumped(cx, &state, action);
    }
    let operations = |cx: &mut TestAppContext| {
        plugins(cx, &state).read_with(cx, |p, _| {
            (
                p.operations().reread_wanted(),
                p.operations().operations_current(),
            )
        })
    };
    assert_eq!(operations(cx), (false, true));
    // Only a resource's count moved: the old status lists the same operations.
    let mut synced = github_status();
    synced.resources[0].item_count += 1;
    let updated = |seq, status| event(seq, EventKind::PluginUpdated(status));
    pumped(cx, &state, updated(1, synced.clone()));
    assert_eq!(operations(cx), (false, true));
    // Turned off, against the old status's on.
    let mut off = synced;
    off.enabled = false;
    pumped(cx, &state, updated(2, off.clone()));
    assert_eq!(operations(cx), (true, false));
    // The same status again: the old one is already off.
    pumped(cx, &state, operations_read_started(2));
    pumped(
        cx,
        &state,
        operations_read(OperationsRead {
            number: 2,
            ..loaded()
        }),
    );
    pumped(cx, &state, updated(3, off));
    assert_eq!(operations(cx), (false, true));
}

#[gpui_kit::test]
fn a_monitor_s_update_moves_the_follow_ups_too(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    for action in [
        operations_read_started(1),
        operations_read(loaded()),
        monitors_read_started(),
    ] {
        pumped(cx, &state, action);
    }
    let updated = event(1, EventKind::MonitorUpdated(monitor("m1")));
    pumped(cx, &state, updated);
    let read = plugins(cx, &state).read_with(cx, |p, _| {
        (
            p.monitors().reread_wanted(),
            p.operations().reread_wanted(),
            p.operations().operations_current(),
        )
    });
    assert_eq!(read, (true, true, true));
}

#[gpui_kit::test]
fn every_feature_action_a_shell_starts_with_is_applied(cx: &mut TestAppContext) {
    // Handed over while the shell's state is made, before the shell has
    // installed the features' routes: held, then applied in order.
    let options = ShellOptions {
        actions: vec![
            Action::feature(PluginsAction::Loaded {
                plugins: vec![github_status()],
                tools: Vec::new(),
            }),
            Action::feature(ActionRunsAction::Upserted(vec![proposed(1, "i-1")])),
            Action::feature(MonitorsAction::Loaded {
                monitors: vec![monitor("m1")],
                alerts: vec![alert(1, "m1")],
                capped: false,
            }),
            Action::feature(OperationsAction::ReadStarted(1)),
            Action::feature(OperationsAction::Read(loaded())),
        ],
        ..Default::default()
    };
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    let plugins = shell.read_with(cx, |shell, cx| {
        shell.state().read(cx).services().plugins().clone()
    });
    let held = plugins.read_with(cx, |p, _| {
        (
            p.plugins().plugin("github").is_some(),
            p.action_runs().runs().len(),
            p.monitors().alerts().len(),
            p.operations().operations().len(),
        )
    });
    assert_eq!(held, (true, 1, 1, 2));
}

#[gpui_kit::test]
fn a_shell_s_first_actions_and_events_reach_the_features_in_their_order(cx: &mut TestAppContext) {
    // The operations are read, then an automatic call ends: news, as the
    // list is known. In the other order the end would be no news.
    let mut options = ShellOptions {
        actions: vec![
            operations_read(loaded()),
            event(
                6,
                EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))),
            ),
        ],
        ..Default::default()
    };
    options.model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 5,
    });
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    let plugins = shell.read_with(cx, |shell, cx| {
        shell.state().read(cx).services().plugins().clone()
    });
    let serial = plugins.read_with(cx, |p, _| p.operations().last_serial());
    assert_eq!(serial, 1, "the end came before the read");
}

fn monitors_read_started() -> Action {
    Action::feature(MonitorsAction::ReadStarted)
}

fn monitors_stale() -> Action {
    Action::feature(MonitorsAction::Stale)
}

fn monitors_loaded(monitors: Vec<Monitor>, alerts: Vec<Alert>) -> Action {
    Action::feature(MonitorsAction::Loaded {
        monitors,
        alerts,
        capped: false,
    })
}

fn follow_ups_stale() -> Action {
    Action::feature(OperationsAction::FollowUpsStale)
}

fn operations_read_started(number: u64) -> Action {
    Action::feature(OperationsAction::ReadStarted(number))
}

fn operations_read(read: OperationsRead) -> Action {
    Action::feature(OperationsAction::Read(read))
}

fn plugins_loaded(plugins: Vec<PluginStatus>) -> Action {
    Action::feature(PluginsAction::Loaded {
        plugins,
        tools: Vec::new(),
    })
}

#[gpui_kit::test]
fn a_reconnect_keeps_the_plugins(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    pumped(cx, &state, plugins_loaded(vec![github_status()]));
    let held = |cx: &mut TestAppContext| {
        plugins(cx, &state).read_with(cx, |p, _| {
            (p.plugins().plugin("github").is_some(), p.plugins().known())
        })
    };
    assert_eq!(held(cx), (true, true));
    // Through the pump and through the facade.
    pumped(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    pumped(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(held(cx), (true, true), "kept across a reconnect");
    handed(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    handed(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(held(cx), (true, true), "kept across a reconnect");
}

#[gpui_kit::test]
fn the_held_batches_are_all_applied_once_a_shell_is_made(cx: &mut TestAppContext) {
    // Handed over while the shell's state is made, before anything is
    // installed: held, whole, then applied.
    let options = ShellOptions {
        actions: vec![
            plugins_loaded(vec![github_status()]),
            event(1, EventKind::MonitorUpdated(monitor("m1"))),
            Action::ConnectionChanged(Connection::Connected),
        ],
        ..Default::default()
    };
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    assert_eq!(services.held_batches(), 0);
    let applied = services.plugins().read_with(cx, |p, _| {
        (p.plugins().known(), p.monitors().reread_wanted())
    });
    let connected = services.connection.read_with(cx, |c, _| c.connection());
    assert_eq!((applied, connected), ((true, true), Connection::Connected));
}
