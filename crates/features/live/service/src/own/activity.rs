//! `own:activity`: what happened on the runtime, as sentences the daemon
//! writes. Each quotes only a value an existing route serves, never an
//! event's payload, a chat message or a path.

use std::sync::Arc;

use async_trait::async_trait;
use helmsmith_kernel::events::EventBus;
use helmsmith_live_window::clean_text;
use helmsmith_protocol::live::{LiveFieldType, Shape, SourceDecl};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

use super::runtime::recv;
use super::{
    activity_of, enum_value, field, live_events, now_ms, ActivityKind, RuntimeInputs, Seen,
    ACTIVITY_ID,
};
use crate::source::{Entry, FeedSender, FeedState, FeedUpdate, Source};

/// The entry written when the feed missed events.
pub const LAG_TEXT: &str = "Some activity was not shown.";

pub(crate) struct ActivitySource {
    inputs: Arc<dyn RuntimeInputs>,
    bus: EventBus,
}

impl ActivitySource {
    pub(crate) fn new(inputs: Arc<dyn RuntimeInputs>, bus: EventBus) -> ActivitySource {
        ActivitySource { inputs, bus }
    }
}

fn declaration() -> SourceDecl {
    let mut kind = field("kind", "Kind", LiveFieldType::Enum);
    kind.values = ActivityKind::ALL
        .iter()
        .map(|k| {
            let w = k.word();
            let mut label = w.to_string();
            label[..1].make_ascii_uppercase();
            enum_value(w, &label, None)
        })
        .collect();
    SourceDecl {
        id: ACTIVITY_ID.into(),
        label: "Activity".into(),
        shape: Shape::Entries,
        live: true,
        fields: vec![
            kind,
            field("subject", "About", LiveFieldType::Text),
            field("text", "What happened", LiveFieldType::Text),
        ],
        key: None,
        order: Vec::new(),
        time: Some("t".into()),
        rate: 50,
    }
}

fn entry(t: i64, kind: ActivityKind, subject: &str, text: &str) -> Entry {
    Entry {
        t,
        values: vec![
            json!(kind.word()),
            json!(clean_text(subject)),
            json!(clean_text(text)),
        ],
    }
}

#[async_trait]
impl Source for ActivitySource {
    fn declaration(&self) -> SourceDecl {
        declaration()
    }

    async fn run(&self, out: FeedSender, stop: CancellationToken) {
        // Subscribed before the first read, so no change falls between.
        let mut events = live_events(&self.bus);
        let mut seen = Seen::default();
        if let Ok(agents) = self.inputs.open_agents().await {
            for a in agents {
                seen.agent(a.id, &a.name, a.state);
            }
        }
        if let Some(status) = self.inputs.limits().await {
            seen.holds(status.holds.len());
        }
        out.replace(FeedState::entries());
        loop {
            let got = tokio::select! {
                () = stop.cancelled() => return,
                got = recv(&mut events) => got,
            };
            match got {
                Ok(event) => {
                    if let Some((kind, subject, text)) = activity_of(&event.kind, &mut seen) {
                        let t = event.at.timestamp_millis();
                        out.send(FeedUpdate::Entries(vec![entry(t, kind, &subject, &text)]));
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    let lag = entry(now_ms(), ActivityKind::Limits, "Activity", LAG_TEXT);
                    out.send(FeedUpdate::Entries(vec![lag]));
                }
                Err(RecvError::Closed) => events = None,
            }
        }
    }
}
