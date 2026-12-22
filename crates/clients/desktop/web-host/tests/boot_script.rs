//! What a document page is given before its own scripts: its theme and a bridge that can only
//! say it is ready. Run in node.

mod common;

use common::run_node;
use helmsmith_center_host::{
    event_push_script, feature_boot, page_boot, FeaturePage, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_protocol::agent_files::{DocumentContent, DocumentRef, FileText};
use helmsmith_protocol::flow_page::FlowPageEvent;
use helmsmith_theme::state::ThemeState;
use helmsmith_theme::tokens::Appearance;
use helmsmith_web_host::boot::boot_script;

fn theme() -> ThemeState {
    ThemeState {
        theme: "smith-dark".into(),
        appearance: Appearance::Dark,
        text_scale: 1.0,
        font: "system".into(),
    }
}

fn boot() -> String {
    let spec = TabSpec {
        id: TabId(1),
        kind: TabKind::Document {
            agent_id: "agent-1".into(),
            document: DocumentRef::File {
                path: "src/login.rs".into(),
            },
        },
        title: "login.rs".into(),
    };
    let boot = page_boot(&spec, 4000, "sekrit-token", &theme(), "helmsmith://app")
        .unwrap_or_else(|e| panic!("no boot: {e}"));
    boot_script(&boot)
}

#[test]
fn the_boot_script_holds_no_token() {
    let script = boot();
    assert!(!script.contains("sekrit-token"));
    assert!(!script.contains("__SMITH_HOST__"));
    assert!(!script.contains("login"));
}

/// The boot script run in a window whose `ipc.postMessage` records, then `then`.
const WINDOW: &str = r#"
const fs = require("fs");
const window = { said: [], heard: {} };
window.ipc = { postMessage: (message) => window.said.push(message) };
window.addEventListener = (type, listener, capture) => {
  (window.heard[type] = window.heard[type] || []).push({ listener, capture });
};
window.fire = (type) => (window.heard[type] || []).forEach((heard) => heard.listener({ type }));
new Function("window", fs.readFileSync(process.argv[1], "utf8"))(window);
"#;

#[test]
fn ready_posts_its_message() {
    let runner = format!(
        "{WINDOW}window.__SMITH_BRIDGE__.ready();\
         process.stdout.write(JSON.stringify({{said: window.said, theme: window.__SMITH_THEME__}}));"
    );
    let seen = run_node(&boot(), &runner);
    assert_eq!(seen["said"], serde_json::json!([r#"{"kind":"ready"}"#]));
    assert_eq!(seen["theme"]["theme"], "smith-dark");
}

#[test]
fn a_press_or_the_keyboard_in_the_page_says_it_was_activated() {
    let runner = format!(
        "{WINDOW}window.fire(\"pointerdown\");window.fire(\"focusin\");window.fire(\"keydown\");\
         const caught = [\"pointerdown\", \"focusin\"].every((type) => window.heard[type].every((h) => h.capture === true));\
         process.stdout.write(JSON.stringify({{said: window.said, caught}}));"
    );
    let seen = run_node(&boot(), &runner);
    let activated = r#"{"kind":"activated"}"#;
    assert_eq!(seen["said"], serde_json::json!([activated, activated]));
    assert_eq!(
        seen["caught"], true,
        "heard on the way down, before the page"
    );
}

#[test]
fn the_bridge_cannot_be_replaced_by_the_page() {
    let runner = format!(
        "{WINDOW}\"use strict\";const kept = window.__SMITH_BRIDGE__;\
         try {{ window.__SMITH_BRIDGE__ = {{}}; }} catch (e) {{}}\
         try {{ delete window.__SMITH_BRIDGE__; }} catch (e) {{}}\
         try {{ kept.ready = () => {{}}; }} catch (e) {{}}\
         window.__SMITH_BRIDGE__.ready();\
         process.stdout.write(JSON.stringify({{same: window.__SMITH_BRIDGE__ === kept, said: window.said.length}}));"
    );
    let seen = run_node(&boot(), &runner);
    assert_eq!(seen, serde_json::json!({"same": true, "said": 1}));
}

#[test]
fn a_document_with_script_breaking_text_arrives_unchanged() {
    let text = "</script>\u{2028}\u{2029}\"'\\`${x}`";
    let event = TabEvent::Document(DocumentContent::File {
        name: "a.txt".into(),
        text: FileText::Text {
            text: text.into(),
            truncated: false,
        },
    });
    let runner = r#"
const fs = require("fs");
const window = {};
window.__helmsmithOnEvent = (event) => { window.got = event; };
const before = Object.keys(globalThis).length;
new Function("window", fs.readFileSync(process.argv[1], "utf8"))(window);
process.stdout.write(JSON.stringify({
  text: window.got.data.text.text,
  keys: Object.keys(window).sort(),
  globals: Object.keys(globalThis).length - before,
}));
"#;
    let seen = run_node(&event_push_script(&event), runner);
    assert_eq!(seen["text"], text);
    assert_eq!(
        seen["keys"],
        serde_json::json!(["__helmsmithOnEvent", "got"])
    );
    assert_eq!(seen["globals"], 0);
}

/// A flow page's boot: its theme and the bridge, nothing of the flow and no token.
fn flow_boot() -> String {
    let spec = TabSpec {
        id: TabId(2),
        kind: TabKind::Feature {
            page: FeaturePage::Flow,
            key: "6d1f0d4e-27a4-4f3c-9c1e-0b8f1f8b2c11".into(),
        },
        title: "Flow: review-and-ship".into(),
    };
    let boot =
        feature_boot(&spec, &theme(), "helmsmith://app").unwrap_or_else(|e| panic!("no boot: {e}"));
    boot_script(&boot)
}

#[test]
fn a_flow_page_sends_its_messages_as_json() {
    let script = flow_boot();
    assert!(!script.contains("__SMITH_HOST__") && !script.contains("6d1f0d4e"));
    let runner = format!(
        "{WINDOW}window.__SMITH_BRIDGE__.send({{kind: \"typing\", round: 1, text: \"é</script>\"}});\
         process.stdout.write(JSON.stringify({{said: window.said}}));"
    );
    let seen = run_node(&script, &runner);
    let said = seen["said"][0].as_str().unwrap_or_default();
    let message: serde_json::Value =
        serde_json::from_str(said).unwrap_or_else(|e| panic!("not JSON: {e}"));
    assert_eq!(
        message,
        serde_json::json!({"kind": "typing", "round": 1, "text": "é</script>"})
    );
}

#[test]
fn a_flow_with_script_breaking_text_arrives_unchanged() {
    let text = "</script>\u{2028}\u{2029}\"'\\`${x}`";
    let flow = serde_json::json!({
        "id": "review-and-ship",
        "nodes": [{ "id": "build", "kind": "agent",
                    "config": { "agent": { "id": "build", "systemPrompt": text } } }],
        "edges": []
    });
    let event = TabEvent::Flow(FlowPageEvent::Open {
        round: 1,
        flow,
        layout: Default::default(),
        read_only: false,
    });
    let runner = r#"
const fs = require("fs");
const window = {};
window.__helmsmithOnEvent = (event) => { window.got = event; };
new Function("window", fs.readFileSync(process.argv[1], "utf8"))(window);
process.stdout.write(JSON.stringify({
  type: window.got.type,
  prompt: window.got.data.flow.nodes[0].config.agent.systemPrompt,
}));
"#;
    let seen = run_node(&event_push_script(&event), runner);
    assert_eq!(seen["type"], "flow");
    assert_eq!(seen["prompt"], text);
}
