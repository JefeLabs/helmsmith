//! Which of the shell's states each kind of the daemon's events reaches,
//! every kind named; the order of events among the shell's other actions in
//! one batch, once the shell is made and while it is being made; the hosts'
//! read a host plugin's update asks for, once at a batch's end; and that
//! nothing is still held once the shell is made.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use chrono::{TimeDelta, Utc};
use common::action_runs::proposed;
use common::chat::message;
use common::hosts::host_plugin_status;
use common::intents::intent;
use common::monitors::{alert, monitor, recovered};
use common::operations::{automatic, call, loaded};
use common::tools::github_status;
use common::ui::{agent, open_shell_options};
use gpui_kit::{Entity, Subscription, TestAppContext};
use helmsmith_desktop_app::accessors::*;
use helmsmith_desktop_app::app::action_runs::ActionRunsAction;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::monitors::MonitorsAction;
use helmsmith_desktop_app::app::operations::OperationsAction;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::shell_state::{
    HostsEvent, ShellDispatcher, ShellServices, ShellState, WorkspaceAgentsEvent,
};
use helmsmith_protocol::agent::{Agent, Role};
use helmsmith_protocol::artifacts::{
    Artifact, ArtifactFile, ArtifactKind, ArtifactSource, MadeBy, Media, Stored,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::ArtifactId;
use helmsmith_protocol::intent::{Intent, IntentState, Phase};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::prompt_operation::CallState;

/// A limits status, made up.
const LIMITS: &str = r#"{
  "at": "2026-11-28T15:04:05Z",
  "machine": {
    "cpu_percent": 12.5,
    "memory": {"available_bytes": 6549825126, "total_bytes": 17179869184},
    "disks": []
  },
  "usage": {
    "day": {"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
            "counted_tokens": 1, "input_tokens": 1, "output_tokens": 1,
            "cache_creation_tokens": 0, "cache_read_tokens": 0,
            "cost_usd": 0.5, "runs": 1},
    "week": {"from": "2026-11-23T05:00:00Z", "to": "2026-11-30T05:00:00Z",
             "counted_tokens": 1, "input_tokens": 1, "output_tokens": 1,
             "cache_creation_tokens": 0, "cache_read_tokens": 0,
             "cost_usd": 0.5, "runs": 1}
  },
  "plan": [],
  "holds": []
}"#;

fn limits() -> LimitsStatus {
    serde_json::from_str(LIMITS).unwrap_or_else(|e| panic!("LIMITS is a status: {e}"))
}

/// An artifact, made up.
fn artifact() -> Artifact {
    Artifact {
        id: ArtifactId::new(),
        kind: ArtifactKind::Design,
        group: None,
        intent: None,
        step: None,
        criterion: None,
        made_by: MadeBy {
            agent: None,
            role: None,
        },
        made_at: Utc::now(),
        title: "Flow list".into(),
        files: vec![ArtifactFile {
            name: "design.md".into(),
            media: Media::Markdown,
            bytes: 12,
            stored: Stored::Data,
        }],
        refused: Vec::new(),
        supersedes: None,
        body: None,
        made_from: ArtifactSource::Route,
        use_: Default::default(),
    }
}

fn event(seq: u64, kind: EventKind) -> Action {
    Action::Event(Event {
        seq,
        at: Utc::now(),
        kind,
    })
}

/// The one agent the seeded shells hold, the same each time.
struct Seed {
    ada: Agent,
    shaped: Intent,
}

impl Seed {
    fn new() -> Self {
        Self {
            ada: agent("Ada"),
            shaped: intent("shaped", IntentState::Draft, Phase::Review),
        }
    }

