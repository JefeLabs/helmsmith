//! `own:runtime`: the runtime's figures, one point a second while watched.
//!
//! CPU and memory come from the feature's own probe, never the limits
//! monitor's, so the holds' mean keeps its span. The agents' counts come from
//! the bus after one read of the store, the queue from the intents' events
//! after one read, holds and tokens from `limits_updated`, and the home's
//! disk from a read of the limits every 30 s. A figure never read is `null`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::probe::MachineProbe;
use helmsmith_protocol::agent::AgentState;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::live::{LiveField, Shape, SourceDecl, Unit};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{interval_at, Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use super::{
    live_events, now_ms, number, word, RuntimeInputs, AGENT_STATES, LIMITS_EVERY, RUNTIME_EVERY,
    RUNTIME_HISTORY, RUNTIME_ID,
};
use crate::source::{FeedSender, FeedState, FeedUpdate, Point, Source};

pub(crate) struct RuntimeSource {
    inputs: Arc<dyn RuntimeInputs>,
    bus: EventBus,
    probe: Arc<dyn MachineProbe>,
}

impl RuntimeSource {
    pub(crate) fn new(
        inputs: Arc<dyn RuntimeInputs>,
        bus: EventBus,
        probe: Arc<dyn MachineProbe>,
    ) -> RuntimeSource {
        RuntimeSource { inputs, bus, probe }
    }
}

/// The 16 fields, in order.
fn fields() -> Vec<LiveField> {
    let mut fields = vec![
        number("cpu", "CPU (now)", Unit::Percent),
        number("memory_used", "Memory used", Unit::Percent),
        number("memory_free", "Memory free", Unit::Bytes),
        number("disk_free", "Disk free (home)", Unit::Bytes),
    ];
    for state in AGENT_STATES {
        let state = word(&state);
        fields.push(number(
            &format!("agents_{state}"),
            &format!("Agents: {state}"),
            Unit::Count,
        ));
    }
    fields.extend([
        number("queued", "Queued", Unit::Count),
        number("holds", "Holds on", Unit::Count),
        number(
            "tokens_day",
            "Tokens counted toward this runtime's budget, today",
            Unit::Tokens,
        ),
        number(
            "tokens_week",
            "Tokens counted toward this runtime's budget, this week",
            Unit::Tokens,
        ),
    ]);
    fields
}

/// What the feed knows between points.
#[derive(Default)]
struct Figures {
    /// `None` until the store's list of agents has been read.
    agents: Option<HashMap<AgentId, AgentState>>,
    /// `None` until the queue has been read.
    queued: Option<HashSet<IntentId>>,
    holds: Option<usize>,
    tokens_day: Option<u64>,
    tokens_week: Option<u64>,
    disk_free: Option<u64>,
}

impl Figures {
    fn limits(&mut self, status: &LimitsStatus) {
        self.holds = Some(status.holds.len());
        self.tokens_day = Some(status.usage.day.counted_tokens);
        self.tokens_week = Some(status.usage.week.counted_tokens);
        self.disk(status);
    }

    fn disk(&mut self, status: &LimitsStatus) {
        self.disk_free = status
            .machine
            .disks
            .iter()
            .find(|d| d.repo_id.is_none())
            .and_then(|d| d.available_bytes);
    }

    fn event(&mut self, event: &Event) {
        match &event.kind {
            EventKind::AgentCreated(a) | EventKind::AgentUpdated(a) => {
                if let Some(agents) = &mut self.agents {
                    // A closed agent's late update never counts it again.
                    if a.closed_at.is_some() {
                        agents.remove(&a.id);
                    } else {
                        agents.insert(a.id, a.state);
                    }
                }
            }
            EventKind::AgentClosed { agent_id } => {
                if let Some(agents) = &mut self.agents {
                    agents.remove(agent_id);
                }
            }
            EventKind::IntentCreated(i) | EventKind::IntentUpdated(i) => {
                if let Some(queued) = &mut self.queued {
                    if i.state == IntentState::Queued {
                        queued.insert(i.id);
                    } else {
                        queued.remove(&i.id);
                    }
                }
            }
            EventKind::LimitsUpdated(status) => {
                self.holds = Some(status.holds.len());
                self.tokens_day = Some(status.usage.day.counted_tokens);
                self.tokens_week = Some(status.usage.week.counted_tokens);
            }
            _ => {}
        }
    }
}

impl RuntimeSource {
    async fn read_agents(&self, figures: &mut Figures) {
        figures.agents = self
            .inputs
            .open_agents()
            .await
            .ok()
            .map(|agents| agents.into_iter().map(|a| (a.id, a.state)).collect());
    }

    async fn read_queue(&self, figures: &mut Figures) {
        figures.queued = self
            .inputs
            .queued()
            .await
            .ok()
            .map(|ids| ids.into_iter().collect());
    }

    /// One point of every field, the probe read now.
    fn point(&self, figures: &Figures) -> Point {
        let count = |n: usize| Some(n as f64);
        let memory = self.probe.memory();
        let memory_used = memory.filter(|m| m.total_bytes > 0).map(|m| {
            m.total_bytes.saturating_sub(m.available_bytes) as f64 / m.total_bytes as f64 * 100.0
        });
        let mut values = vec![
            self.probe.cpu_percent().map(f64::from),
            memory_used,
            memory.map(|m| m.available_bytes as f64),
            figures.disk_free.map(|b| b as f64),
        ];
        for state in AGENT_STATES {
            values.push(
                figures
                    .agents
                    .as_ref()
                    .and_then(|agents| count(agents.values().filter(|s| **s == state).count())),
            );
        }
        values.extend([
            figures.queued.as_ref().and_then(|q| count(q.len())),
            figures.holds.and_then(count),
            figures.tokens_day.map(|t| t as f64),
            figures.tokens_week.map(|t| t as f64),
        ]);
        Point {
            t: now_ms(),
            values,
        }
    }
}

#[async_trait]
impl Source for RuntimeSource {
    fn declaration(&self) -> SourceDecl {
        SourceDecl {
            id: RUNTIME_ID.into(),
            label: "This runtime".into(),
            shape: Shape::Points,
            live: true,
            fields: fields(),
            key: None,
            order: Vec::new(),
            time: Some("t".into()),
            rate: 1,
        }
    }

    fn points_kept(&self) -> usize {
        RUNTIME_HISTORY
    }

    async fn run(&self, out: FeedSender, stop: CancellationToken) {
        // Subscribed before the first read, so no change falls between.
        let mut events = live_events(&self.bus);
        let mut figures = Figures::default();
        self.read_agents(&mut figures).await;
        self.read_queue(&mut figures).await;
        if let Some(status) = self.inputs.limits().await {
            figures.limits(&status);
        }
        out.replace(FeedState::points());
        let start = Instant::now();
        let mut points = interval_at(start + RUNTIME_EVERY, RUNTIME_EVERY);
        points.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut limits = interval_at(start + LIMITS_EVERY, LIMITS_EVERY);
        limits.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = points.tick() => out.send(FeedUpdate::Point(self.point(&figures))),
                _ = limits.tick() => {
                    if let Some(status) = self.inputs.limits().await {
                        figures.disk(&status);
                    }
                    // A list that could not be read is tried again here.
                    if figures.agents.is_none() {
                        self.read_agents(&mut figures).await;
                    }
                    if figures.queued.is_none() {
                        self.read_queue(&mut figures).await;
                    }
                }
                got = recv(&mut events) => match got {
                    Ok(event) => figures.event(&event),
                    Err(RecvError::Lagged(_)) => {
                        self.read_agents(&mut figures).await;
                        self.read_queue(&mut figures).await;
                    }
                    Err(RecvError::Closed) => events = None,
                },
            }
        }
    }
}

/// The next event, or never when there is no bus.
pub(crate) async fn recv(
    events: &mut Option<tokio::sync::broadcast::Receiver<Event>>,
) -> Result<Event, RecvError> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}
