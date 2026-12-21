//! What the web host's node tests share.

use std::process::Command;

use helmsmith_test_support::node::node_program;

/// Runs `runner` in node with `code` written to a file in a temporary folder and its path as
/// the script's first argument; the JSON it printed. Fails with node's error output.
pub fn run_node(code: &str, runner: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let path = dir.path().join("code.js");
    std::fs::write(&path, code).unwrap_or_else(|e| panic!("the script was not written: {e}"));
    let out = Command::new(node_program())
        .arg("-e")
        .arg(runner)
        .arg(&path)
        .output()
        .unwrap_or_else(|e| panic!("node could not be run: {e}"));
    assert!(
        out.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("node printed no JSON: {e}"))
}
