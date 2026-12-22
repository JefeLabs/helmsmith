//! What the app and the flow designer's page say to each other through the
//! web engine's bridge. These are not wire types: the daemon never sees
//! them, and `contractgen` does not list them.
//!
//! A flow is opaque JSON here, flow-spec's own file. Each message's `round`
//! is the page's opening it belongs to: the app opens the flow again with a
//! new round, and a message of an older round is told apart by it.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// The most a flow page's message may hold, in bytes of UTF-8. A longer
/// one is not sent, and `too_large` is sent in its place.
pub const MAX_FLOW_MESSAGE: usize = 1_048_576;

/// A step's place on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct FlowPoint {
    pub x: f64,
    pub y: f64,
}

impl<'de> Deserialize<'de> for FlowPoint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Point {
            x: f64,
            y: f64,
        }
        let Point { x, y } = Point::deserialize(deserializer)?;
        if x.is_finite() && y.is_finite() {
            Ok(FlowPoint { x, y })
        } else {
            Err(serde::de::Error::custom("a position is a finite number"))
        }
    }
}

/// A flow's canvas positions, by step id.
pub type FlowLayout = BTreeMap<String, FlowPoint>;

/// What the app tells a flow page.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum FlowPageEvent {
    /// Draw this flow, anew, as this round.
    Open {
        round: u64,
        flow: Value,
        layout: FlowLayout,
        read_only: bool,
    },
    /// Apply the field being typed in and answer with the flow.
    Ask { round: u64, ask: u64 },
    /// Show the person's flow and the saved one side by side.
    Compare {
        round: u64,
        mine: Value,
        saved: Value,
    },
    /// End the comparison.
    EndCompare { round: u64 },
}

impl FlowPageEvent {
    /// The round the event belongs to.
    pub fn round(&self) -> u64 {
        match self {
            FlowPageEvent::Open { round, .. }
            | FlowPageEvent::Ask { round, .. }
            | FlowPageEvent::Compare { round, .. }
            | FlowPageEvent::EndCompare { round } => *round,
        }
    }
}

/// Only the variant and its numbers: never a flow.
impl std::fmt::Debug for FlowPageEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlowPageEvent::Open {
                round, read_only, ..
            } => f
                .debug_struct("Open")
                .field("round", round)
                .field("read_only", read_only)
                .finish_non_exhaustive(),
            FlowPageEvent::Ask { round, ask } => f
                .debug_struct("Ask")
                .field("round", round)
                .field("ask", ask)
                .finish(),
            FlowPageEvent::Compare { round, .. } => f
                .debug_struct("Compare")
                .field("round", round)
                .finish_non_exhaustive(),
            FlowPageEvent::EndCompare { round } => {
                f.debug_struct("EndCompare").field("round", round).finish()
            }
        }
    }
}

/// What a flow page tells the app.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FlowPageMessage {
    /// The flow as the person has it: after an edit (`ask` none), or as the
    /// answer to an ask. `unapplied`: a field holds text that is not valid
    /// yet, so it is not part of the flow.
    Flow {
        round: u64,
        flow: Value,
        ask: Option<u64>,
        unapplied: bool,
    },
    /// The canvas positions, once they rest.
    Layout { round: u64, layout: FlowLayout },
    /// The whole text of the field being typed in, or none once it was
    /// applied.
    Typing { round: u64, text: Option<String> },
    /// The flow was too large to send; with an ask, it answers that ask.
    TooLarge { round: u64, ask: Option<u64> },
    /// The flow cannot be drawn; with an ask, it answers that ask.
    CannotShow { round: u64, ask: Option<u64> },
}

impl FlowPageMessage {
    /// The round the message belongs to.
    pub fn round(&self) -> u64 {
        match self {
            FlowPageMessage::Flow { round, .. }
            | FlowPageMessage::Layout { round, .. }
            | FlowPageMessage::Typing { round, .. }
            | FlowPageMessage::TooLarge { round, .. }
            | FlowPageMessage::CannotShow { round, .. } => *round,
        }
    }
}

