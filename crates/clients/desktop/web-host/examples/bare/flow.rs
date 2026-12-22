//! The flow page's side of the bare window: its boot, a made-up flow, and the
//! events the window sends it. The window keeps the last flow the page sent
//! and opens that at each `ready`, as the app does.

use serde_json::{json, Value};

use crate::document::PageTheme;

/// A made-up flow to open: three steps, a gate and a way back.
pub fn sample() -> Value {
    json!({
        "id": "review-and-ship",
        "description": "Build, review, and ship once the review passes.",
        "nodes": [
            { "id": "start", "kind": "trigger", "config": { "kind": "manual" } },
            { "id": "build", "kind": "agent",
              "config": { "agent": { "id": "build", "role": "Builder", "adapter": "claude-code-cli",
                                     "systemPrompt": "Implement the request." } } },
            { "id": "review", "kind": "agent",
              "output": { "kind": "json", "schema": { "type": "object", "required": ["ok"],
                          "properties": { "ok": { "type": "boolean" } } } },
              "config": { "agent": { "id": "review", "role": "Reviewer", "adapter": "claude-code-cli",
                                     "systemPrompt": "Respond only with JSON {\"ok\": <bool>}." } } },
            { "id": "passed", "kind": "gate",
              "config": { "assertions": [{ "expression": { "kind": "compare",
                  "lhs": { "kind": "jsonpath", "path": "$.nodes.review.ok" }, "op": "==",
                  "rhs": { "kind": "literal", "value": true } },
                  "message": "The review passed." }] } }
        ],
        "edges": [
            { "from": "start", "to": "build", "type": "sequence" },
            { "from": "build", "to": "review", "type": "sequence" },
            { "from": "review", "to": "passed", "type": "sequence" },
            { "from": "passed", "to": "build", "type": "reject", "maxAttempts": 3 }
        ]
    })
}

/// Runs before the page's own scripts: its first theme, and a bridge that
/// says it is ready and sends its messages, as the app's does.
pub fn init_script(theme: &PageTheme) -> String {
    let theme_line = theme.init_script();
    let theme_only = theme_line.lines().next().unwrap_or_default();
    format!(
        "{theme_only}\n\
         window.__SMITH_BRIDGE__ = Object.freeze({{\n\
           ready() {{ window.ipc.postMessage('{{\"kind\":\"ready\"}}'); }},\n\
           send(message) {{ window.ipc.postMessage(JSON.stringify(message)); }},\n\
         }});"
    )
}

/// Sends the page `event`.
pub fn event_script(event: &Value) -> String {
    let message = json!({ "type": "flow", "data": event });
    format!("if(window.__helmsmithOnEvent){{window.__helmsmithOnEvent({message});}}")
}

/// What the window keeps of the flow page.
pub struct FlowState {
    /// The flow as the page last sent it, or the sample.
    pub flow: Value,
    pub round: u64,
    pub read_only: bool,
    pub asks: u64,
    /// The kind and size of each message received, newest last.
    pub log: Vec<String>,
}

impl FlowState {
    pub fn new() -> Self {
        Self {
            flow: sample(),
            round: 0,
            read_only: false,
            asks: 0,
            log: Vec::new(),
        }
    }

    /// The page is ready: the kept flow, opened anew.
    pub fn open(&mut self) -> String {
        self.round += 1;
        event_script(&json!({
            "event": "open", "round": self.round, "flow": self.flow,
            "layout": {}, "read_only": self.read_only
        }))
    }

    /// Asks the page for the flow, as Save does.
    pub fn ask(&mut self) -> String {
        self.asks += 1;
        event_script(&json!({ "event": "ask", "round": self.round, "ask": self.asks }))
    }

    /// Both versions: the kept flow and the sample.
    pub fn compare(&self) -> String {
        event_script(&json!({
            "event": "compare", "round": self.round, "mine": self.flow, "saved": sample()
        }))
    }

    /// The page said `message`: noted by its kind and size; a flow of the
    /// round shown is kept.
    pub fn heard(&mut self, message: &str) {
        let read: Value = serde_json::from_str(message).unwrap_or(Value::Null);
        let kind = read["kind"].as_str().unwrap_or("unreadable");
        self.log.push(format!("{kind} ({} bytes)", message.len()));
        if self.log.len() > 12 {
            self.log.remove(0);
        }
        if kind == "flow" && read["round"].as_u64() == Some(self.round) {
            self.flow = read["flow"].clone();
        }
    }
}
