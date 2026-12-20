//! The prompt-based operations the operations' feature holds: each list a
//! read gives, the calls events bring, the news of an automatic call's end,
//! the marks that ask for a read and whether the operations are current.
//! Pure but for the last tests, which open a headless shell, connected and
//! with no daemon, to see the events reach the plugins domain, which holds
//! the operations beside the monitors and the plugins whose events move them.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::monitors::{alert_id, event, monitor};
use common::operations::{
    automatic, by_hand_on, call, call_id, caps, follow_up, loaded, operation, plugin_operation,
};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::{Entity, TestAppContext};
use helmsmith_desktop_app::accessors::{MonitorsIn, OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::monitors::MonitorsAction;
use helmsmith_desktop_app::app::operations::{
    moves_operations, OperationsAction, OperationsModel, OperationsRead, MAX_CALLS_HELD,
    MAX_CALL_NEWS,
};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::plugin::PluginState;
use helmsmith_protocol::prompt_operation::{CallStarter, CallState, OperationCall, OperationScope};

#[test]
fn a_load_sets_each_list_and_a_failed_one_stays_unknown() {
    let mut model = OperationsModel::default();
    assert!(!model.known() && model.caps().is_none());
    model.load(OperationsRead {
        operations: None,
        ..loaded()
    });
    assert!(!model.known());
    assert!(model.operations().is_empty());
    assert_eq!(model.caps(), Some(caps(Some(2000), Some(5))));
    assert!(model.follow_ups_known());
}

#[test]
fn a_failed_read_after_a_good_one_holds_no_operation() {
    let mut model = OperationsModel::default();
    model.load(OperationsRead {
        follow_ups: Some(vec![follow_up("m1", "op1")]),
        ..loaded()
    });
    assert!(model.known() && model.follow_ups_known());
    assert_eq!(model.operations().len(), 2);
    assert_eq!(
        model.operation("op1"),
        Some(&operation("op1", OperationScope::Row))
    );
    assert_eq!(model.follow_up("m1"), Some(&follow_up("m1", "op1")));
    model.load(OperationsRead {
        number: 2,
        operations: None,
        follow_ups: None,
        caps: None,
        calls: None,
        failure: Some("the daemon did not answer".into()),
    });
    assert!(!model.known() && !model.follow_ups_known());
    assert!(model.operations().is_empty());
    assert!(model.operation("op1").is_none());
    assert!(model.follow_up("m1").is_none());
    assert!(model.caps().is_none());
}

#[test]
fn only_an_automatic_call_s_end_is_news_and_once() {
    let mut model = OperationsModel::default();
    model.load(loaded());
    let ev = |c: OperationCall| EventKind::OperationCallUpdated(c);
    model.apply_event(&ev(call(1, CallState::Starting, automatic(1))));
    model.apply_event(&ev(call(2, CallState::Started, CallStarter::Person)));
    model.apply_event(&ev(call(3, CallState::NotRun, by_hand_on(3))));
    assert!(model.news().is_empty());
    model.apply_event(&ev(call(1, CallState::Started, automatic(1))));
    model.apply_event(&ev(call(1, CallState::Started, automatic(1))));
    model.apply_event(&ev(call(4, CallState::NotRun, automatic(4))));
    let told: Vec<_> = model.news().iter().map(|n| n.call.id).collect();
    assert_eq!(
        told,
        vec![
            call(1, CallState::Started, automatic(1)).id,
            call(4, CallState::NotRun, automatic(4)).id
        ]
    );
    assert_eq!(model.last_serial(), 2);
    assert!(
        model.reread_wanted(),
        "an automatic run moves its monitor's count"
    );
}

#[test]
fn a_load_tells_nothing_and_events_before_it_are_no_news() {
    let mut model = OperationsModel::default();
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::NotRun,
        automatic(1),
    )));
    model.load(OperationsRead {
        calls: Some(vec![call(2, CallState::NotRun, automatic(2))]),
        ..loaded()
    });
    assert!(model.news().is_empty());
    assert_eq!(
        model.calls().len(),
        2,
        "the event's call is kept beside the answer's"
    );
}