    /// An offline shell, connected at seq 0, that holds Ada, one intent,
    /// the GitHub plugin, one run, monitor `m1` with alert 1 and the
    /// operations, and its state.
    fn open(&self, cx: &mut TestAppContext) -> Entity<ShellState> {
        let mut options = ShellOptions {
            actions: vec![
                Action::IntentsLoaded(vec![self.shaped.clone()]),
                Action::feature(PluginsAction::Loaded {
                    plugins: vec![github_status()],
                    tools: Vec::new(),
                }),
                Action::feature(ActionRunsAction::Loaded {
                    newest: vec![proposed(1, "i-1")],
                    awaiting: Vec::new(),
                }),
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
        options.model.apply(Action::Snapshot {
            agents: vec![self.ada.clone()],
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

    /// One event of every kind, each changing what the seeded shell holds
    /// where it can.
    fn every_kind(&self) -> Vec<EventKind> {
        let mut renamed = self.ada.clone();
        renamed.name = "Ada Two".into();
        let mut reshaped = self.shaped.clone();
        reshaped.content.title = "Reshaped".into();
        reshaped.updated_at += TimeDelta::seconds(1);
        let mut off = github_status();
        off.enabled = false;
        let mut relabelled = monitor("m1");
        relabelled.label = "Relabelled".into();
        let said = message(self.ada.id, 1, Role::User, "hello");
        vec![
            EventKind::AgentCreated(agent("Bea")),
            EventKind::AgentUpdated(renamed),
            EventKind::AgentClosed {
                agent_id: self.ada.id,
            },
            EventKind::MessageAppended(said.clone()),
            EventKind::MessageUpdated(said),
            EventKind::TurnDelta {
                agent_id: self.ada.id,
                text: "partial".into(),
            },
            EventKind::IntentCreated(intent("fresh", IntentState::Draft, Phase::Review)),
            EventKind::IntentUpdated(reshaped),
            EventKind::PluginUpdated(off.for_event()),
            EventKind::ResourceSynced {
                plugin_id: "github".into(),
                resource: github_status().resources[0].kind.clone(),
                upserted: 1,
                deleted: 0,
                at: Utc::now(),
            },
            EventKind::LimitsUpdated(limits()),
            EventKind::SecretsUpdated {},
            EventKind::SkillPacksUpdated {},
            EventKind::ArtifactAdded(artifact()),
            EventKind::ActionRunUpdated(proposed(2, "i-2")),
            EventKind::ProgramsUpdated {},
            EventKind::AlertRaised(alert(2, "m1")),
            EventKind::AlertRecovered(recovered(alert(1, "m1"))),
            EventKind::MonitorUpdated(relabelled),
            EventKind::SignInsUpdated {},
            EventKind::PromptOperationsUpdated {},
            EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))),
            EventKind::FlowsChanged {},
            EventKind::FlowRunUpdated {
                run: Box::new(flow_run()),
            },
            EventKind::RoutinesChanged {},
            EventKind::RoutineRunUpdated(Box::new(routine_run())),
            EventKind::QueueGroupsUpdated {},
        ]
    }
}

/// A routine's due time that was recorded and not run.
fn routine_run() -> helmsmith_protocol::routine::RoutineRun {
    use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState, StartedBy};
    RoutineRun {
        id: helmsmith_protocol::ids::RoutineRunId::new(),
        routine_id: helmsmith_protocol::ids::RoutineId::new(),
        label: "Start of day".into(),
        flow_type: helmsmith_protocol::intent::FlowTypeName::Solo,
        started_by: StartedBy::Schedule,
        automatic: true,
        state: RunState::NotRun,
        due_at: Some(Utc::now()),
        started_at: None,
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: Some(RunReason::RunsNotBuilt),
        reason: Some(RunReason::RunsNotBuilt.sentence().into()),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    }
}

/// A run with nothing done yet.
fn flow_run() -> helmsmith_protocol::flow_run::FlowRun {
    helmsmith_protocol::flow_run::FlowRun {
        id: helmsmith_protocol::ids::FlowRunId::new(),
        intent_id: helmsmith_protocol::ids::IntentId::new(),
        goal_id: None,
        flow_id: "demo".into(),
        revision: "r1".into(),
        state: helmsmith_protocol::flow_run::RunState::Running,
        started_at: Utc::now(),
        ended_at: None,
        branch: None,
        steps: Vec::new(),
        needs_you: Vec::new(),
        output: None,
        failure: None,
        executions: 1,
        copies: Vec::new(),
        nodes: None,
    }
}

/// The states each kind reaches in the seeded shell, as the link's pump
/// hands it over: every kind is named, so a new one must be placed here.
fn expected(kind: &EventKind) -> &'static [&'static str] {
    const AGENTS: &[&str] = &["agents", "facade"];
    const INTENTS: &[&str] = &["facade", "intents"];
    const PLUGINS: &[&str] = &["facade", "plugins"];
    const ROUTINES: &[&str] = &["facade", "routines"];
    const NONE: &[&str] = &[];
    match kind {
        EventKind::AgentCreated(_) | EventKind::AgentUpdated(_) | EventKind::AgentClosed { .. } => {
            AGENTS
        }
        // The agents' state passes it on to the chats', and changes nothing
        // of its own.
        EventKind::MessageAppended(_) => &["message passed on"],
        EventKind::MessageUpdated(_) | EventKind::TurnDelta { .. } => NONE,
        EventKind::IntentCreated(_) | EventKind::IntentUpdated(_) | EventKind::LimitsUpdated(_) => {
            INTENTS
        }
        EventKind::PluginUpdated(_)
        | EventKind::ResourceSynced { .. }
        | EventKind::ActionRunUpdated(_)
        | EventKind::AlertRaised(_)
        | EventKind::AlertRecovered(_)
        | EventKind::MonitorUpdated(_)
        | EventKind::PromptOperationsUpdated {}
        | EventKind::OperationCallUpdated(_) => PLUGINS,
        // The flows' own state alone of the features', and the facade, as
        // for every state that follows events.
        EventKind::FlowsChanged {} => &["facade", "flows"],
        EventKind::SecretsUpdated {}
        | EventKind::SkillPacksUpdated {}
        | EventKind::ArtifactAdded(_)
        | EventKind::ProgramsUpdated {}
        | EventKind::SignInsUpdated {}
        | EventKind::FlowRunUpdated { .. }
        | EventKind::QueueGroupsUpdated {} => NONE,
        EventKind::RoutinesChanged {} | EventKind::RoutineRunUpdated(_) => ROUTINES,
    }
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

fn services(cx: &mut TestAppContext, state: &Entity<ShellState>) -> ShellServices {
    state.read_with(cx, |state, _| state.services().clone())
}

/// Counts the hosts' reads asked for, for as long as the subscription is
/// kept.
fn reads_wanted(
    cx: &mut TestAppContext,
    services: &ShellServices,
) -> (Rc<Cell<u32>>, Subscription) {
    let seen = Rc::new(Cell::new(0));
    let counter = seen.clone();
    let subscription = cx.update(|cx| {
        cx.subscribe(&services.hosts(), move |_, event: &HostsEvent, _| {
            if matches!(event, HostsEvent::ReadWanted) {
                counter.set(counter.get() + 1);
            }
        })
    });
    (seen, subscription)
}

/// The states `action` tells, handed over as the link's pump does, and
/// "hosts read" when it asks for the hosts' read.
fn told_by(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
    action: Action,
) -> Vec<&'static str> {
    let s = services(cx, state);
    let watched = [
        ("agents", counted(cx, &s.agents())),
        ("appearance", counted(cx, &s.appearance)),
        ("chats", counted(cx, &s.chats())),
        ("chrome", counted(cx, &s.chrome)),
        ("connection", counted(cx, &s.connection)),
        ("facade", counted(cx, state)),
        ("flows", counted(cx, &s.flows())),
        ("hosts", counted(cx, &s.hosts())),
        ("intents", counted(cx, &s.intents())),
        ("meta", counted(cx, &s.meta)),
        ("plugins", counted(cx, &s.plugins())),
        ("routines", counted(cx, &s.routines())),
        ("secrets", counted(cx, &s.secrets())),
        ("sign_ins", counted(cx, &s.sign_ins())),
    ];
    let (wanted, _wanted) = reads_wanted(cx, &s);
    let passed = Rc::new(Cell::new(0));
    let counter = passed.clone();
    let _passed = cx.update(|cx| {
        cx.subscribe(&s.agents(), move |_, event: &WorkspaceAgentsEvent, _| {
            if matches!(event, WorkspaceAgentsEvent::MessageAppended(_)) {
                counter.set(counter.get() + 1);
            }
        })
    });
    cx.update(|cx| ShellDispatcher::dispatch(&s, action, cx));
    let mut told: Vec<&'static str> = watched
        .iter()
        .filter(|(_, (seen, _))| seen.get() > 0)
        .map(|(name, _)| *name)
        .collect();
    if wanted.get() > 0 {
        told.push("hosts read");
    }
    if passed.get() > 0 {
        told.push("message passed on");
    }
    told
}

