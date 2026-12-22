//! One batch of the link's actions as the shell's states take it: a batch
//! that touches every state the features hold tells each once, at its end,
//! in the shell's order, then asks for the hosts' read; and the agents and
//! their tabs change action by action within a batch, so a later action
//! reads what an earlier one left.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use chrono::Utc;
use common::hosts::{git_repo, ready_host, ALPHA_REPO};
use common::intents::intent;
use common::sandbox_part::secrets_of;
use common::sign_ins::one_row;
use common::tools::{github_status, github_tools, item};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::{Entity, Subscription, TestAppContext};
use helmsmith_desktop_app::accessors::AgentsOf;
use helmsmith_desktop_app::accessors::ChatsOf;
use helmsmith_desktop_app::accessors::HostsOf;
use helmsmith_desktop_app::accessors::IntentsOf;
use helmsmith_desktop_app::accessors::PluginsOf;
use helmsmith_desktop_app::accessors::SecretsOf;
use helmsmith_desktop_app::accessors::SignInsOf;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::shell_state::{
    HostsEvent, SelectedRecord, ShellDispatcher, ShellServices, ShellState,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::{IntentState, Phase};
use serde_json::json;

/// The states told, by name, in the order they were told.
type Told = Rc<RefCell<Vec<&'static str>>>;

/// Writes `name` into `order` each time `entity` is told, for as long as
/// the subscription is kept.
fn watched<T: 'static>(
    cx: &mut TestAppContext,
    order: &Told,
    name: &'static str,
    entity: &Entity<T>,
) -> Subscription {
    let order = order.clone();
    cx.update(|cx| cx.observe(entity, move |_, _| order.borrow_mut().push(name)))
}

fn event(seq: u64, kind: EventKind) -> Action {
    Action::Event(Event {
        seq,
        at: Utc::now(),
        kind,
    })
}

fn alpha() -> RepoId {
    ALPHA_REPO
        .parse::<RepoId>()
        .unwrap_or_else(|e| panic!("an id: {e}"))
}

/// Issue `n` of `octo/alpha`, as the issues tool lists it.
fn issue(n: u64) -> SelectedRecord {
    SelectedRecord {
        tool_id: "github:issues".into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: item(
            &format!("github.com/octo/alpha#{n}"),
            "Slow start",
            json!({"repository": "github.com/octo/alpha", "reference": format!("#{n}")}),
        ),
    }
}