#[test]
fn a_read_that_began_before_an_event_does_not_undo_it() {
    let mut model = OperationsModel::default();
    model.load(OperationsRead {
        calls: Some(vec![call(1, CallState::Starting, automatic(1))]),
        ..loaded()
    });
    model.read_started(2);
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::Started,
        automatic(1),
    )));
    model.load(OperationsRead {
        number: 2,
        calls: Some(vec![call(1, CallState::Starting, automatic(1))]),
        ..loaded()
    });
    assert_eq!(model.calls()[0].state, CallState::Started);
}

#[test]
fn the_events_mark_the_lists_stale() {
    let mut model = OperationsModel::default();
    model.load(loaded());
    assert!(!model.reread_wanted());
    model.apply_event(&EventKind::PromptOperationsUpdated {});
    assert!(model.reread_wanted());
    model.read_started(2);
    assert!(!model.reread_wanted());
    model.apply_event(&EventKind::MonitorUpdated(monitor("m1")));
    assert!(model.reread_wanted());
}

#[test]
fn a_read_begun_before_the_mark_never_makes_the_list_current() {
    let mut model = OperationsModel::default();
    assert!(!model.operations_current());
    model.read_started(1);
    model.load(loaded());
    assert!(model.operations_current());
    model.read_started(2);
    model.apply_event(&EventKind::PromptOperationsUpdated {});
    assert!(!model.operations_current());
    // in flight at the mark
    model.load(OperationsRead {
        number: 2,
        ..loaded()
    });
    assert!(!model.operations_current());
    model.read_started(3);
    assert!(model.reading());
    model.load(OperationsRead {
        number: 3,
        operations: None,
        failure: Some("a stored prompt-based operation cannot be read".into()),
        ..loaded()
    });
    assert!(!model.operations_current() && !model.known() && !model.reading());
    assert_eq!(
        model.failure(),
        Some("a stored prompt-based operation cannot be read")
    );
    model.read_started(4);
    model.load(OperationsRead {
        number: 4,
        ..loaded()
    });
    assert!(model.operations_current() && model.failure().is_none());
}

#[test]
fn a_second_mark_while_a_read_is_out_holds_that_read_too() {
    let mut model = OperationsModel::default();
    model.read_started(1);
    model.load(loaded());
    assert!(model.operations_current());
    model.read_started(2);
    model.mark_stale();
    model.read_started(3);
    model.mark_follow_ups_stale();
    assert!(!model.mark_stale(), "already marked and not current");
    model.load(OperationsRead {
        number: 3,
        ..loaded()
    });
    assert!(
        !model.operations_current(),
        "read 3 was out at the second mark"
    );
}

#[test]
fn a_monitor_s_change_reads_again_and_leaves_the_operations_current() {
    let mut model = OperationsModel::default();
    model.read_started(1);
    model.load(loaded());
    assert!(model.apply_event(&EventKind::MonitorUpdated(monitor("m1"))));
    assert!(model.reread_wanted() && model.operations_current());
    model.read_started(2);
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::NotRun,
        automatic(1),
    )));
    assert!(model.reread_wanted() && model.operations_current());
    assert!(
        model.mark_stale(),
        "the mark was set already, but current flips"
    );
    assert!(!model.operations_current());
    assert!(!model.mark_stale(), "nothing changed");
}

#[test]
fn a_plugin_s_count_change_reads_nothing_again() {
    let old = github_status();
    let mut synced = old.clone();
    synced.resources[0].item_count += 1;
    assert!(!moves_operations(Some(&old), &synced));
    let mut off = old.clone();
    off.enabled = false;
    assert!(moves_operations(Some(&old), &off));
    let mut newer = old.clone();
    newer.version = "9.9.9".into();
    assert!(moves_operations(Some(&old), &newer));
    assert!(moves_operations(None, &old));
    let mut failed = old.clone();
    failed.state = PluginState::LoadFailed {
        message: "the manifest cannot be read".into(),
    };
    assert!(moves_operations(Some(&old), &failed));
    let mut failed_again = failed.clone();
    failed_again.state = PluginState::LoadFailed {
        message: "the manifest is not valid".into(),
    };
    assert!(
        !moves_operations(Some(&failed), &failed_again),
        "the same kind of state"
    );
}