#[gpui_kit::test]
fn every_kind_of_event_reaches_the_states_it_did(cx: &mut TestAppContext) {
    let seed = Seed::new();
    let kinds = seed.every_kind();
    let named: BTreeSet<&str> = kinds.iter().map(EventKind::type_name).collect();
    assert_eq!(named, EventKind::TYPES.into_iter().collect(), "every kind");
    let mut seen = BTreeMap::new();
    let mut want = BTreeMap::new();
    for kind in kinds {
        let state = seed.open(cx);
        want.insert(kind.type_name(), expected(&kind).to_vec());
        seen.insert(kind.type_name(), told_by(cx, &state, event(1, kind)));
    }
    assert_eq!(seen, want);
}

/// An offline shell, connected at seq 0, and its services.
fn open_plain(cx: &mut TestAppContext) -> ShellServices {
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
    shell.read_with(cx, |shell, _| shell.services().clone())
}

fn batch(cx: &mut TestAppContext, services: &ShellServices, actions: Vec<Action>) {
    cx.update(|cx| ShellDispatcher::dispatch_all(services, actions, None, cx));
}

fn slugs(cx: &mut TestAppContext, services: &ShellServices) -> Vec<String> {
    services.intents().read_with(cx, |intents, _| {
        intents
            .intent_list()
            .iter()
            .map(|i| i.slug.clone())
            .collect()
    })
}

