//! The daemon's own live sources: the runtime's figures, its agents and its
//! activity. Everything they read reaches them as protocol types, through
//! [`RuntimeInputs`] and the event bus; they call no other feature's service.

mod activity;
mod agent;
mod inputs;
mod runtime;
#[cfg(all(test, feature = "test-util"))]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::probe::MachineProbe;
use helmsmith_live_window::clean_text;
use helmsmith_protocol::agent::AgentState;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::live::{EnumValue, LiveField, LiveFieldType, Tone, Unit};
use helmsmith_protocol::routine::{RunReason, RunState};
use serde::Serialize;

use crate::source::Source;

pub use inputs::{InputError, RuntimeInputs};

/// The runtime's figures, one point a second.
pub const RUNTIME_ID: &str = "own:runtime";
/// The runtime's open agents, one row each.
pub const AGENT_ID: &str = "own:agent";
/// What happened on the runtime, one entry each.
pub const ACTIVITY_ID: &str = "own:activity";
/// How often the runtime's figures are taken; the first a second after the
/// feed starts.
pub const RUNTIME_EVERY: Duration = Duration::from_secs(1);
/// How many of the runtime's points are kept: an hour.
pub const RUNTIME_HISTORY: usize = 3_600;
/// How often the limits are read for the home's disk.
pub const LIMITS_EVERY: Duration = Duration::from_secs(30);
/// How long the agents' feed waits before it reads a list that failed again.
pub const AGENTS_RETRY: Duration = Duration::from_secs(5);

/// The daemon's three own sources, in the catalog's order.
pub fn own_sources(
    inputs: Arc<dyn RuntimeInputs>,
    bus: EventBus,
    probe: Arc<dyn MachineProbe>,
) -> Vec<Arc<dyn Source>> {
    vec![
        Arc::new(runtime::RuntimeSource::new(
            inputs.clone(),
            bus.clone(),
            probe,
        )),
        Arc::new(agent::AgentSource::new(inputs.clone(), bus.clone())),
        Arc::new(activity::ActivitySource::new(inputs, bus)),
    ]
}

/// What an entry of the activity is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Agent,
    Intent,
    Alert,
    Action,
    Flow,
    Limits,
    Routine,
}

impl ActivityKind {
    pub const ALL: [ActivityKind; 7] = [
        ActivityKind::Agent,
        ActivityKind::Intent,
        ActivityKind::Alert,
        ActivityKind::Action,
        ActivityKind::Flow,
        ActivityKind::Limits,
        ActivityKind::Routine,
    ];

    /// The word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            ActivityKind::Agent => "agent",
            ActivityKind::Intent => "intent",
            ActivityKind::Alert => "alert",
            ActivityKind::Action => "action",
            ActivityKind::Flow => "flow",
            ActivityKind::Limits => "limits",
            ActivityKind::Routine => "routine",
        }
    }
}

/// What the activity feed remembers to write its sentences: each open
/// agent's name and state, each intent's state, and the count of holds.
#[derive(Debug, Default)]
pub struct Seen {
    agents: HashMap<AgentId, (String, AgentState)>,
    intents: HashMap<IntentId, IntentState>,
    holds: Option<usize>,
}

impl Seen {
    /// Remembers an agent read from the store.
    pub fn agent(&mut self, id: AgentId, name: &str, state: AgentState) {
        self.agents.insert(id, (name.to_string(), state));
    }

    /// Remembers the count of holds read from the limits.
    pub fn holds(&mut self, count: usize) {
        self.holds = Some(count);
    }
}