#[test]
fn the_calls_held_stop_at_five_hundred_newest_first() {
    let mut model = OperationsModel::default();
    model.load(loaded());
    for n in 1..=501 {
        model.apply_event(&EventKind::OperationCallUpdated(call(
            n,
            CallState::Started,
            CallStarter::Person,
        )));
    }
    assert_eq!(model.calls().len(), MAX_CALLS_HELD);
    assert_eq!(
        model.calls()[0].id,
        call(501, CallState::Started, CallStarter::Person).id
    );
    assert!(model
        .calls()
        .iter()
        .all(|c| c.id != call(1, CallState::Started, CallStarter::Person).id));
}

#[test]
fn the_newest_call_of_an_agent_and_of_an_alert() {
    let agent = AgentId::new();
    let other_agent = AgentId::new();
    let of = |n: u128, started_by: CallStarter, agent: AgentId| {
        let mut c = call(n, CallState::Started, started_by);
        c.agent_id = Some(agent);
        c
    };
    let mut model = OperationsModel::default();
    model.load(OperationsRead {
        calls: Some(vec![
            of(3, CallStarter::Person, other_agent),
            of(1, CallStarter::Person, agent),
            of(2, CallStarter::Person, agent),
            of(4, by_hand_on(3), other_agent),
            of(5, automatic(3), other_agent),
            of(6, automatic(4), other_agent),
        ]),
        ..loaded()
    });
    assert_eq!(
        model.call_of_agent(agent).map(|c| c.id),
        Some(of(2, CallStarter::Person, agent).id)
    );
    assert!(model.call_of_agent(AgentId::new()).is_none());
    assert_eq!(
        model.newest_call_of_alert(alert_id(3)).map(|c| c.id),
        Some(call(5, CallState::Started, automatic(3)).id)
    );
    model.apply_event(&EventKind::OperationCallUpdated(call(
        7,
        CallState::Started,
        by_hand_on(3),
    )));
    assert_eq!(
        model.newest_call_of_alert(alert_id(3)).map(|c| c.id),
        Some(call(7, CallState::Started, by_hand_on(3)).id)
    );
    assert!(model.newest_call_of_alert(alert_id(9)).is_none());
}

#[test]
fn a_person_s_own_come_by_label_before_a_plugin_s() {
    let mut model = OperationsModel::default();
    let mut first = operation("op-b", OperationScope::Row);
    first.label = "alpha".into();
    let mut second = operation("op-a", OperationScope::Row);
    second.label = "Beta".into();
    let plugin_s = plugin_operation("github", "stale", OperationScope::Dataset);
    model.load(OperationsRead {
        operations: Some(vec![first.clone(), second.clone(), plugin_s.clone()]),
        ..loaded()
    });
    let mut added = operation("op-c", OperationScope::Row);
    added.label = "Ascend".into();
    assert!(model.upsert_operation(added.clone()));
    let mut renamed = first.clone();
    renamed.label = "Zeta".into();
    assert!(model.upsert_operation(renamed.clone()));
    let ids: Vec<&str> = model.operations().iter().map(|op| op.id.as_str()).collect();
    assert_eq!(ids, vec!["op-c", "op-a", "op-b", "github:stale"]);
    assert!(!model.upsert_operation(renamed), "the same copy");
    assert!(model.remove_operation("op-a"));
    assert!(!model.remove_operation("op-a"));
    assert!(model.operation("op-a").is_none());
}

#[test]
fn a_command_s_answer_changes_nothing_that_was_not_read() {
    let mut model = OperationsModel::default();
    assert!(!model.upsert_operation(operation("op1", OperationScope::Row)));
    assert!(model.operations().is_empty());
    assert!(!model.set_follow_up(follow_up("m1", "op1")));
    assert!(model.follow_up("m1").is_none());
    assert!(model.set_caps(caps(None, Some(3))));
    assert_eq!(model.caps(), Some(caps(None, Some(3))));
    model.load(loaded());
    assert!(model.set_follow_up(follow_up("m1", "op1")));
    assert_eq!(model.follow_up("m1"), Some(&follow_up("m1", "op1")));
    assert!(model.remove_follow_up("m1"));
    assert!(model.follow_up("m1").is_none());
}

