//! Undo and Redo from the app's Edit menu (or its keys) while a page has the keyboard: the
//! page is asked, and it decides. A text field keeps its own text history; a page with a
//! history of its own takes the command for anything else. The element that takes the
//! commands for a page is tested with the app's own (`page_edits.rs` there), whose tests run
//! with the toolkit's test support: here it would be built into the bare window.

use std::fs;
use std::process::Command;

use helmsmith_test_support::node::node_program;
use helmsmith_web_host::edit::{edit_script, Edit, EDIT_SCRIPT};

#[test]
fn a_page_is_asked_by_name() {
    assert_eq!(
        edit_script(Edit::Undo),
        "if(window.__helmsmithEdit){window.__helmsmithEdit(\"undo\");}"
    );
    assert_eq!(
        edit_script(Edit::Redo),
        "if(window.__helmsmithEdit){window.__helmsmithEdit(\"redo\");}"
    );
}

/// What a page does with each of `asked`, as node runs the edit script in it: the text
/// commands the browser ran, and what the page's own history took.
const PAGE: &str = r#"
const fs = require("fs");
globalThis.window = new EventTarget();
const commands = [];
globalThis.document = { execCommand: (command) => (commands.push(command), true) };
new Function(fs.readFileSync(process.argv[1], "utf8"))();
const ask = (edit) => new Function(edit)();
const [inField, outside] = JSON.parse(process.argv[2]);
// A page with nothing of its own: every command is the text's.
for (const edit of inField) ask(edit);
const plain = [...commands];
commands.length = 0;
// A page with one text field and one history of its own.
let focusInField = true;
const history = [];
window.addEventListener("helmsmith-edit", (event) => {
  if (!focusInField) {
    event.preventDefault();
    history.push(event.detail);
  }
});
for (const edit of inField) ask(edit);
focusInField = false;
for (const edit of outside) ask(edit);
process.stdout.write(JSON.stringify({ plain, commands, history }));
"#;

#[test]
fn a_page_with_a_history_of_its_own_takes_what_its_text_field_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("edit.js");
    fs::write(&script, EDIT_SCRIPT).unwrap();
    let both = [edit_script(Edit::Undo), edit_script(Edit::Redo)];
    let asked = serde_json::json!([both, both]).to_string();
    let out = Command::new(node_program())
        .arg("-e")
        .arg(PAGE)
        .arg(&script)
        .arg(asked)
        .output()
        .unwrap_or_else(|e| panic!("node could not be run: {e}"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        seen,
        serde_json::json!({
            "plain": ["undo", "redo"],
            "commands": ["undo", "redo"],
            "history": ["undo", "redo"],
        })
    );
}
