//! What the encoders' tests share: the repository's folders, one small part
//! of every kind, running a script of frames through an encoder, and the
//! goldens' check.

#![allow(dead_code)]

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

use helmsmith_chat_adapters::{ChatEncoder, Flow, FrameView, RowView};
use helmsmith_protocol::agent::{Role, TurnMode};
use helmsmith_protocol::chat::{LiveKind, TurnError, TurnOutcome};
use helmsmith_protocol::parts::PartKind;
use serde_json::{json, Value};

/// The repository's folder: the nearest folder above this crate that holds
/// both `Cargo.lock` and a `Cargo.toml` with `[workspace]`.
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.join("Cargo.lock").is_file()
                && fs::read_to_string(dir.join("Cargo.toml"))
                    .is_ok_and(|text| text.contains("[workspace]"))
        })
        .map(Path::to_path_buf)
        .unwrap_or_else(|| panic!("no Cargo workspace root above {}", env!("CARGO_PKG_NAME")))
}

/// The daemon's fixtures, where the AI SDK goldens live.
pub fn daemon_fixtures() -> PathBuf {
    repo_root().join("crates/daemons/runtime/tests/fixtures")
}

/// This crate's own fixtures.
pub fn own_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// One small part of `kind`, valid for its shape; `null` for a text, which
/// has none, and an unknown shape for `Unknown`. Every object's keys are in
/// sorted order, so the bytes are the same whether or not `serde_json`
/// keeps insertion order.
pub fn example(kind: PartKind) -> Value {
    match kind {
        PartKind::Text => Value::Null,
        PartKind::Thought => json!({
            "_meta": {"more": false}, "durationMs": 6000, "estimatedTokens": 240,
            "text": "Reading the tests first."
        }),
        PartKind::ToolCall => json!({
            "_meta": {"more": false, "tool": "Bash"},
            "content": [{"content": {"text": "test result: ok. 12 passed", "type": "text"}, "type": "content"}],
            "kind": "execute", "locations": [], "rawInput": {"command": "cargo test"},
            "status": "completed", "title": "cargo test", "toolCallId": "toolu_01"
        }),
        PartKind::Plan => json!({
            "_meta": {"more": false}, "content": "# Plan\n\n1. Run the tests.\n",
            "path": null, "planId": "toolu_02", "type": "markdown"
        }),
        PartKind::Todo => json!({
            "_meta": {"counts": {"all": 1, "done": 1, "inProgress": 0}, "more": false},
            "entries": [{"_meta": {"taskId": "1"}, "content": "Run the tests",
                         "priority": "medium", "status": "completed"}]
        }),
        PartKind::Artifact => json!({
            "_meta": {"more": false, "relativePath": "report.md"}, "mimeType": "text/markdown",
            "name": "report.md", "size": 12, "type": "resource_link",
            "uri": "file:///path/to/repo/report.md"
        }),
        PartKind::Notice => json!({
            "_meta": {"more": false, "source": "sandbox"}, "severity": "info",
            "title": "The branch is behind."
        }),
        PartKind::Approval => json!({
            "_meta": {"more": false}, "state": "waiting",
            "subject": {"id": "77777777-7777-4777-8777-777777770001", "planDigest": "sha256:ab12",
                        "type": "action_run"},
            "summary": "Merges the branch into main.", "title": "Merge octo/alpha#12"
        }),
        PartKind::Ask => {
            json!({"_meta": {"more": false}, "question": "Which branch?", "state": "waiting"})
        }
        PartKind::Step => json!({
            "_meta": {"more": false}, "attempt": 1, "kind": "agent",
            "runId": "77777777-7777-4777-8777-777777770002", "state": "running", "step": "review"
        }),
        PartKind::Task => json!({
            "_meta": {"more": false}, "intentId": "77777777-7777-4777-8777-777777770003",
            "state": "queued", "title": "Add the export button"
        }),
        PartKind::Unknown => json!({"series": [1, 2, 3]}),
    }
}