#[gpui_kit::test]
fn the_shell_routes_the_events_to_the_operations(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    dispatch_all(
        cx,
        &state,
        vec![
            operations(OperationsAction::ReadStarted(1)),
            operations(OperationsAction::Read(loaded())),
        ],
    );
    assert!(domain(cx, &state, |m| m.operations_current()));
    dispatch_all(
        cx,
        &state,
        vec![
            Action::feature(MonitorsAction::ReadStarted),
            event(1, EventKind::MonitorUpdated(monitor("m1"))),
        ],
    );
    let monitors_marked = state.read_with(cx, |state, cx| {
        state
            .services()
            .plugins()
            .read(cx)
            .monitors()
            .reread_wanted()
    });
    assert!(monitors_marked && domain(cx, &state, |m| m.reread_wanted()));
    assert!(domain(cx, &state, |m| m.operations_current()));
    dispatch_all(
        cx,
        &state,
        vec![
            operations(OperationsAction::ReadStarted(2)),
            operations(OperationsAction::Read(OperationsRead {
                number: 2,
                ..loaded()
            })),
            plugins_loaded(),
        ],
    );
    let mut synced = github_status();
    synced.resources[0].item_count += 1;
    dispatch_all(
        cx,
        &state,
        vec![event(2, EventKind::PluginUpdated(synced.clone()))],
    );
    assert!(!domain(cx, &state, |m| m.reread_wanted()));
    assert!(domain(cx, &state, |m| m.operations_current()));
    let mut off = synced;
    off.enabled = false;
    dispatch_all(cx, &state, vec![event(3, EventKind::PluginUpdated(off))]);
    let github_off = state.read_with(cx, |state, cx| {
        let plugins = state.services().plugins().read(cx);
        plugins
            .plugins()
            .plugin("github")
            .is_some_and(|p| !p.enabled)
    });
    assert!(github_off);
    assert!(domain(cx, &state, |m| m.reread_wanted() && !m.operations_current()));
    dispatch_all(
        cx,
        &state,
        vec![
            operations(OperationsAction::Stale),
            event(
                4,
                EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))),
            ),
        ],
    );
    assert_eq!(domain(cx, &state, |m| m.news().len()), 1);
}

/// One of the operations' own actions, as the shell carries it.
fn operations(action: OperationsAction) -> Action {
    Action::feature(action)
}

/// The GitHub plugin, loaded with no tools.
fn plugins_loaded() -> Action {
    Action::feature(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: vec![],
    })
}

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

fn dispatch_all(cx: &mut TestAppContext, state: &Entity<ShellState>, actions: Vec<Action>) {
    state.update(cx, |state, cx| state.dispatch_all(actions, cx));
    cx.run_until_parked();
}

/// What the plugins domain holds of the operations, read by `read`.
fn domain<T>(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
    read: impl Fn(&OperationsModel) -> T,
) -> T {
    state.read_with(cx, |state, cx| {
        read(state.services().plugins().read(cx).operations())
    })
}

#[gpui_kit::test]
fn the_events_reach_the_plugins_domain_through_the_dispatcher(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    dispatch_all(
        cx,
        &state,
        vec![
            operations(OperationsAction::Read(loaded())),
            event(
                1,
                EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))),
            ),
        ],
    );
    assert_eq!(domain(cx, &state, |m| m.news().len()), 1);
    assert!(domain(cx, &state, |m| m.operations_current()));
    dispatch_all(
        cx,
        &state,
        vec![event(2, EventKind::PromptOperationsUpdated {})],
    );
    assert!(domain(cx, &state, |m| m.reread_wanted()));
    assert!(!domain(cx, &state, |m| m.operations_current()));
    // A replay of seq 1, as a reconnect gives it: dropped.
    dispatch_all(
        cx,
        &state,
        vec![event(
            1,
            EventKind::OperationCallUpdated(call(2, CallState::NotRun, automatic(2))),
        )],
    );
    assert_eq!(domain(cx, &state, |m| m.news().len()), 1);
    assert_eq!(domain(cx, &state, |m| m.calls().len()), 1);
}