fn agent_names(cx: &mut TestAppContext, services: &ShellServices) -> Vec<String> {
    services.agents().read_with(cx, |agents, _| {
        agents
            .open_agents()
            .iter()
            .map(|a| a.name.clone())
            .collect()
    })
}

fn intent_event(seq: u64, slug: &str) -> Action {
    event(
        seq,
        EventKind::IntentUpdated(intent(slug, IntentState::Draft, Phase::Review)),
    )
}

#[gpui_kit::test]
fn an_intents_load_and_an_intent_s_event_in_one_batch_keep_their_order(cx: &mut TestAppContext) {
    let services = open_plain(cx);
    batch(
        cx,
        &services,
        vec![
            Action::IntentsLoaded(Vec::new()),
            intent_event(1, "after-the-load"),
        ],
    );
    assert_eq!(slugs(cx, &services), ["after-the-load"]);
    batch(
        cx,
        &services,
        vec![
            intent_event(2, "before-the-load"),
            Action::IntentsLoaded(Vec::new()),
        ],
    );
    assert!(slugs(cx, &services).is_empty(), "the load came last");
}

#[gpui_kit::test]
fn a_snapshot_and_an_agent_s_event_in_one_batch_keep_their_order(cx: &mut TestAppContext) {
    let services = open_plain(cx);
    let snapshot = |latest_seq| Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq,
    };
    batch(
        cx,
        &services,
        vec![
            snapshot(0),
            event(1, EventKind::AgentCreated(agent("After"))),
        ],
    );
    assert_eq!(agent_names(cx, &services), ["After"]);
    batch(
        cx,
        &services,
        vec![
            event(2, EventKind::AgentCreated(agent("Before"))),
            snapshot(2),
        ],
    );
    assert!(
        agent_names(cx, &services).is_empty(),
        "the snapshot came last"
    );
}

#[gpui_kit::test]
fn a_host_plugin_s_updates_ask_for_one_hosts_read_at_the_batch_s_end(cx: &mut TestAppContext) {
    let services = open_plain(cx);
    batch(
        cx,
        &services,
        vec![Action::feature(PluginsAction::Loaded {
            plugins: vec![host_plugin_status()],
            tools: Vec::new(),
        })],
    );
    let order = Rc::new(RefCell::new(Vec::new()));
    let told = order.clone();
    let _plugins = cx.update(|cx| {
        cx.observe(&services.plugins(), move |_, _| {
            told.borrow_mut().push("plugins")
        })
    });
    let asked = order.clone();
    let _hosts = cx.update(|cx| {
        cx.subscribe(&services.hosts(), move |_, event: &HostsEvent, _| {
            if matches!(event, HostsEvent::ReadWanted) {
                asked.borrow_mut().push("hosts read");
            }
        })
    });
    let mut off = host_plugin_status();
    off.enabled = false;
    batch(
        cx,
        &services,
        vec![
            event(1, EventKind::PluginUpdated(off.for_event())),
            event(
                2,
                EventKind::PluginUpdated(host_plugin_status().for_event()),
            ),
        ],
    );
    assert_eq!(*order.borrow(), ["plugins", "hosts read"]);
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
fn a_shell_s_first_snapshot_and_event_keep_their_order_for_the_seq_rule(cx: &mut TestAppContext) {
    let snapshot = || Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 5,
    };
    let services = started_with(cx, vec![intent_event(3, "before"), snapshot()]);
    assert_eq!(slugs(cx, &services), ["before"], "seq 3 came first");
    let services = started_with(cx, vec![snapshot(), intent_event(3, "after")]);
    assert!(slugs(cx, &services).is_empty(), "seq 3 came after seq 5");
}

#[gpui_kit::test]
fn nothing_is_held_once_the_shell_is_made(cx: &mut TestAppContext) {
    let services = started_with(
        cx,
        vec![
            Action::feature(MonitorsAction::Loaded {
                monitors: vec![monitor("m1")],
                alerts: Vec::new(),
                capped: false,
            }),
            intent_event(1, "first"),
            event(2, EventKind::AgentCreated(agent("First"))),
        ],
    );
    batch(
        cx,
        &services,
        vec![
            event(3, EventKind::AlertRaised(alert(1, "m1"))),
            intent_event(4, "second"),
            event(5, EventKind::AgentCreated(agent("Second"))),
        ],
    );
    let alerts = services
        .plugins()
        .read_with(cx, |p, _| p.monitors().alerts().len());
    assert_eq!(alerts, 1, "the alert was applied at once");
    assert_eq!(slugs(cx, &services), ["first", "second"]);
    assert_eq!(agent_names(cx, &services), ["First", "Second"]);
}
