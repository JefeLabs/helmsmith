//! A page's right-click menu goes by the page's own word. WebKit hands the page a right click
//! only where the page is in front, as it hands it a left click; the page then never opens
//! WebKit's own menu, which can send the selection out of the app, and asks for the app's,
//! where the click was. The app's menu is tested with the app's own tests (`page_edits.rs`).

use std::fs;
use std::process::Command;

use gpui_kit::{point, px};
use helmsmith_test_support::node::node_program;
use helmsmith_web_host::edit::EDIT_SCRIPT;
use helmsmith_web_host::menu::{menu_asked, MESSAGE_MOST};

#[test]
fn a_right_click_the_page_hears_asks_for_the_app_s_menu_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("edit.js");
    fs::write(&script, EDIT_SCRIPT).unwrap();
    let page = r#"
const fs = require("fs");
globalThis.window = new EventTarget();
globalThis.document = { execCommand: () => true };
const said = [];
window.ipc = { postMessage: (message) => said.push(message) };
new Function(fs.readFileSync(process.argv[1], "utf8"))();
// A page that stops the event on its way up lets WebKit's menu through no more.
window.addEventListener("contextmenu", (event) => event.stopPropagation());
const opened = new Event("contextmenu", { cancelable: true });
Object.assign(opened, { clientX: 120.5, clientY: 40 });
window.dispatchEvent(opened);
process.stdout.write(JSON.stringify({ prevented: opened.defaultPrevented, said }));
"#;
    let out = Command::new(node_program())
        .arg("-e")
        .arg(page)
        .arg(&script)
        .output()
        .unwrap_or_else(|e| panic!("node could not be run: {e}"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(seen["prevented"], true);
    let said = seen["said"].as_array().unwrap();
    assert_eq!(said.len(), 1);
    let asked = menu_asked(said[0].as_str().unwrap());
    assert_eq!(asked, Some(point(px(120.5), px(40.))));
}

#[test]
fn only_a_well_formed_request_opens_the_menu() {
    assert_eq!(
        menu_asked(r#"{"kind":"menu","x":0,"y":12}"#),
        Some(point(px(0.), px(12.)))
    );
    for message in [
        r#"{"kind":"ready"}"#,
        r#"{"kind":"menu","x":1}"#,
        r#"{"kind":"menu","x":-1,"y":2}"#,
        r#"{"kind":"menu","x":"1","y":2}"#,
        r#"{"kind":"menu","x":1e40,"y":2}"#,
        "not json",
    ] {
        assert_eq!(menu_asked(message), None, "{message}");
    }
    let long = format!(
        r#"{{"kind":"menu","x":1,"y":2,"pad":"{}"}}"#,
        "x".repeat(MESSAGE_MOST)
    );
    assert_eq!(menu_asked(&long), None);
}

#[test]
fn a_page_with_its_own_menu_is_left_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("edit.js");
    fs::write(&script, EDIT_SCRIPT).unwrap();
    let page = r#"
const fs = require("fs");
globalThis.window = new EventTarget();
globalThis.document = { execCommand: () => true };
const said = [];
window.ipc = { postMessage: (message) => said.push(message) };
new Function(fs.readFileSync(process.argv[1], "utf8"))();
// The page says so as it starts, after the engine's script ran.
window.__helmsmithOwnMenu = true;
const opened = new Event("contextmenu", { cancelable: true });
window.dispatchEvent(opened);
process.stdout.write(JSON.stringify({ prevented: opened.defaultPrevented, said }));
"#;
    let out = Command::new(node_program())
        .arg("-e")
        .arg(page)
        .arg(&script)
        .output()
        .unwrap_or_else(|e| panic!("node could not be run: {e}"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(seen, serde_json::json!({"prevented": false, "said": []}));
}
