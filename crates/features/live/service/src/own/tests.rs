//! The daemon's own sources, with fake inputs, a counting stand-in probe and
//! a small bus, on a paused clock. No socket.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::probe::{MachineProbe, ScriptedProbe};
use helmsmith_kernel::store::fixtures;
use helmsmith_protocol::agent::{Agent, AgentCopy, AgentState, ChatMessage};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{IntentId, RepoId};
use helmsmith_protocol::intent::{Intent, IntentState};
use helmsmith_protocol::limits::{DiskReading, LimitsStatus, MemoryReading};
use helmsmith_protocol::live::{LiveFieldType, Shape};
use helmsmith_protocol::references::{Reference, ReferenceAt, ReferenceKind};
use helmsmith_protocol::skill_packs::RoleName;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use super::activity::LAG_TEXT;
use super::{
    activity_of, own_sources, ActivityKind, InputError, RuntimeInputs, Seen, ACTIVITY_ID,
    AGENTS_RETRY, AGENT_ID, RUNTIME_HISTORY, RUNTIME_ID,
};
use crate::source::{Feed, FeedSender, FeedState, FeedUpdate, Numbered, Point, Source};

const GIB: u64 = 1024 * 1024 * 1024;
/// What no frame may ever carry: a path and a secret.
const POISON: &str = "/Users/someone/secret-folder sk-test-0123456789";

/// Answers that a test sets; `None` is a read that fails.
#[derive(Default)]
struct FakeInputs {
    agents: Mutex<Option<Vec<Agent>>>,
    queued: Mutex<Option<Vec<IntentId>>>,
    limits: Mutex<Option<LimitsStatus>>,
    limits_reads: AtomicUsize,
}

impl FakeInputs {
    fn with(agents: Vec<Agent>, queued: Vec<IntentId>) -> Arc<FakeInputs> {
        let inputs = FakeInputs::default();
        *inputs.agents.lock().unwrap_or_else(|e| panic!("{e}")) = Some(agents);
        *inputs.queued.lock().unwrap_or_else(|e| panic!("{e}")) = Some(queued);
        Arc::new(inputs)
    }
}

#[async_trait]
impl RuntimeInputs for FakeInputs {
    async fn open_agents(&self) -> Result<Vec<Agent>, InputError> {
        self.agents
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .clone()
            .ok_or(InputError("the agents cannot be read"))
    }

    async fn queued(&self) -> Result<Vec<IntentId>, InputError> {
        self.queued
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .clone()
            .ok_or(InputError("the queue cannot be read"))
    }

    async fn limits(&self) -> Option<LimitsStatus> {
        self.limits_reads.fetch_add(1, Ordering::SeqCst);
        self.limits.lock().unwrap_or_else(|e| panic!("{e}")).clone()
    }
}

/// The stand-in probe, counting its CPU reads.
struct CountingProbe {
    inner: ScriptedProbe,
    cpu_reads: AtomicUsize,
}

impl MachineProbe for CountingProbe {
    fn cpu_percent(&self) -> Option<f32> {
        self.cpu_reads.fetch_add(1, Ordering::SeqCst);
        self.inner.cpu_percent()
    }

    fn memory(&self) -> Option<MemoryReading> {
        self.inner.memory()
    }

    fn disk(&self, path: &Path) -> Option<DiskReading> {
        self.inner.disk(path)
    }
}

fn probe() -> Arc<CountingProbe> {
    let inner = ScriptedProbe::default();
    inner.set_cpu(Some(12.5));
    inner.set_memory(Some(MemoryReading {
        available_bytes: 4 * GIB,
        total_bytes: 16 * GIB,
    }));
    Arc::new(CountingProbe {
        inner,
        cpu_reads: AtomicUsize::new(0),
    })
}

/// The source of `id` among the own sources.
fn source(
    id: &str,
    inputs: Arc<FakeInputs>,
    bus: &EventBus,
    probe: Arc<CountingProbe>,
) -> Arc<dyn Source> {
    own_sources(inputs, bus.clone(), probe)
        .into_iter()
        .find(|s| s.declaration().id == id)
        .unwrap_or_else(|| panic!("none"))
}

struct Running {
    feed: Arc<Feed>,
    updates: broadcast::Receiver<Numbered>,
    stop: CancellationToken,
}

impl Running {
    fn state(&self) -> FeedState {
        self.feed.snapshot().0
    }

    fn points(&self) -> VecDeque<Point> {
        match self.state() {
            FeedState::Points(points) => points,
            other => panic!("not points: {other:?}"),
        }
    }

    fn last(&self) -> Point {
        self.points()
            .back()
            .cloned()
            .unwrap_or_else(|| panic!("none"))
    }