/// The entry for `kind`, given what was seen before, and `seen` brought up to
/// date; `None` for a kind not shown. Each sentence quotes only a value an
/// existing route serves: an agent's name, an intent's title, an alert's
/// message, a routine's label or a count. Pure.
pub fn activity_of(kind: &EventKind, seen: &mut Seen) -> Option<(ActivityKind, String, String)> {
    let (kind, subject, text) = match kind {
        EventKind::AgentCreated(a) => {
            seen.agent(a.id, &a.name, a.state);
            (
                ActivityKind::Agent,
                a.name.clone(),
                format!("{} started", a.name),
            )
        }
        EventKind::AgentUpdated(a) => {
            let before = seen.agents.insert(a.id, (a.name.clone(), a.state));
            match before {
                Some((_, state)) if state != a.state => (
                    ActivityKind::Agent,
                    a.name.clone(),
                    format!("{} is {}", a.name, word(&a.state)),
                ),
                _ => return None,
            }
        }
        EventKind::AgentClosed { agent_id } => {
            let (name, _) = seen.agents.remove(agent_id)?;
            (ActivityKind::Agent, name.clone(), format!("{name} closed"))
        }
        EventKind::IntentCreated(i) => {
            seen.intents.insert(i.id, i.state);
            let title = &i.content.title;
            (
                ActivityKind::Intent,
                title.clone(),
                format!("New intent: {title}"),
            )
        }
        EventKind::IntentUpdated(i) => {
            let before = seen.intents.insert(i.id, i.state);
            let title = &i.content.title;
            match before {
                Some(state) if state != i.state => (
                    ActivityKind::Intent,
                    title.clone(),
                    format!("{title} is {}", word(&i.state)),
                ),
                _ => return None,
            }
        }
        EventKind::AlertRaised(alert) => (
            ActivityKind::Alert,
            alert.message.clone(),
            format!("Alert raised: {}", alert.message),
        ),
        EventKind::AlertRecovered(alert) => (
            ActivityKind::Alert,
            alert.message.clone(),
            format!("Alert recovered: {}", alert.message),
        ),
        EventKind::LimitsUpdated(status) => {
            let count = status.holds.len();
            match seen.holds.replace(count) {
                Some(before) if before != count => (
                    ActivityKind::Limits,
                    "Limits".to_string(),
                    format!("Holds on: {count}"),
                ),
                _ => return None,
            }
        }
        EventKind::RoutineRunUpdated(run) => {
            let label = &run.label;
            match (run.state, run.reason_code) {
                (RunState::Started, _) => (
                    ActivityKind::Routine,
                    label.clone(),
                    format!("Routine {label} started"),
                ),
                // Until runs are built, every due time is not run: the feed
                // stays quiet about them.
                (RunState::NotRun, Some(RunReason::RunsNotBuilt)) => return None,
                (RunState::NotRun, _) => (
                    ActivityKind::Routine,
                    label.clone(),
                    format!("{label}: not run"),
                ),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((kind, clean_text(&subject), clean_text(&text)))
}

/// A value's word on the wire: an enum's serde name.
pub(crate) fn word<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(word)) => word,
        _ => String::new(),
    }
}

pub(crate) fn field(key: &str, label: &str, kind: LiveFieldType) -> LiveField {
    LiveField {
        key: key.into(),
        label: label.into(),
        kind,
        unit: None,
        values: Vec::new(),
        sortable: false,
    }
}

pub(crate) fn number(key: &str, label: &str, unit: Unit) -> LiveField {
    let mut f = field(key, label, LiveFieldType::Number);
    f.unit = Some(unit);
    f
}

pub(crate) fn enum_value(value: &str, label: &str, tone: Option<Tone>) -> EnumValue {
    EnumValue {
        value: value.into(),
        label: label.into(),
        tone,
    }
}

/// Every agent state, in the order of `AgentState`.
pub(crate) const AGENT_STATES: [AgentState; 8] = [
    AgentState::Idle,
    AgentState::Working,
    AgentState::Quiet,
    AgentState::Done,
    AgentState::Blocked,
    AgentState::Waiting,
    AgentState::Stopped,
    AgentState::Dead,
];

/// Milliseconds since 1970 now.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The live part of the event bus, subscribed now; `None` when it cannot be.
pub(crate) fn live_events(
    bus: &EventBus,
) -> Option<tokio::sync::broadcast::Receiver<helmsmith_protocol::event::Event>> {
    bus.subscribe(None).ok().map(|s| s.live)
}