#[gpui_kit::test]
fn a_monitor_s_and_a_plugin_s_update_reach_the_operations_through_the_dispatcher(
    cx: &mut TestAppContext,
) {
    let state = open_connected(cx);
    dispatch_all(
        cx,
        &state,
        vec![
            plugins_loaded(),
            operations(OperationsAction::ReadStarted(1)),
            operations(OperationsAction::Read(loaded())),
            Action::feature(MonitorsAction::ReadStarted),
        ],
    );
    assert!(!domain(cx, &state, |m| m.reread_wanted()));
    dispatch_all(
        cx,
        &state,
        vec![event(1, EventKind::MonitorUpdated(monitor("m1")))],
    );
    let monitors_marked = state.read_with(cx, |state, cx| {
        state
            .services()
            .plugins()
            .read(cx)
            .monitors()
            .reread_wanted()
    });
    assert!(monitors_marked);
    assert!(domain(cx, &state, |m| m.reread_wanted()));
    assert!(domain(cx, &state, |m| m.operations_current()));
    dispatch_all(
        cx,
        &state,
        vec![operations(OperationsAction::ReadStarted(2))],
    );
    let mut synced = github_status();
    synced.resources[0].item_count += 1;
    dispatch_all(
        cx,
        &state,
        vec![event(2, EventKind::PluginUpdated(synced.clone()))],
    );
    assert!(!domain(cx, &state, |m| m.reread_wanted()));
    let mut off = synced;
    off.enabled = false;
    dispatch_all(cx, &state, vec![event(3, EventKind::PluginUpdated(off))]);
    assert!(domain(cx, &state, |m| m.reread_wanted()));
    assert!(!domain(cx, &state, |m| m.operations_current()));
}

/// Read 1 began and was answered with nothing the daemon could give.
fn failed_read() -> Vec<OperationsAction> {
    vec![
        OperationsAction::ReadStarted(1),
        OperationsAction::Read(OperationsRead {
            number: 1,
            operations: None,
            follow_ups: None,
            caps: None,
            calls: None,
            failure: Some("The daemon did not answer".into()),
        }),
    ]
}

#[test]
fn an_older_answer_after_a_newer_one_changes_no_list() {
    let mut model = OperationsModel::default();
    model.read_started(1);
    model.mark_stale();
    model.read_started(2);
    model.load(OperationsRead {
        number: 2,
        operations: Some(vec![operation("op3", OperationScope::Row)]),
        ..loaded()
    });
    assert!(model.operations_current());
    let failed = model.load(OperationsRead {
        number: 1,
        operations: None,
        follow_ups: None,
        caps: None,
        calls: None,
        failure: Some("The daemon did not answer".into()),
    });
    assert!(!failed, "an older answer changed the model");
    let older = model.load(OperationsRead {
        number: 1,
        calls: Some(vec![call(1, CallState::Started, CallStarter::Person)]),
        ..loaded()
    });
    assert!(!older, "an older answer changed the model");
    let ids: Vec<&str> = model.operations().iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, vec!["op3"]);
    assert!(model.operations_current());
    assert!(model.follow_ups_known());
    assert_eq!(model.caps(), Some(caps(Some(2000), Some(5))));
    assert_eq!(model.failure(), None);
    assert!(model.calls().is_empty());
}

#[test]
fn a_held_read_s_answer_after_a_newer_begin_keeps_what_events_changed() {
    let mut model = OperationsModel::default();
    model.read_started(1);
    model.read_started(2);
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::Started,
        automatic(1),
    )));
    for number in [1, 2] {
        model.load(OperationsRead {
            number,
            calls: Some(vec![call(1, CallState::Starting, automatic(1))]),
            ..loaded()
        });
    }
    assert_eq!(model.calls().len(), 1);
    assert_eq!(model.calls()[0].state, CallState::Started);
}

#[test]
fn the_news_stops_at_sixty_four_and_the_serial_counts_on() {
    let mut model = OperationsModel::default();
    model.load(loaded());
    for n in 1..=70 {
        model.apply_event(&EventKind::OperationCallUpdated(call(
            n,
            CallState::Started,
            automatic(n),
        )));
    }
    assert_eq!(model.news().len(), MAX_CALL_NEWS);
    assert_eq!(model.last_serial(), 70);
    let serials: Vec<u64> = model.news().iter().map(|n| n.serial).collect();
    assert_eq!(
        serials,
        (7..=70).collect::<Vec<u64>>(),
        "the oldest go first"
    );
}