/// The plain line a row of `kind` holds, as the daemon writes it.
pub fn plain_line(kind: PartKind) -> &'static str {
    match kind {
        PartKind::Text => "All 12 tests pass.",
        PartKind::Thought => "Thought for 6 s",
        PartKind::ToolCall => "Bash: cargo test",
        PartKind::Plan => "Plan",
        PartKind::Todo => "To-do: 1 of 1 done",
        PartKind::Artifact => "Artifact: report.md",
        PartKind::Notice => "The branch is behind.",
        PartKind::Approval => "Merge octo/alpha#12",
        PartKind::Ask => "Which branch?",
        PartKind::Step => "review",
        PartKind::Task => "Add the export button",
        PartKind::Unknown => "A chart",
    }
}

/// `text` as a borrowed id.
pub fn id(text: &str) -> Cow<'_, str> {
    Cow::Borrowed(text)
}

/// A stored row of the script: `id`, `seq`, at `rev`, of `kind`.
pub fn row<'a>(
    row_id: &'a str,
    seq: u64,
    rev: u64,
    role: Role,
    kind: Option<PartKind>,
    text: &'a str,
    part: Option<&'a Value>,
) -> FrameView<'a> {
    FrameView::Part(RowView {
        id: id(row_id),
        seq,
        rev,
        role,
        kind,
        text,
        part,
        open: false,
    })
}

pub fn started(of: &str, kind: LiveKind) -> FrameView<'_> {
    FrameView::PartStarted { id: id(of), kind }
}

pub fn delta<'a>(of: &'a str, text: &'a str) -> FrameView<'a> {
    FrameView::PartDelta { id: id(of), text }
}

pub fn turn_started(turn: &str) -> FrameView<'_> {
    FrameView::TurnStarted {
        turn: id(turn),
        mode: TurnMode::Agent,
    }
}

pub fn ended<'a>(
    turn: &'a str,
    outcome: TurnOutcome,
    error: Option<&'a TurnError>,
) -> FrameView<'a> {
    FrameView::TurnEnded {
        turn: id(turn),
        outcome,
        error,
    }
}

/// `encoder` opened, then given `frames`: the bytes it gave. The last frame
/// ends the stream, and no other does.
pub fn encode(encoder: &mut impl ChatEncoder, frames: &[FrameView<'_>]) -> String {
    let mut out = Vec::new();
    encoder.open(&mut out);
    for (n, frame) in frames.iter().enumerate() {
        let flow = encoder.frame(frame, &mut out);
        let last = n + 1 == frames.len();
        assert_eq!(flow == Flow::Done, last, "frame {n} of {}", frames.len());
    }
    out.concat()
}

/// Compares `got` with the golden `path` byte for byte. With
/// `UPDATE_GOLDEN` set to the golden's file name, and only then, writes it
/// instead; `frozen` goldens are never written.
pub fn check_golden(path: &Path, got: &str, frozen: bool) {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_else(|| panic!("{} has no file name", path.display()));
    if !frozen && std::env::var("UPDATE_GOLDEN").as_deref() == Ok(name) {
        fs::write(path, got).unwrap_or_else(|e| panic!("{name} was not written: {e}"));
        return;
    }
    let want = fs::read_to_string(path).unwrap_or_else(|e| panic!("{name} did not read: {e}"));
    assert!(
        got == want,
        "{name} differs from what the script gives:\n{got}"
    );
}

/// The JSON of each `data:` line of `out`, `[DONE]` as a string.
pub fn events(out: &str) -> Vec<Value> {
    out.split("\n\n")
        .filter_map(|event| event.strip_prefix("data: "))
        .map(|data| match data {
            "[DONE]" => Value::String(data.into()),
            data => serde_json::from_str(data)
                .unwrap_or_else(|e| panic!("a data line is not JSON: {e}")),
        })
        .collect()
}

/// Each event's type, `[DONE]` as itself.
pub fn types(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| {
            event
                .as_str()
                .or(event["type"].as_str())
                .unwrap_or_else(|| panic!("an event has no type: {event}"))
        })
        .collect()
}
