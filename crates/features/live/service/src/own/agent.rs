//! `own:agent`: the runtime's open agents, one row each, by state, then
//! name. A row holds what the agents route serves, and never a path: the
//! repository is its working copy's name.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use helmsmith_kernel::events::EventBus;
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Isolation};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::live::{LiveFieldType, OrderKey, Shape, SourceDecl, Tone};
use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

use super::runtime::recv;
use super::{
    enum_value, field, live_events, word, RuntimeInputs, AGENTS_RETRY, AGENT_ID, AGENT_STATES,
};
use crate::source::{FeedSender, FeedState, FeedUpdate, Source};

pub(crate) struct AgentSource {
    inputs: Arc<dyn RuntimeInputs>,
    bus: EventBus,
}

impl AgentSource {
    pub(crate) fn new(inputs: Arc<dyn RuntimeInputs>, bus: EventBus) -> AgentSource {
        AgentSource { inputs, bus }
    }

    /// Reads the open agents and replaces the feed with them; on a failure
    /// the feed is paused, and read again every [`AGENTS_RETRY`] until it
    /// can be.
    async fn read(&self, out: &FeedSender, stop: &CancellationToken) {
        let mut paused = false;
        loop {
            match self.inputs.open_agents().await {
                Ok(agents) => {
                    let rows: BTreeMap<String, Vec<Value>> =
                        agents.iter().map(|a| (a.id.to_string(), row(a))).collect();
                    out.replace(FeedState::Rows(rows));
                    return;
                }
                Err(e) => {
                    if !paused {
                        tracing::warn!(source = AGENT_ID, error = %e, "live source paused");
                        out.send(FeedUpdate::Paused);
                        paused = true;
                    }
                }
            }
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(AGENTS_RETRY) => {}
            }
        }
    }
}

/// The tone the agents pane gives a state.
fn tone(state: AgentState) -> Tone {
    match state {
        AgentState::Working => Tone::Info,
        AgentState::Quiet => Tone::Warn,
        AgentState::Done => Tone::Ok,
        AgentState::Dead => Tone::Error,
        AgentState::Idle | AgentState::Blocked | AgentState::Waiting | AgentState::Stopped => {
            Tone::Neutral
        }
    }
}

fn label(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first
            .to_uppercase()
            .chain(chars)
            .collect::<String>()
            .replace('_', " ")
    })
}

fn declaration() -> SourceDecl {
    let mut name = field("name", "Name", LiveFieldType::Text);
    name.sortable = true;
    let mut state = field("state", "State", LiveFieldType::Enum);
    state.sortable = true;
    state.values = AGENT_STATES
        .iter()
        .map(|s| {
            let w = word(s);
            enum_value(&w, &label(&w), Some(tone(*s)))
        })
        .collect();
    let mut program = field("program", "Program", LiveFieldType::Enum);
    program.values = AgentProgram::ALL
        .iter()
        .map(|p| enum_value(&word(p), p.name(), None))
        .collect();
    let mut isolation = field("isolation", "Isolation", LiveFieldType::Enum);
    isolation.values = Isolation::ALL
        .iter()
        .map(|i| enum_value(i.word(), &label(i.word()), None))
        .collect();
    let mut created_at = field("created_at", "Started", LiveFieldType::Datetime);
    created_at.sortable = true;
    SourceDecl {
        id: AGENT_ID.into(),
        label: "Agents".into(),
        shape: Shape::Rows,
        live: true,
        fields: vec![
            name,
            state,
            program,
            isolation,
            field("repository", "Repository", LiveFieldType::Text),
            field("branch", "Branch", LiveFieldType::Text),
            field("intent", "Intent", LiveFieldType::Ref),
            created_at,
        ],
        key: Some("id".into()),
        order: vec![
            OrderKey {
                field: "state".into(),
                descending: false,
            },
            OrderKey {
                field: "name".into(),
                descending: false,
            },
        ],
        time: None,
        rate: 20,
    }
}

/// An agent's row: its id, then the declaration's fields in order.
pub(crate) fn row(agent: &Agent) -> Vec<Value> {
    let repository = agent
        .working_copies
        .iter()
        .find(|c| c.repo_id == agent.repo_id)
        .map(|c| c.name.clone());
    vec![
        json!(agent.id.to_string()),
        json!(agent.name),
        json!(word(&agent.state)),
        json!(word(&agent.program)),
        json!(agent.isolation.word()),
        json!(repository),
        json!(agent.branch),
        json!(agent.intent_id.map(|i| i.to_string())),
        serde_json::to_value(agent.created_at).unwrap_or(Value::Null),
    ]
}

#[async_trait]
impl Source for AgentSource {
    fn declaration(&self) -> SourceDecl {
        declaration()
    }

    async fn run(&self, out: FeedSender, stop: CancellationToken) {
        // Subscribed before the first read, so no change falls between.
        let mut events = live_events(&self.bus);
        self.read(&out, &stop).await;
        loop {
            let got = tokio::select! {
                () = stop.cancelled() => return,
                got = recv(&mut events) => got,
            };
            match got {
                Ok(event) => match event.kind {
                    // A closed agent's late update never brings it back.
                    EventKind::AgentCreated(a) | EventKind::AgentUpdated(a)
                        if a.closed_at.is_some() =>
                    {
                        out.send(FeedUpdate::Remove(vec![a.id.to_string()]));
                    }
                    EventKind::AgentCreated(a) | EventKind::AgentUpdated(a) => {
                        out.send(FeedUpdate::Upsert(vec![row(&a)]));
                    }
                    EventKind::AgentClosed { agent_id } => {
                        out.send(FeedUpdate::Remove(vec![agent_id.to_string()]));
                    }
                    _ => {}
                },
                Err(RecvError::Lagged(_)) => self.read(&out, &stop).await,
                Err(RecvError::Closed) => events = None,
            }
        }
    }
}