/// An offline shell, connected at seq 0 with `agents`, that answers a
/// connection for its tabs when `connected`, with the GitHub plugin loaded;
/// its state.
fn open(cx: &mut TestAppContext, agents: &[&Agent], connected: bool) -> Entity<ShellState> {
    let mut options = ShellOptions {
        actions: vec![Action::feature(PluginsAction::Loaded {
            plugins: vec![github_status()],
            tools: github_tools(),
        })],
        connection_info: connected.then(fake_connection),
        ..Default::default()
    };
    options.model.apply(Action::Snapshot {
        agents: agents.iter().map(|a| (*a).clone()).collect(),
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

fn services(cx: &mut TestAppContext, state: &Entity<ShellState>) -> ShellServices {
    state.read_with(cx, |state, _| state.services().clone())
}

/// A batch that changes every state a feature holds, a repository added,
/// and the plugins loaded again without the tool of the record selected,
/// tells the connection's watchers nothing and each state once at the
/// batch's end: the plugins first, as the record is let go of, then the
/// others in the shell's order; it asks for the hosts' read once, last.
#[gpui_kit::test]
fn a_batch_tells_every_state_once_in_the_shell_s_order(cx: &mut TestAppContext) {
    let state = open(cx, &[], false);
    let s = services(cx, &state);
    state.update(cx, |state, cx| state.select_record(issue(8), cx));
    cx.run_until_parked();
    assert!(
        s.plugins()
            .read_with(cx, |p, _| p.selected_record().is_some()),
        "the record is selected"
    );

    let order = Told::default();
    let _watched = [
        watched(cx, &order, "connection", &s.connection),
        watched(cx, &order, "agents", &s.agents()),
        watched(cx, &order, "intents", &s.intents()),
        watched(cx, &order, "plugins", &s.plugins()),
        watched(cx, &order, "secrets", &s.secrets()),
        watched(cx, &order, "sign_ins", &s.sign_ins()),
        watched(cx, &order, "hosts", &s.hosts()),
        watched(cx, &order, "chats", &s.chats()),
    ];
    let reads = Rc::new(Cell::new(0_u32));
    let _reads = {
        let (order, reads) = (order.clone(), reads.clone());
        cx.update(|cx| {
            cx.subscribe(&s.hosts(), move |_, event: &HostsEvent, _| {
                if matches!(event, HostsEvent::ReadWanted) {
                    reads.set(reads.get() + 1);
                    order.borrow_mut().push("hosts read");
                }
            })
        })
    };
    let batch = vec![
        Action::SignInsLoaded(one_row()),
        event(1, EventKind::AgentCreated(agent("Ada"))),
        Action::RepoHostsLoaded(vec![ready_host(alpha(), "octo")]),
        Action::SecretsLoaded(secrets_of(&["TOKEN"])),
        Action::feature(PluginsAction::Loaded {
            plugins: Vec::new(),
            tools: Vec::new(),
        }),
        Action::IntentsLoaded(vec![intent("one", IntentState::Draft, Phase::Review)]),
        Action::RepoAdded(git_repo(alpha(), "/path/to/alpha")),
    ];
    cx.update(|cx| ShellDispatcher::dispatch_all(&s, batch, None, cx));
    cx.run_until_parked();

    assert_eq!(
        *order.borrow(),
        [
            "plugins",
            "agents",
            "intents",
            "secrets",
            "sign_ins",
            "hosts",
            "hosts read"
        ]
    );
    assert_eq!(reads.get(), 1, "the hosts' read is asked for once");
    assert!(
        s.plugins()
            .read_with(cx, |p, _| p.selected_record().is_none()),
        "the record of a tool no longer listed is let go of"
    );
}

/// The tabs, the active tab and the agent selected, as the shell holds them.
fn tabs_of(
    cx: &mut TestAppContext,
    s: &ShellServices,
) -> (Vec<AgentId>, Option<AgentId>, Option<AgentId>) {
    s.tabs.read_with(cx, |tabs, _| {
        let agents = tabs.tabs().iter().map(|tab| tab.agent()).collect();
        (agents, tabs.active_agent(), tabs.selected())
    })
}

fn batch(cx: &mut TestAppContext, s: &ShellServices, actions: Vec<Action>) {
    cx.update(|cx| ShellDispatcher::dispatch_all(s, actions, None, cx));
    cx.run_until_parked();
}

/// Within one batch the agents and their tabs change action by action: a
/// snapshot without the active tab's agent closes it and makes its
/// neighbour active, a later open reads the agents the snapshot left (an
/// agent it dropped is not opened), and an agent closed by its event leaves
/// its tab and the selection.
#[gpui_kit::test]
fn the_agents_and_their_tabs_change_action_by_action(cx: &mut TestAppContext) {
    let (ada, bea, cy) = (agent("Ada"), agent("Bea"), agent("Cy"));
    let state = open(cx, &[&ada, &bea, &cy], true);
    let s = services(cx, &state);

    batch(
        cx,
        &s,
        vec![Action::OpenTab(ada.id), Action::OpenTab(bea.id)],
    );
    assert_eq!(
        tabs_of(cx, &s),
        (vec![ada.id, bea.id], Some(bea.id), Some(bea.id))
    );

    batch(
        cx,
        &s,
        vec![
            Action::Snapshot {
                agents: vec![ada.clone(), cy.clone()],
                repos: Vec::new(),
                latest_seq: 1,
            },
            Action::OpenTab(bea.id),
        ],
    );
    assert_eq!(
        tabs_of(cx, &s),
        (vec![ada.id], Some(ada.id), None),
        "Bea's tab closed with the snapshot, and Bea is not opened again"
    );

    batch(
        cx,
        &s,
        vec![
            Action::OpenTab(cy.id),
            event(2, EventKind::AgentClosed { agent_id: cy.id }),
            Action::SelectAgent(cy.id),
        ],
    );
    assert_eq!(
        tabs_of(cx, &s),
        (vec![ada.id], Some(ada.id), None),
        "Cy's tab opened, then closed with Cy, who can no longer be selected"
    );
}

/// An open that fails (no connection for the tab) is undone in the same
/// batch: the tab leaves, and the tab active and the agent selected before
/// it come back.
#[gpui_kit::test]
fn a_failed_open_is_undone(cx: &mut TestAppContext) {
    let (ada, bea) = (agent("Ada"), agent("Bea"));
    let state = open(cx, &[&ada, &bea], false);
    let s = services(cx, &state);

    batch(cx, &s, vec![Action::SelectAgent(ada.id)]);
    batch(cx, &s, vec![Action::OpenTab(bea.id)]);
    assert_eq!(tabs_of(cx, &s), (Vec::new(), None, Some(ada.id)));
}

/// The shell's states and the test facade told while `actions` were handed
/// over as the link's pump hands them, by name, each once, in name order.
fn told_by(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
    actions: Vec<Action>,
) -> Vec<&'static str> {
    let s = services(cx, state);
    let order = Told::default();
    let _watched = [
        watched(cx, &order, "agents", &s.agents()),
        watched(cx, &order, "appearance", &s.appearance),
        watched(cx, &order, "chats", &s.chats()),
        watched(cx, &order, "chrome", &s.chrome),
        watched(cx, &order, "connection", &s.connection),
        watched(cx, &order, "facade", state),
        watched(cx, &order, "hosts", &s.hosts()),
        watched(cx, &order, "intents", &s.intents()),
        watched(cx, &order, "meta", &s.meta),
        watched(cx, &order, "plugins", &s.plugins()),
        watched(cx, &order, "secrets", &s.secrets()),
        watched(cx, &order, "sign_ins", &s.sign_ins()),
        watched(cx, &order, "tabs", &s.tabs),
    ];
    let facade = state.downgrade();
    cx.update(|cx| ShellDispatcher::dispatch_all(&s, actions, Some(&facade), cx));
    cx.run_until_parked();
    let mut told = order.borrow().clone();
    told.sort_unstable();
    told.dedup();
    told
}

/// A batch that changes only the tabs and the selection tells the shell's
/// tabs, which hold them, and the facade, not the agents' state; a tab
/// opened or closed also tells the chats, which follow the tabs (a tab's
/// session opens and closes with it).
#[gpui_kit::test]
fn a_batch_of_the_tabs_alone_tells_the_shell_s_tabs(cx: &mut TestAppContext) {
    let (ada, bea) = (agent("Ada"), agent("Bea"));
    let state = open(cx, &[&ada, &bea], true);
    assert_eq!(
        told_by(cx, &state, vec![Action::SelectAgent(ada.id)]),
        ["facade", "tabs"],
        "a selection"
    );
    assert_eq!(
        told_by(cx, &state, vec![Action::OpenTab(bea.id)]),
        ["chats", "facade", "tabs"],
        "a tab opened"
    );
    assert_eq!(
        told_by(cx, &state, vec![Action::CloseTab(CenterTab::Chat(bea.id))]),
        ["chats", "facade", "tabs"],
        "a tab closed"
    );
}

/// A batch that changes only the agents, not their tabs or the selection,
/// tells the agents' state and the facade, not the shell's tabs.
#[gpui_kit::test]
fn a_batch_of_the_agents_alone_tells_the_agents_state(cx: &mut TestAppContext) {
    let ada = agent("Ada");
    let state = open(cx, &[&ada], true);
    let renamed = Agent {
        name: "Ada Two".into(),
        ..ada.clone()
    };
    assert_eq!(
        told_by(cx, &state, vec![event(1, EventKind::AgentUpdated(renamed))]),
        ["agents", "facade"],
        "an agent renamed"
    );
}

/// An open of the tab already active changes nothing the tabs hold, but is
/// told as a change, as before the tabs were the shell's: the shell's tabs
/// and the facade.
#[gpui_kit::test]
fn an_open_of_the_active_tab_is_told_as_a_change(cx: &mut TestAppContext) {
    let ada = agent("Ada");
    let state = open(cx, &[&ada], true);
    let s = services(cx, &state);
    batch(cx, &s, vec![Action::OpenTab(ada.id)]);
    assert_eq!(
        told_by(cx, &state, vec![Action::OpenTab(ada.id)]),
        ["facade", "tabs"],
        "the active tab opened again"
    );
}

/// The shell's tabs are told once at a batch's end, before the features'
/// states: right after the connection, in the agents' first place, which
/// held the tabs before.
#[gpui_kit::test]
fn the_tabs_are_told_before_the_features_states(cx: &mut TestAppContext) {
    let (ada, bea) = (agent("Ada"), agent("Bea"));
    let state = open(cx, &[&ada], true);
    let s = services(cx, &state);
    let order = Told::default();
    let _watched = [
        watched(cx, &order, "tabs", &s.tabs),
        watched(cx, &order, "agents", &s.agents()),
        watched(cx, &order, "intents", &s.intents()),
    ];
    batch(
        cx,
        &s,
        vec![
            Action::IntentsLoaded(vec![intent("one", IntentState::Draft, Phase::Review)]),
            event(1, EventKind::AgentCreated(bea)),
            Action::OpenTab(ada.id),
        ],
    );
    assert_eq!(*order.borrow(), ["tabs", "agents", "intents"]);
}