/// Only the variant and its numbers: never a flow, a step's id or text.
impl std::fmt::Debug for FlowPageMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlowPageMessage::Flow {
                round,
                ask,
                unapplied,
                ..
            } => f
                .debug_struct("Flow")
                .field("round", round)
                .field("ask", ask)
                .field("unapplied", unapplied)
                .finish_non_exhaustive(),
            FlowPageMessage::Layout { round, layout } => f
                .debug_struct("Layout")
                .field("round", round)
                .field("steps", &layout.len())
                .finish(),
            FlowPageMessage::Typing { round, text } => f
                .debug_struct("Typing")
                .field("round", round)
                .field("chars", &text.as_ref().map(|t| t.chars().count()))
                .finish(),
            FlowPageMessage::TooLarge { round, ask } => f
                .debug_struct("TooLarge")
                .field("round", round)
                .field("ask", ask)
                .finish(),
            FlowPageMessage::CannotShow { round, ask } => f
                .debug_struct("CannotShow")
                .field("round", round)
                .field("ask", ask)
                .finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One of each event and message, as the page's own tests read them.
    const FIXTURE: &str = include_str!("../../../web/src/flow/fixtures/messages.json");

    /// Equal as JavaScript reads them: numbers by value, so `40` written
    /// back as `40.0` is the same.
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
            }
            _ => a == b,
        }
    }

    fn fixture(part: &str) -> Vec<Value> {
        let all: Value = serde_json::from_str(FIXTURE).unwrap();
        all[part].as_array().unwrap().clone()
    }

    #[test]
    fn each_message_is_the_page_s_fixture() {
        let events = fixture("events");
        assert_eq!(events.len(), 4, "one of each event");
        for entry in events {
            let event: FlowPageEvent =
                serde_json::from_value(entry.clone()).unwrap_or_else(|e| panic!("{entry}: {e}"));
            assert!(
                same(&serde_json::to_value(&event).unwrap(), &entry),
                "{entry}"
            );
        }
        let messages = fixture("messages");
        let kinds: std::collections::BTreeSet<_> = messages
            .iter()
            .map(|m| m["kind"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kinds.len(), 5, "one of each message: {kinds:?}");
        for entry in messages {
            let message: FlowPageMessage =
                serde_json::from_value(entry.clone()).unwrap_or_else(|e| panic!("{entry}: {e}"));
            assert!(
                same(&serde_json::to_value(&message).unwrap(), &entry),
                "{entry}"
            );
        }
    }

    #[test]
    fn debug_forms_print_no_flow() {
        let flow = json!({
            "id": "private-flow-name",
            "description": "sekrit-words",
            "nodes": [{ "id": "hidden-step", "kind": "agent",
                        "config": { "agent": { "systemPrompt": "sekrit-words" } } }],
            "edges": []
        });
        let layout: FlowLayout = [("hidden-step".to_owned(), FlowPoint { x: 1.0, y: 2.0 })]
            .into_iter()
            .collect();
        let printed = [
            format!(
                "{:?}",
                FlowPageEvent::Open {
                    round: 1,
                    flow: flow.clone(),
                    layout: layout.clone(),
                    read_only: false
                }
            ),
            format!(
                "{:?}",
                FlowPageEvent::Compare {
                    round: 1,
                    mine: flow.clone(),
                    saved: flow.clone()
                }
            ),
            format!(
                "{:?}",
                FlowPageMessage::Flow {
                    round: 1,
                    flow,
                    ask: None,
                    unapplied: false
                }
            ),
            format!("{:?}", FlowPageMessage::Layout { round: 1, layout }),
            format!(
                "{:?}",
                FlowPageMessage::Typing {
                    round: 1,
                    text: Some("sekrit-words".into())
                }
            ),
        ];
        for line in printed {
            for word in ["sekrit-words", "hidden-step", "private-flow-name"] {
                assert!(!line.contains(word), "{line}");
            }
        }
    }

    #[test]
    fn unknown_fields_and_endless_positions_are_refused() {
        for text in [
            r#"{"kind":"typing","round":1,"text":null,"extra":1}"#,
            r#"{"kind":"request","round":1}"#,
            r#"{"kind":"layout","round":1,"layout":{"a":{"x":1e999,"y":0}}}"#,
            r#"{"kind":"layout","round":1,"layout":{"a":{"x":1,"y":0,"z":0}}}"#,
        ] {
            assert!(
                serde_json::from_str::<FlowPageMessage>(text).is_err(),
                "{text}"
            );
        }
        assert!(serde_json::from_str::<FlowPageEvent>(
            r#"{"event":"ask","round":1,"ask":2,"x":0}"#
        )
        .is_err());
    }

    #[test]
    fn each_says_its_round() {
        assert_eq!(FlowPageEvent::EndCompare { round: 4 }.round(), 4);
        assert_eq!(
            FlowPageMessage::CannotShow {
                round: 5,
                ask: None
            }
            .round(),
            5
        );
    }
}
