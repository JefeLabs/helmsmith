//! What the daemon's events do once the shell has them, before and after
//! the shell is fully made: the seq rule, one notification per domain for a
//! batch, the test facade told of an event, and the order of a shell's
//! first events among the actions it starts with.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use chrono::Utc;
use common::intents::intent;
use common::ui::{agent, open_shell_options};
use gpui_kit::{Entity, Subscription, TestAppContext};
use helmsmith_desktop_app::accessors::*;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::shell_state::{ShellDispatcher, ShellServices, ShellState};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::intent::{IntentState, Phase};

/// An offline shell, connected, whose last seq is `latest_seq`, and its
/// state.
fn open_at(cx: &mut TestAppContext, latest_seq: u64) -> Entity<ShellState> {
    let mut options = ShellOptions::default();
    options.model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq,
    });
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| shell.state().clone())
}

fn services(cx: &mut TestAppContext, state: &Entity<ShellState>) -> ShellServices {
    state.read_with(cx, |state, _| state.services().clone())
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

fn event(seq: u64, kind: EventKind) -> Action {
    Action::Event(Event {
        seq,
        at: Utc::now(),
        kind,
    })
}

fn intent_created(seq: u64, slug: &str) -> Action {
    event(
        seq,
        EventKind::IntentCreated(intent(slug, IntentState::Draft, Phase::Review)),
    )
}

fn agent_created(seq: u64, name: &str) -> Action {
    event(seq, EventKind::AgentCreated(agent(name)))
}

/// The slugs of the intents `services` holds.
fn slugs(cx: &mut TestAppContext, services: &ShellServices) -> Vec<String> {
    services.intents().read_with(cx, |intents, _| {
        intents
            .intent_list()
            .iter()
            .map(|i| i.slug.clone())
            .collect()
    })
}

/// The names of the open agents `services` holds.
fn agent_names(cx: &mut TestAppContext, services: &ShellServices) -> Vec<String> {
    services.agents().read_with(cx, |agents, _| {
        agents
            .open_agents()
            .iter()
            .map(|a| a.name.clone())
            .collect()
    })
}

#[gpui_kit::test]
fn a_stale_event_reaches_no_domain_and_the_last_seq_holds(cx: &mut TestAppContext) {
    let state = open_at(cx, 5);
    let services = services(cx, &state);
    let (told, _told) = counted(cx, &services.intents());
    cx.update(|cx| ShellDispatcher::dispatch(&services, intent_created(3, "old-news"), cx));
    let last = services.connection.read_with(cx, |c, _| c.last_seq());
    assert_eq!((told.get(), last), (0, Some(5)));
    assert!(slugs(cx, &services).is_empty());
    cx.update(|cx| ShellDispatcher::dispatch(&services, intent_created(6, "fresh-news"), cx));
    let last = services.connection.read_with(cx, |c, _| c.last_seq());
    assert_eq!((told.get(), last), (1, Some(6)));
    assert_eq!(slugs(cx, &services), ["fresh-news"]);
}

#[gpui_kit::test]
fn events_for_one_domain_in_a_batch_tell_it_once(cx: &mut TestAppContext) {
    let state = open_at(cx, 0);
    let services = services(cx, &state);
    let (intents, _intents) = counted(cx, &services.intents());
    let (agents, _agents) = counted(cx, &services.agents());
    let (plugins, _plugins) = counted(cx, &services.plugins());
    cx.update(|cx| {
        ShellDispatcher::dispatch_all(
            &services,
            vec![
                intent_created(1, "first"),
                agent_created(2, "ada"),
                intent_created(3, "second"),
                agent_created(4, "bea"),
            ],
            None,
            cx,
        )
    });
    assert_eq!((intents.get(), agents.get(), plugins.get()), (1, 1, 0));
    assert_eq!(slugs(cx, &services), ["first", "second"]);
    assert_eq!(agent_names(cx, &services), ["ada", "bea"]);
}

#[gpui_kit::test]
fn an_event_tells_the_test_facade_through_the_pump(cx: &mut TestAppContext) {
    let state = open_at(cx, 0);
    let services = services(cx, &state);
    let (shell, _shell) = counted(cx, &state);
    cx.update(|cx| ShellDispatcher::dispatch(&services, intent_created(1, "seen"), cx));
    assert_eq!(shell.get(), 1);
    let (shell, _shell) = counted(cx, &state);
    cx.update(|cx| ShellDispatcher::dispatch(&services, intent_created(1, "replayed"), cx));
    assert_eq!(shell.get(), 0, "a replayed seq changes nothing");
}

/// A shell started with `actions`, and its services.
fn started_with(cx: &mut TestAppContext, actions: Vec<Action>) -> ShellServices {
    let options = ShellOptions {
        actions,
        ..Default::default()
    };
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    shell.read_with(cx, |shell, _| shell.services().clone())
}

#[gpui_kit::test]
fn a_shell_s_first_intent_event_and_load_keep_their_order(cx: &mut TestAppContext) {
    let services = started_with(
        cx,
        vec![
            intent_created(1, "early"),
            Action::IntentsLoaded(Vec::new()),
        ],
    );
    assert!(slugs(cx, &services).is_empty(), "the load came last");
    let services = started_with(
        cx,
        vec![Action::IntentsLoaded(Vec::new()), intent_created(1, "late")],
    );
    assert_eq!(slugs(cx, &services), ["late"], "the event came last");
}

#[gpui_kit::test]
fn a_shell_s_first_agent_event_and_snapshot_keep_their_order(cx: &mut TestAppContext) {
    let snapshot = || Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 0,
    };
    let services = started_with(cx, vec![agent_created(1, "early"), snapshot()]);
    assert!(
        agent_names(cx, &services).is_empty(),
        "the snapshot came last"
    );
    let services = started_with(cx, vec![snapshot(), agent_created(1, "late")]);
    assert_eq!(agent_names(cx, &services), ["late"], "the event came last");
}
