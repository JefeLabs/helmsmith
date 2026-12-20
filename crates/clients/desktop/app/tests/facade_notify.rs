//! The shell's test facade ([`ShellState`]) is told of an action exactly
//! when the link's pump would tell it: when any of the shell's states
//! changed, the shell's own or a feature's.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use chrono::Utc;
use common::action_runs::proposed;
use common::hosts::{git_repo, ALPHA_REPO};
use common::intents::intent;
use common::monitors::{alert, monitor};
use common::programs::programs_with_modes;
use common::sandbox_part::secrets_of;
use common::sign_ins::one_row;
use common::ui::{agent, open_shell_options};
use gpui_kit::{Entity, TestAppContext};
use helmsmith_desktop_app::accessors::AgentsOf;
use helmsmith_desktop_app::accessors::IntentsOf;
use helmsmith_desktop_app::accessors::PluginsOf;
use helmsmith_desktop_app::app::action_runs::ActionRunsAction;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::monitors::MonitorsAction;
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::shell_state::{ShellDispatcher, ShellState};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::{IntentState, Phase};

/// An offline shell, connected at seq 0, and its state.
fn open(cx: &mut TestAppContext) -> Entity<ShellState> {
    let mut options = ShellOptions::default();
    options.model.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 0,
    });
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| shell.state().clone())
}

/// Whether `state` was told while `act` ran.
fn told(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
    act: impl FnOnce(&mut TestAppContext),
) -> bool {
    let seen = Rc::new(Cell::new(0_u32));
    let counter = seen.clone();
    let _subscription =
        cx.update(|cx| cx.observe(state, move |_, _| counter.set(counter.get() + 1)));
    act(cx);
    seen.get() > 0
}

/// Whether the facade is told of `action` handed to it, and whether it is
/// told of the same action handed over by the link's pump, each on a shell
/// of its own.
fn both_ways(cx: &mut TestAppContext, action: &Action) -> (bool, bool) {
    let state = open(cx);
    let copy = action.clone();
    let facade = told(cx, &state, |cx| {
        state.update(cx, |state, cx| state.dispatch(copy, cx));
    });
    let state = open(cx);
    let services = state.read_with(cx, |state, _| state.services().clone());
    let copy = action.clone();
    let pump = told(cx, &state, |cx| {
        cx.update(|cx| ShellDispatcher::dispatch(&services, copy, cx));
    });
    (facade, pump)
}

fn actions() -> Vec<(&'static str, Action)> {
    let repo = git_repo(
        ALPHA_REPO
            .parse::<RepoId>()
            .unwrap_or_else(|e| panic!("an id: {e}")),
        "/path/to/alpha",
    );
    vec![
        (
            "connection",
            Action::ConnectionChanged(Connection::Reconnecting),
        ),
        ("same host", Action::DaemonHostLoaded(None)),
        (
            "snapshot",
            Action::Snapshot {
                agents: vec![agent("Ada")],
                repos: Vec::new(),
                latest_seq: 3,
            },
        ),
        ("repository", Action::RepoAdded(repo)),
        (
            "intents",
            Action::IntentsLoaded(vec![intent("one", IntentState::Draft, Phase::Review)]),
        ),
        ("no limits", Action::LimitsUnknown),
        ("programs", Action::ProgramsLoaded(programs_with_modes())),
        ("secrets", Action::SecretsLoaded(secrets_of(&["TOKEN"]))),
        ("sign-ins", Action::SignInsLoaded(one_row())),
        ("hosts", Action::RepoHostsLoaded(Vec::new())),
        (
            "intent event",
            Action::Event(Event {
                seq: 1,
                at: Utc::now(),
                kind: EventKind::IntentCreated(intent("two", IntentState::Draft, Phase::Review)),
            }),
        ),
        ("monitors mark", Action::feature(MonitorsAction::Stale)),
        (
            "runs",
            Action::feature(ActionRunsAction::Upserted(vec![proposed(1, "i-1")])),
        ),
    ]
}

#[gpui_kit::test]
fn the_facade_is_told_of_an_action_as_the_pump_would_tell_it(cx: &mut TestAppContext) {
    let mut facade = Vec::new();
    let mut pump = Vec::new();
    for (name, action) in actions() {
        let (by_facade, by_pump) = both_ways(cx, &action);
        facade.push((name, by_facade));
        pump.push((name, by_pump));
    }
    assert_eq!(facade, pump);
    let told: Vec<&str> = pump
        .iter()
        .filter(|(_, told)| *told)
        .map(|(name, _)| *name)
        .collect();
    // A host and limits the shell does not hold change nothing.
    assert_eq!(
        told,
        [
            "connection",
            "snapshot",
            "repository",
            "intents",
            "programs",
            "secrets",
            "sign-ins",
            "hosts",
            "intent event",
            "monitors mark",
            "runs",
        ]
    );
}

/// The states told, in the order they were told.
type Told = Rc<std::cell::RefCell<Vec<&'static str>>>;

/// Writes `name` into `order` each time `entity` is told, for as long as
/// the subscription is kept.
fn watched<T: 'static>(
    cx: &mut TestAppContext,
    order: &Told,
    name: &'static str,
    entity: &Entity<T>,
) -> gpui_kit::Subscription {
    let order = order.clone();
    cx.update(|cx| cx.observe(entity, move |_, _| order.borrow_mut().push(name)))
}

/// A batch tells each state it changed once, at its end, in the shell's
/// order of its states (agents, intents, plugins), whether an event or
/// another action changed it.
#[gpui_kit::test]
fn a_batch_tells_each_state_once_in_the_shell_s_order(cx: &mut TestAppContext) {
    let state = open(cx);
    let services = state.read_with(cx, |state, _| state.services().clone());
    cx.update(|cx| {
        ShellDispatcher::dispatch(
            &services,
            Action::feature(MonitorsAction::Loaded {
                monitors: vec![monitor("m1")],
                alerts: Vec::new(),
                capped: false,
            }),
            cx,
        )
    });
    let order = Told::default();
    let _agents = watched(cx, &order, "agents", &services.agents());
    let _intents = watched(cx, &order, "intents", &services.intents());
    let _plugins = watched(cx, &order, "plugins", &services.plugins());
    let raised = |seq, n| {
        Action::Event(Event {
            seq,
            at: Utc::now(),
            kind: EventKind::AlertRaised(alert(n, "m1")),
        })
    };
    let bea = agent("Bea");
    cx.update(|cx| {
        ShellDispatcher::dispatch_all(
            &services,
            vec![
                raised(1, 1),
                Action::IntentsLoaded(vec![intent("one", IntentState::Draft, Phase::Review)]),
                Action::Event(Event {
                    seq: 2,
                    at: Utc::now(),
                    kind: EventKind::AgentCreated(bea.clone()),
                }),
                Action::SelectAgent(bea.id),
                raised(3, 2),
            ],
            None,
            cx,
        )
    });
    assert_eq!(*order.borrow(), ["agents", "intents", "plugins"]);
}