#[test]
fn a_failed_automatic_call_is_news() {
    let mut model = OperationsModel::default();
    model.load(loaded());
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::Failed,
        automatic(1),
    )));
    let told: Vec<_> = model.news().iter().map(|n| n.call.id).collect();
    assert_eq!(told, vec![call_id(1)]);
}

#[test]
fn a_call_no_longer_held_is_forgotten_by_the_news() {
    let mut model = OperationsModel::default();
    model.load(loaded());
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::Started,
        automatic(1),
    )));
    assert_eq!(model.last_serial(), 1);
    // A connect's read answers 500 newer calls: call 1 is no longer held.
    model.read_started(2);
    model.load(OperationsRead {
        number: 2,
        calls: Some(
            (2..=501)
                .map(|n| call(n, CallState::Started, CallStarter::Person))
                .collect(),
        ),
        ..loaded()
    });
    assert!(model.calls().iter().all(|c| c.id != call_id(1)));
    // So its end is not remembered as told.
    model.apply_event(&EventKind::OperationCallUpdated(call(
        1,
        CallState::Failed,
        automatic(1),
    )));
    assert_eq!(model.last_serial(), 2);
}

#[test]
fn a_connect_s_calls_drop_a_held_call_no_event_changed() {
    let mut model = OperationsModel::default();
    model.load(OperationsRead {
        calls: Some(vec![
            call(2, CallState::Started, CallStarter::Person),
            call(1, CallState::Started, CallStarter::Person),
        ]),
        ..loaded()
    });
    model.read_started(2);
    model.load(OperationsRead {
        number: 2,
        calls: Some(vec![call(2, CallState::Started, CallStarter::Person)]),
        ..loaded()
    });
    let held: Vec<_> = model.calls().iter().map(|c| c.id).collect();
    assert_eq!(held, vec![call_id(2)]);
}

#[gpui_kit::test]
fn a_plugin_s_update_while_the_plugins_are_unknown_marks_the_operations_stale(
    cx: &mut TestAppContext,
) {
    let state = open_connected(cx);
    dispatch_all(
        cx,
        &state,
        vec![
            operations(OperationsAction::ReadStarted(1)),
            operations(OperationsAction::Read(loaded())),
        ],
    );
    assert!(domain(cx, &state, |m| m.operations_current()));
    let github_held = state.read_with(cx, |state, cx| {
        let plugins = state.services().plugins().read(cx);
        plugins.plugins().plugin("github").is_some()
    });
    assert!(!github_held);
    dispatch_all(
        cx,
        &state,
        vec![event(1, EventKind::PluginUpdated(github_status()))],
    );
    assert!(domain(cx, &state, |m| m.reread_wanted()));
    assert!(!domain(cx, &state, |m| m.operations_current()));
}

#[test]
fn a_read_s_start_after_a_failed_one_is_a_change() {
    let mut model = OperationsModel::default();
    for action in failed_read() {
        model.apply(action);
    }
    assert!(!model.reading());
    let changed = model.apply(OperationsAction::ReadStarted(2));
    assert!(model.reading());
    assert!(
        changed,
        "a sheet that draws whether a read is out is not redrawn"
    );
    // A start while that read is out flips nothing.
    let changed = model.apply(OperationsAction::ReadStarted(3));
    assert!(!changed);
}

#[gpui_kit::test]
fn a_read_s_start_after_a_failed_one_tells_the_plugins_domain(cx: &mut TestAppContext) {
    let state = open_connected(cx);
    let failed = failed_read().into_iter().map(operations).collect();
    dispatch_all(cx, &state, failed);
    let plugins = state.read_with(cx, |state, _| state.services().plugins().clone());
    let told = Rc::new(Cell::new(0usize));
    let counted = told.clone();
    let _told = cx.update(|cx| cx.observe(&plugins, move |_, _| counted.set(counted.get() + 1)));
    dispatch_all(
        cx,
        &state,
        vec![operations(OperationsAction::ReadStarted(2))],
    );
    assert!(told.get() >= 1, "the views are not told a read is out");
    assert!(domain(cx, &state, |m| m.reading()));
}