    /// The updates sent since the last call.
    fn updates(&mut self) -> Vec<FeedUpdate> {
        let mut got = Vec::new();
        loop {
            match self.updates.try_recv() {
                Ok(numbered) => got.push(numbered.update),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(_) => return got,
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn run(source: Arc<dyn Source>) -> Running {
    let empty = match source.declaration().shape {
        Shape::Rows => FeedState::rows(),
        Shape::Points => FeedState::points(),
        Shape::Entries => FeedState::entries(),
    };
    let feed = Feed::new(empty, 4096, source.points_kept());
    let updates = feed.subscribe();
    let stop = CancellationToken::new();
    let out = FeedSender::new(feed.clone());
    {
        let stop = stop.clone();
        tokio::spawn(async move { source.run(out, stop).await });
    }
    Running {
        feed,
        updates,
        stop,
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(10)).await;
}

/// The position of a runtime field.
fn at(key: &str) -> usize {
    let decl = own_sources(FakeInputs::with(vec![], vec![]), EventBus::new(4), probe())
        .remove(0)
        .declaration();
    decl.fields
        .iter()
        .position(|f| f.key == key)
        .unwrap_or_else(|| panic!("none"))
}

fn agent(name: &str, state: AgentState) -> Agent {
    let mut a = fixtures::agent(RepoId::new(), name);
    a.state = state;
    a
}

fn intent(state: IntentState) -> Intent {
    let mut i = fixtures::intent(RepoId::new(), "fix-zoom");
    i.state = state;
    i.content.title = "Fix the zoom".into();
    i
}

/// A limits status with `holds` CPU holds, the day's and the week's counted
/// tokens, and the home's free bytes.
fn limits(holds: usize, day: u64, week: u64, home_free: u64) -> LimitsStatus {
    let hold = json!({"kind": "cpu", "percent": 91.3, "max_percent": 85});
    let period = |tokens: u64| {
        json!({"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
               "counted_tokens": tokens, "input_tokens": 0, "output_tokens": 0,
               "cache_creation_tokens": 0, "cache_read_tokens": 0, "cost_usd": null, "runs": 0})
    };
    serde_json::from_value(json!({
        "at": "2026-11-28T15:04:05Z",
        "machine": {"cpu_percent": 50.0, "memory": null,
                    "disks": [{"repo_id": null, "available_bytes": home_free, "total_bytes": 1000 * GIB}]},
        "usage": {"day": period(day), "week": period(week)},
        "plan": [],
        "holds": vec![hold; holds],
        "plan_notes": []
    }))
    .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_own_sources_are_declared_in_the_catalog_s_order() {
    let sources = own_sources(FakeInputs::with(vec![], vec![]), EventBus::new(4), probe());
    let decls: Vec<_> = sources.iter().map(|s| s.declaration()).collect();
    let ids: Vec<&str> = decls.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, vec![RUNTIME_ID, AGENT_ID, ACTIVITY_ID]);
    assert_eq!(decls[0].fields.len(), 16);
    assert_eq!(decls[0].fields[4].key, "agents_idle");
    assert_eq!(decls[0].fields[11].key, "agents_dead");
    assert_eq!(decls[0].fields[11].label, "Agents: dead");
    assert_eq!(decls[0].rate, 1);
    let agent_fields: Vec<&str> = decls[1].fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(
        agent_fields,
        vec![
            "name",
            "state",
            "program",
            "isolation",
            "repository",
            "branch",
            "intent",
            "created_at"
        ]
    );
    assert_eq!(decls[1].fields[6].kind, LiveFieldType::Ref);
    assert_eq!(decls[1].fields[1].values[0].value, "idle");
    assert_eq!(decls[1].key.as_deref(), Some("id"));
    let kinds: Vec<&str> = decls[2].fields[0]
        .values
        .iter()
        .map(|v| v.value.as_str())
        .collect();
    assert_eq!(
        kinds,
        vec!["agent", "intent", "alert", "action", "flow", "limits", "routine"]
    );
    assert_eq!(sources[0].points_kept(), RUNTIME_HISTORY);
}

#[tokio::test(start_paused = true)]
async fn the_runtime_feed_gives_one_point_a_second_from_its_own_probe() {
    let bus = EventBus::new(64);
    let probe = probe();
    let running = run(source(
        RUNTIME_ID,
        FakeInputs::with(vec![], vec![]),
        &bus,
        probe.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let points = running.points();
    assert_eq!(points.len(), 3);
    for p in &points {
        assert_eq!(p.values[at("cpu")], Some(12.5));
        assert_eq!(p.values[at("memory_used")], Some(75.0));
        assert_eq!(p.values[at("memory_free")], Some((4 * GIB) as f64));
    }
    assert_eq!(probe.cpu_reads.load(Ordering::SeqCst), 3);
}

#[tokio::test(start_paused = true)]
async fn agents_by_state_follow_the_bus() {
    let bus = EventBus::new(64);
    let first = agent("Mercury", AgentState::Idle);
    let second = agent("Venus", AgentState::Working);
    let inputs = FakeInputs::with(vec![first.clone(), second.clone()], vec![]);
    let running = run(source(RUNTIME_ID, inputs, &bus, probe()));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let p = running.last();
    assert_eq!(p.values[at("agents_idle")], Some(1.0));
    assert_eq!(p.values[at("agents_working")], Some(1.0));
    assert_eq!(p.values[at("agents_blocked")], Some(0.0));
    let mut blocked = first.clone();
    blocked.state = AgentState::Blocked;
    bus.publish(EventKind::AgentUpdated(blocked));
    bus.publish(EventKind::AgentCreated(agent("Earth", AgentState::Idle)));
    bus.publish(EventKind::AgentClosed {
        agent_id: second.id,
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let p = running.last();
    assert_eq!(p.values[at("agents_idle")], Some(1.0));
    assert_eq!(p.values[at("agents_working")], Some(0.0));
    assert_eq!(p.values[at("agents_blocked")], Some(1.0));
}

#[tokio::test(start_paused = true)]
async fn queued_follows_the_intents_events() {
    let bus = EventBus::new(64);
    let waiting = intent(IntentState::Queued);
    let running = run(source(
        RUNTIME_ID,
        FakeInputs::with(vec![], vec![waiting.id]),
        &bus,
        probe(),
    ));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(running.last().values[at("queued")], Some(1.0));
    let mut sent = waiting.clone();
    sent.state = IntentState::Sent;
    bus.publish(EventKind::IntentUpdated(sent));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(running.last().values[at("queued")], Some(0.0));
}

#[tokio::test(start_paused = true)]
async fn holds_and_tokens_follow_limits_updated() {
    let bus = EventBus::new(64);
    let inputs = FakeInputs::with(vec![], vec![]);
    *inputs.limits.lock().unwrap() = Some(limits(1, 10, 20, 7 * GIB));
    let running = run(source(RUNTIME_ID, inputs, &bus, probe()));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let p = running.last();
    assert_eq!(p.values[at("holds")], Some(1.0));
    assert_eq!(p.values[at("disk_free")], Some((7 * GIB) as f64));
    bus.publish(EventKind::LimitsUpdated(limits(2, 500, 900, GIB)));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let p = running.last();
    assert_eq!(p.values[at("holds")], Some(2.0));
    assert_eq!(p.values[at("tokens_day")], Some(500.0));
    assert_eq!(p.values[at("tokens_week")], Some(900.0));
    // The disk comes from the limits read every 30 s, not from the event.
    assert_eq!(p.values[at("disk_free")], Some((7 * GIB) as f64));
}

#[tokio::test(start_paused = true)]
async fn a_figure_that_cannot_be_read_is_null_and_the_feed_goes_on() {
    let bus = EventBus::new(64);
    let inputs = FakeInputs::with(vec![], vec![]);
    *inputs.queued.lock().unwrap() = None;
    let running = run(source(RUNTIME_ID, inputs, &bus, probe()));
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let points = running.points();
    assert_eq!(points.len(), 2);
    for key in ["holds", "tokens_day", "tokens_week", "disk_free", "queued"] {
        assert_eq!(points[1].values[at(key)], None, "{key}");
    }
    assert_eq!(points[1].values[at("cpu")], Some(12.5));
    assert_eq!(points[1].values[at("agents_idle")], Some(0.0));
}

#[tokio::test(start_paused = true)]
async fn the_runtime_feed_reads_the_limits_every_thirty_seconds_only() {
    let bus = EventBus::new(64);
    let inputs = FakeInputs::with(vec![], vec![]);
    let _running = run(source(RUNTIME_ID, inputs.clone(), &bus, probe()));
    bus.publish(EventKind::LimitsUpdated(limits(1, 1, 1, 1)));
    tokio::time::sleep(Duration::from_millis(120_500)).await;
    assert_eq!(inputs.limits_reads.load(Ordering::SeqCst), 5);
}

#[tokio::test(start_paused = true)]
async fn the_runtime_history_keeps_the_last_hour() {
    let bus = EventBus::new(64);
    let running = run(source(
        RUNTIME_ID,
        FakeInputs::with(vec![], vec![]),
        &bus,
        probe(),
    ));
    tokio::time::sleep(Duration::from_millis(3_700_500)).await;
    assert_eq!(running.points().len(), RUNTIME_HISTORY);
}

#[tokio::test(start_paused = true)]
async fn the_agent_feed_reads_the_agents_and_follows_the_bus() {
    let bus = EventBus::new(64);
    let mut mercury = agent("Mercury", AgentState::Working);
    mercury.working_copies = vec![AgentCopy {
        repo_id: mercury.repo_id,
        name: "shop-web".into(),
        branch: Some("agent/mercury".into()),
        base: Some("main".into()),
    }];
    let mut running = run(source(
        AGENT_ID,
        FakeInputs::with(vec![mercury.clone()], vec![]),
        &bus,
        probe(),
    ));
    settle().await;
    let FeedState::Rows(rows) = running.state() else {
        panic!("not rows");
    };
    let row = &rows[&mercury.id.to_string()];
    assert_eq!(row[1], json!("Mercury"));
    assert_eq!(row[2], json!("working"));
    assert_eq!(row[3], json!("claude_code"));
    assert_eq!(row[4], json!("worktree"));
    assert_eq!(row[5], json!("shop-web"));
    assert_eq!(row[6], json!("agent/Mercury"));
    assert_eq!(row[8], serde_json::to_value(mercury.created_at).unwrap());
    assert!(row
        .iter()
        .all(|v| !v.as_str().is_some_and(|s| s.starts_with('/'))));
    running.updates();
    bus.publish(EventKind::AgentClosed {
        agent_id: mercury.id,
    });
    settle().await;
    assert_eq!(
        running.updates(),
        vec![FeedUpdate::Remove(vec![mercury.id.to_string()])]
    );
}

#[tokio::test(start_paused = true)]
async fn a_closed_agent_s_late_update_does_not_bring_it_back() {
    let bus = EventBus::new(64);
    let mercury = agent("Mercury", AgentState::Working);
    let inputs = FakeInputs::with(vec![mercury.clone()], vec![]);
    let mut rows = run(source(AGENT_ID, inputs.clone(), &bus, probe()));
    let figures = run(source(RUNTIME_ID, inputs, &bus, probe()));
    settle().await;
    rows.updates();
    bus.publish(EventKind::AgentClosed {
        agent_id: mercury.id,
    });
    let mut late = mercury.clone();
    late.state = AgentState::Idle;
    late.closed_at = Some(late.created_at);
    bus.publish(EventKind::AgentUpdated(late));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let FeedState::Rows(held) = rows.state() else {
        panic!("not rows");
    };
    assert!(held.is_empty(), "{held:?}");
    assert!(rows
        .updates()
        .iter()
        .all(|u| matches!(u, FeedUpdate::Remove(_))));
    let p = figures.last();
    assert_eq!(p.values[at("agents_idle")], Some(0.0));
    assert_eq!(p.values[at("agents_working")], Some(0.0));
}

#[tokio::test(start_paused = true)]
async fn an_agents_list_that_fails_pauses_and_comes_back_with_a_reset() {
    let bus = EventBus::new(64);
    let inputs = FakeInputs::with(vec![], vec![]);
    *inputs.agents.lock().unwrap() = None;
    let mut running = run(source(AGENT_ID, inputs.clone(), &bus, probe()));
    settle().await;
    assert_eq!(running.updates(), vec![FeedUpdate::Paused]);
    *inputs.agents.lock().unwrap() = Some(vec![agent("Mercury", AgentState::Idle)]);
    tokio::time::sleep(AGENTS_RETRY).await;
    settle().await;
    assert_eq!(running.updates(), vec![FeedUpdate::Replaced]);
    let FeedState::Rows(rows) = running.state() else {
        panic!("not rows");
    };
    assert_eq!(rows.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_agent_name_with_control_characters_is_sent_clean() {
    let bus = EventBus::new(64);
    let name = "\u{1b}[31m".repeat(200);
    let odd = agent(&name, AgentState::Idle);
    let running = run(source(
        AGENT_ID,
        FakeInputs::with(vec![odd.clone()], vec![]),
        &bus,
        probe(),
    ));
    settle().await;
    let FeedState::Rows(rows) = running.state() else {
        panic!("not rows");
    };
    let sent = rows[&odd.id.to_string()][1].as_str().unwrap().to_string();
    assert!(sent.chars().count() <= 256);
    assert!(!sent.chars().any(char::is_control), "{sent:?}");
    assert!(sent.contains("[31m"));
}

fn sentence(kind: &EventKind, seen: &mut Seen) -> Option<(ActivityKind, String, String)> {
    activity_of(kind, seen)
}

#[test]
fn the_activity_feed_writes_the_sentences() {
    let mut seen = Seen::default();
    let mercury = agent("Mercury", AgentState::Working);
    let said = |k: ActivityKind, s: &str, t: &str| Some((k, s.to_string(), t.to_string()));
    assert_eq!(
        sentence(&EventKind::AgentCreated(mercury.clone()), &mut seen),
        said(ActivityKind::Agent, "Mercury", "Mercury started")
    );
    assert_eq!(
        sentence(&EventKind::AgentUpdated(mercury.clone()), &mut seen),
        None
    );
    let mut waiting = mercury.clone();
    waiting.state = AgentState::Waiting;
    assert_eq!(
        sentence(&EventKind::AgentUpdated(waiting), &mut seen),
        said(ActivityKind::Agent, "Mercury", "Mercury is waiting")
    );
    assert_eq!(
        sentence(
            &EventKind::AgentClosed {
                agent_id: mercury.id
            },
            &mut seen
        ),
        said(ActivityKind::Agent, "Mercury", "Mercury closed")
    );
    assert_eq!(
        sentence(
            &EventKind::AgentClosed {
                agent_id: mercury.id
            },
            &mut seen
        ),
        None
    );
    let queued = intent(IntentState::Queued);
    assert_eq!(
        sentence(&EventKind::IntentCreated(queued.clone()), &mut seen),
        said(
            ActivityKind::Intent,
            "Fix the zoom",
            "New intent: Fix the zoom"
        )
    );
    let mut sent = queued.clone();
    sent.state = IntentState::Sent;
    assert_eq!(
        sentence(&EventKind::IntentUpdated(sent), &mut seen),
        said(ActivityKind::Intent, "Fix the zoom", "Fix the zoom is sent")
    );
    let alert: helmsmith_protocol::monitor::Alert = serde_json::from_str(ALERT_JSON).unwrap();
    assert_eq!(
        sentence(&EventKind::AlertRaised(alert.clone()), &mut seen),
        said(
            ActivityKind::Alert,
            "Add a checkout page",
            "Alert raised: Add a checkout page"
        )
    );
    assert_eq!(
        sentence(&EventKind::AlertRecovered(alert), &mut seen),
        said(
            ActivityKind::Alert,
            "Add a checkout page",
            "Alert recovered: Add a checkout page"
        )
    );
    // The first count is only recorded.
    assert_eq!(
        sentence(&EventKind::LimitsUpdated(limits(1, 0, 0, 0)), &mut seen),
        None
    );
    assert_eq!(
        sentence(&EventKind::LimitsUpdated(limits(2, 0, 0, 0)), &mut seen),
        said(ActivityKind::Limits, "Limits", "Holds on: 2")
    );
    assert_eq!(
        sentence(&EventKind::LimitsUpdated(limits(2, 9, 9, 0)), &mut seen),
        None
    );
    assert_eq!(sentence(&EventKind::FlowsChanged {}, &mut seen), None);
}

/// `json` with `key`'s string at `path` set to [`POISON`].
fn poisoned(json: &str, paths: &[&[&str]]) -> Value {
    let mut value: Value = serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}"));
    for path in paths {
        let mut at = &mut value;
        for key in *path {
            at = &mut at[*key];
        }
        *at = json!(POISON);
    }
    value
}

fn of<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("{e}"))
}

/// One event of every kind, with [`POISON`] in every string the sentences
/// never quote, and clean values in those they do.
fn every_kind_poisoned() -> Vec<EventKind> {
    let agent: Agent = of(poisoned(AGENT_JSON, &[&["worktree_path"]]));
    let mut blocked = agent.clone();
    blocked.state = AgentState::Blocked;
    let mut intent = poisoned(
        INTENT_JSON,
        &[&["seed", "text"], &["content", "current_behavior"]],
    );
    intent["origin"] = json!({"routine": {
        "run_id": "5e1b7c3a-2d4f-4a86-9b0e-1c3d5f7a9b24",
        "routine_id": "8a2c4e6f-0b1d-4c3e-a5f7-9b1d3f5a7c96",
        "label": POISON, "automatic": true,
        "records": [{"plugin_id": "github", "resource": "pulls", "id": POISON}],
        "record_count": 1, "model": POISON
    }});
    let mut intent: Intent = of(intent);
    // What an intent carries for coordinated work, poisoned too.
    intent.references = vec![Reference {
        kind: ReferenceKind::Design,
        at: ReferenceAt::Repo {
            repo_id: intent.repo_id,
            path: POISON.into(),
            commit: None,
        },
        anchor: Some(POISON.into()),
        label: Some(POISON.into()),
    }];
    intent.skills = vec![format!("{POISON}:skill")];
    intent.role = RoleName::new("reviewer");
    let mut queued = intent.clone();
    queued.state = IntentState::Queued;
    let message: ChatMessage = of(json!({
        "id": "9c3f5a17-2e8d-4b61-a4f0-3d7e1b6c8a92", "agent_id": agent.id, "seq": 3,
        "role": "assistant", "text": POISON, "created_at": "2026-11-24T09:30:00Z",
        "mode": null, "kind": null, "part": null, "open": false, "rev": 0, "updated_at": null
    }));
    let flow_run = poisoned(FLOW_RUN_JSON, &[&["output"], &["failure"], &["branch"]]);
    vec![
        EventKind::AgentCreated(agent.clone()),
        EventKind::AgentUpdated(blocked),
        EventKind::MessageAppended(message.clone()),
        EventKind::MessageUpdated(message),
        EventKind::TurnDelta {
            agent_id: agent.id,
            text: POISON.into(),
        },
        EventKind::IntentCreated(intent),
        EventKind::IntentUpdated(queued),
        EventKind::PluginUpdated(of(poisoned(PLUGIN_JSON, &[&["state", "message"]]))),
        EventKind::ResourceSynced {
            plugin_id: "github".into(),
            resource: POISON.into(),
            upserted: 1,
            deleted: 0,
            at: agent.created_at,
        },
        EventKind::LimitsUpdated(of(
            serde_json::from_str(LIMITS_JSON).unwrap_or_else(|e| panic!("{e}"))
        )),
        EventKind::SecretsUpdated {},
        EventKind::ActionRunUpdated(of(poisoned(ACTION_RUN_JSON, &[&["outcome", "message"]]))),
        EventKind::ProgramsUpdated {},
        EventKind::AlertRaised(of(
            serde_json::from_str(ALERT_JSON).unwrap_or_else(|e| panic!("{e}"))
        )),
        EventKind::AlertRecovered(of(
            serde_json::from_str(ALERT_JSON).unwrap_or_else(|e| panic!("{e}"))
        )),
        EventKind::MonitorUpdated(of(
            serde_json::from_str(MONITOR_JSON).unwrap_or_else(|e| panic!("{e}"))
        )),
        EventKind::SignInsUpdated {},
        EventKind::SkillPacksUpdated {},
        EventKind::ArtifactAdded(of(json!({
            "id": "0b7e5c2a-3d41-4f8e-a6b9-2c1d0e9f8a77", "kind": "design", "group": null,
            "intent": null, "step": POISON, "criterion": null, "made_by": {"agent": agent.id},
            "made_at": "2026-12-26T09:00:00Z", "title": POISON,
            "files": [{"name": POISON, "media": "text/markdown", "bytes": 1, "stored": "data"}],
            "refused": [{"name": POISON, "why": POISON}], "supersedes": null, "body": null,
            "made_from": "folder"
        }))),
        EventKind::PromptOperationsUpdated {},
        EventKind::OperationCallUpdated(of(poisoned(OPERATION_CALL_JSON, &[&["reason"]]))),
        EventKind::FlowsChanged {},
        EventKind::FlowRunUpdated {
            run: Box::new(of(flow_run)),
        },
        EventKind::RoutinesChanged {},
        EventKind::RoutineRunUpdated(Box::new(of(poisoned(
            &routine_run_json("started", None),
            &[&["reason"], &["flow_revision"], &["goal_id"]],
        )))),
        EventKind::RoutineRunUpdated(Box::new(of(poisoned(
            &routine_run_json("not_run", Some("late")),
            &[&["reason"]],
        )))),
        EventKind::LimitsUpdated(limits(3, 0, 0, 0)),
        EventKind::AgentClosed { agent_id: agent.id },
        EventKind::QueueGroupsUpdated {},
    ]
}

/// A run of the routine "Start of day" in `state`, with `reason_code`.
fn routine_run_json(state: &str, reason_code: Option<&str>) -> String {
    json!({
        "id": "5e1b7c3a-2d4f-4a86-9b0e-1c3d5f7a9b24",
        "routine_id": "8a2c4e6f-0b1d-4c3e-a5f7-9b1d3f5a7c96",
        "label": "Start of day", "flow_type": "solo", "started_by": "schedule",
        "automatic": true, "state": state, "due_at": "2027-01-11T13:50:00Z",
        "started_at": null, "first_missed": null, "missed_count": 0, "intent_id": null,
        "flow_run_id": null, "flow_revision": null, "goal_id": null, "message_id": null,
        "record_count": 0, "left_out": 0, "reason_code": reason_code, "reason": null,
        "created_at": "2027-01-11T13:50:20Z", "updated_at": "2027-01-11T13:50:20Z"
    })
    .to_string()
}

#[test]
fn a_routine_run_is_said_by_its_label() {
    let mut seen = Seen::default();
    let run = |state: &str, code: Option<&str>| {
        EventKind::RoutineRunUpdated(Box::new(of(serde_json::from_str(&routine_run_json(
            state, code,
        ))
        .unwrap_or_else(|e| panic!("{e}")))))
    };
    let said = |t: &str| {
        Some((
            ActivityKind::Routine,
            "Start of day".to_string(),
            t.to_string(),
        ))
    };
    assert_eq!(
        sentence(&run("started", None), &mut seen),
        said("Routine Start of day started")
    );
    assert_eq!(
        sentence(&run("not_run", Some("late")), &mut seen),
        said("Start of day: not run")
    );
    assert_eq!(
        sentence(&run("not_run", Some("runs_not_built")), &mut seen),
        None
    );
    for state in ["starting", "held", "skipped", "missed", "failed"] {
        assert_eq!(
            sentence(&run(state, Some("late")), &mut seen),
            None,
            "{state}"
        );
    }
    assert_eq!(sentence(&EventKind::RoutinesChanged {}, &mut seen), None);
    assert_eq!(ActivityKind::Routine.word(), "routine");
    assert!(ActivityKind::ALL.contains(&ActivityKind::Routine));
}

#[tokio::test(start_paused = true)]
async fn the_activity_holds_no_path_and_no_secret() {
    let kinds = every_kind_poisoned();
    let mut types: Vec<&str> = kinds.iter().map(EventKind::type_name).collect();
    types.sort_unstable();
    types.dedup();
    assert_eq!(types.len(), EventKind::TYPES.len(), "{types:?}");
    let bus = EventBus::new(64);
    let running = run(source(
        ACTIVITY_ID,
        FakeInputs::with(vec![], vec![]),
        &bus,
        probe(),
    ));
    settle().await;
    for kind in kinds {
        bus.publish(kind);
    }
    settle().await;
    let FeedState::Entries(entries) = running.state() else {
        panic!("not entries");
    };
    let texts: Vec<String> = entries
        .iter()
        .flat_map(|e| {
            e.values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
        })
        .collect();
    assert!(texts.contains(&"Mercury started".to_string()), "{texts:?}");
    assert!(
        texts.contains(&"Mercury is blocked".to_string()),
        "{texts:?}"
    );
    assert!(texts.contains(&"Alert raised: Add a checkout page".to_string()));
    assert!(texts.contains(&"Holds on: 3".to_string()), "{texts:?}");
    assert!(texts.contains(&"Mercury closed".to_string()));
    for text in &texts {
        assert!(
            !text.contains("/Users/") && !text.contains("sk-test"),
            "{text}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_lagging_activity_feed_says_so_once() {
    let bus = EventBus::new(4);
    let running = run(source(
        ACTIVITY_ID,
        FakeInputs::with(vec![], vec![]),
        &bus,
        probe(),
    ));
    settle().await;
    for n in 0..20 {
        bus.publish(EventKind::AgentCreated(agent(
            &format!("Mercury {n}"),
            AgentState::Idle,
        )));
    }
    settle().await;
    let FeedState::Entries(entries) = running.state() else {
        panic!("not entries");
    };
    let lags = entries
        .iter()
        .filter(|e| e.values[2] == json!(LAG_TEXT))
        .count();
    assert_eq!(lags, 1);
    assert_eq!(entries[0].values[0], json!("limits"));
    assert_eq!(entries[0].values[1], json!("Activity"));
    assert!(entries.len() <= 5, "{}", entries.len());
}

const AGENT_JSON: &str = r#"{"id":"6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10","name":"Mercury","color":{"l":0.5,"c":0.25,"h":180.0},"repo_id":"2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35","worktree_path":"/tmp/wt/agent-mercury","branch":"agent/mercury-6f1d3a52","harness_session_id":"s1","state":"working","created_at":"2026-11-24T09:00:00Z","closed_at":null,"intent_id":null,"program":"claude_code","isolation":"worktree","delivery":null,"sandbox":null,"model":null,"effort":null,"work_session_id":null,"working_copies":[],"has_set":false}"#;

const INTENT_JSON: &str = r#"{"id":"4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13","repo_id":"2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35","more_repo_ids":[],"slug":"t","state":"draft","phase":{"kind":"questions"},"seed":{"source":"text","text":"s"},"content":{"title":"T","kind":"task","current_behavior":"","questions":[],"preconditions":[],"criteria":[],"stories":[],"depends_on":[]},"agent_id":null,"created_at":"2026-11-24T09:00:00Z","updated_at":"2026-11-24T09:00:00Z","queued_at":null,"sent_at":null,"resolved_at":null,"last_start_error":null,"program":null}"#;

const PLUGIN_JSON: &str = r#"{"id":"github","name":"GitHub","version":"1.0.0","host":"wasm","builtin":true,"enabled":true,"state":{"kind":"needs_auth","missing":["token"],"message":"add a token"},"hosts":["api.github.com"],"secrets":["token"],"settings":[{"key":"org","label":"Org","kind":"string","required":false}],"resources":[{"kind":"issues","label":"Issues","item_count":4,"last_run_at":"2026-11-26T08:00:00Z","last_ok_at":null,"next_due_at":null,"last_error":null,"syncing":false,"shape":null,"fields":[]}],"icon":null,"tools":[],"views":[],"not_honoured":[],"provides":[],"git_hosts":[],"actions":[]}"#;

const ACTION_RUN_JSON: &str = r#"{"id":"3c9e1f27-6a4d-4b58-8e02-7d1f5a9c3b64","batch_id":"8f2a6d13-9b7e-4c05-a1d8-2e6c0f4b7a95","plugin_id":"fixture","action":"note","label":"Note","effect":"remote","resource":"items","target":{"id":"item-1","title":"Item item-1"},"state":"done","awaits_decision":false,"plan":{"kind":"requests","summary":"Add a note to Item item-1","details":["5 bytes"],"requests":[{"method":"POST","host":"fixture.invalid","path":"/note","headers":[["Content-Type","text/plain"]],"credential":{"header":"Authorization","secrets":["token"]},"body":{"text":"hello","size":5},"hidden_characters":false}]},"plan_digest":"5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e","proposed_by":"user","proposed_at":"2026-11-30T09:00:00Z","approved_by":"user","approved_at":"2026-11-30T09:01:00Z","requests_sent":1,"outcome":{"message":"noted (201)","url":"https://fixture.invalid/notes/1"},"error":null,"history":[{"kind":"proposed","at":"2026-11-30T09:00:00Z"},{"kind":"approved","at":"2026-11-30T09:01:00Z"},{"kind":"running","at":"2026-11-30T09:01:00Z"},{"kind":"done","at":"2026-11-30T09:01:02Z"}],"updated_at":"2026-11-30T09:01:02Z"}"#;

const ALERT_JSON: &str = r#"{"id":"7d2e4b90-3c1a-4f86-b5e7-9a0c2d4e6f18","monitor_id":"github:review-waiting","level":"warn","state":"open","record":{"plugin_id":"github","resource":"pulls","id":"octo/alpha#7","title":"Add a checkout page"},"message":"Add a checkout page","opened_at":"2026-12-05T08:00:00Z","recovered_at":null,"muted":false,"muted_until":null,"notified_at":null}"#;

const MONITOR_JSON: &str = r#"{"id":"github:review-waiting","origin":{"kind":"plugin","plugin_id":"github"},"label":"Reviews waiting","target":{"by":"resource","plugin_id":"github","resource":"pulls"},"filter":{"state":"open"},"kind":"each","level":"warn","warn_at":null,"alert_at":null,"compare":"at_least","hold_secs":600,"renotify_secs":null,"message":null,"enabled":false,"muted":false,"muted_until":null,"state":"no_data","state_since":null,"stale":true,"open_alerts":0,"notes":[],"evaluated_at":null}"#;

const OPERATION_CALL_JSON: &str = r#"{"id":"4a8c2e60-1b7d-4f93-a5c8-6e0d9b3f7a21","operation_id":"github:triage","label":"Triage","started_by":{"by":"alert","alert_id":"7d2e4b90-3c1a-4f86-b5e7-9a0c2d4e6f18","monitor_id":"github:review-waiting","automatic":true},"state":"not_run","outcome":"chat","agent_id":null,"intent_id":null,"records":[{"plugin_id":"github","resource":"pulls","id":"octo/alpha#7"}],"record_count":1,"left_out":0,"reason":"this daemon has started its 50 automatic runs of the day","created_at":"2026-12-09T08:00:00Z","updated_at":"2026-12-09T08:00:01Z"}"#;

const LIMITS_JSON: &str = r#"{"at":"2026-11-28T15:04:05Z","machine":{"cpu_percent":42.5,"memory":{"available_bytes":6549825126,"total_bytes":17179869184},"disks":[{"repo_id":null,"available_bytes":128849018880,"total_bytes":494384795648}]},"usage":{"day":{"from":"2026-11-28T05:00:00Z","to":"2026-11-29T05:00:00Z","counted_tokens":15,"input_tokens":2,"output_tokens":13,"cache_creation_tokens":0,"cache_read_tokens":7,"cost_usd":0.5,"runs":1},"week":{"from":"2026-11-23T05:00:00Z","to":"2026-11-30T05:00:00Z","counted_tokens":15,"input_tokens":2,"output_tokens":13,"cache_creation_tokens":0,"cache_read_tokens":7,"cost_usd":null,"runs":1}},"plan":[{"program":"claude_code","window":"five_hour","status":"rejected","utilization":null,"resets_at":"2026-11-28T17:40:00Z","seen_at":"2026-11-28T14:52:00Z"}],"holds":[{"kind":"spacing","until":"2026-11-28T15:05:00Z"}],"plan_notes":[]}"#;

const FLOW_RUN_JSON: &str = r#"{"id":"0f6c1e2a-3b4d-4e5f-8a9b-0c1d2e3f4a5b","intent_id":"1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d","goal_id":null,"flow_id":"demo","revision":"r1","state":"running","started_at":"2026-12-29T10:00:00Z","ended_at":null,"branch":"intent/show-hometowns","steps":[],"needs_you":[],"output":null,"failure":null,"executions":1,"copies":[]}"#;
