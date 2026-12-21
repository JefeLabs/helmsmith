//! A page never opens WebKit's own right-click menu, which can send the selection out of the
//! app: the app draws its own (`PageMenu`, tested with the app's own tests, `page_edits.rs`).

use std::fs;
use std::process::Command;

use helmsmith_test_support::node::node_program;
use helmsmith_web_host::edit::EDIT_SCRIPT;

#[test]
fn a_page_never_opens_webkit_s_own_menu() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("edit.js");
    fs::write(&script, EDIT_SCRIPT).unwrap();
    let page = r#"
const fs = require("fs");
globalThis.window = new EventTarget();
globalThis.document = { execCommand: () => true };
new Function(fs.readFileSync(process.argv[1], "utf8"))();
const opened = new Event("contextmenu", { cancelable: true });
window.dispatchEvent(opened);
process.stdout.write(String(opened.defaultPrevented));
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
    assert_eq!(String::from_utf8_lossy(&out.stdout), "true");
}
