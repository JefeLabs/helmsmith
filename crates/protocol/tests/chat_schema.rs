//! The chat schema and its golden stream: every line of the golden is valid
//! against the schema, reads back as a frame that writes the same JSON, and
//! the golden holds every frame type and every written kind.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use helmsmith_protocol::chat::{ChatFrame, TURN_FAILED};
use helmsmith_protocol::ids::MessageId;
use helmsmith_protocol::parts::PartKind;
use serde_json::{json, Value};

/// The repository's folder: the nearest folder above this crate that holds
/// both `Cargo.lock` and a `Cargo.toml` with `[workspace]`.
fn repo_root() -> PathBuf {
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

fn schema() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("chat-schema.json");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("chat-schema.json is not JSON: {e}"))
}

fn validator() -> jsonschema::Validator {
    let schema = schema();
    assert_eq!(
        schema["$schema"],
        json!("https://json-schema.org/draft/2020-12/schema"),
        "the validator below is the draft the schema names"
    );
    jsonschema::draft202012::new(&schema)
        .unwrap_or_else(|e| panic!("chat-schema.json is not a schema: {e}"))
}

/// The golden's lines, each read as JSON.
fn golden() -> Vec<Value> {
    let path = repo_root().join("crates/daemons/runtime/tests/fixtures/chat_golden.jsonl");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    assert!(text.ends_with('\n'));
    text.lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| panic!("a golden line is not JSON: {e}"))
        })
        .collect()
}

#[test]
fn every_golden_line_is_valid_against_the_chat_schema() {
    let validator = validator();
    let lines = golden();
    assert!(!lines.is_empty());
    for line in lines {
        let errors: Vec<String> = validator
            .iter_errors(&line)
            .map(|e| e.to_string())
            .collect();
        assert!(errors.is_empty(), "{line}: {errors:?}");
        let frame: ChatFrame = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(serde_json::to_value(&frame).unwrap(), line);
    }
}

#[test]
fn the_golden_holds_every_frame_and_every_kind() {
    let lines = golden();
    let types: BTreeSet<&str> = lines
        .iter()
        .map(|line| line["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ChatFrame::TYPES.into_iter().collect());

    let kinds: BTreeSet<Option<&str>> = lines
        .iter()
        .filter(|line| line["type"] == "part")
        .map(|line| line["message"]["kind"].as_str())
        .collect();
    let mut expected: BTreeSet<Option<&str>> =
        PartKind::ALL.iter().map(|k| Some(k.as_str())).collect();
    // A bare tool line, stored with no kind.
    expected.insert(None);
    assert_eq!(kinds, expected);

    // The user's row is stored before its turn begins.
    let first_start = lines
        .iter()
        .position(|line| line["type"] == "turn_started")
        .unwrap();
    let turn = &lines[first_start]["turn"];
    let user_row = lines
        .iter()
        .position(|line| line["type"] == "part" && line["message"]["id"] == *turn)
        .unwrap();
    assert_eq!(lines[user_row]["message"]["role"], "user");
    assert!(user_row < first_start);
}

#[test]
fn the_golden_holds_three_endings() {
    let endings: Vec<Value> = golden()
        .into_iter()
        .filter(|line| line["type"] == "turn_ended")
        .collect();
    let outcomes: Vec<&str> = endings
        .iter()
        .map(|line| line["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(outcomes, ["completed", "stopped", "failed"]);
    for ending in &endings {
        let failed = ending["outcome"] == "failed";
        assert_eq!(ending.get("error").is_some(), failed, "{ending}");
    }
    assert_eq!(endings[2]["error"]["code"], TURN_FAILED);
}

#[test]
fn a_part_of_the_wrong_shape_fails_the_schema() {
    let validator = validator();
    let mut call = golden()
        .into_iter()
        .find(|line| line["type"] == "part" && line["message"]["kind"] == "tool_call")
        .unwrap();
    assert!(validator.is_valid(&call));
    let ask = golden()
        .into_iter()
        .find(|line| line["type"] == "part" && line["message"]["kind"] == "ask")
        .unwrap();
    call["message"]["part"] = ask["message"]["part"].clone();
    assert!(!validator.is_valid(&call), "{call}");
}

#[test]
fn a_frame_prints_no_text() {
    let frame = ChatFrame::PartDelta {
        id: MessageId::new(),
        text: "secret-delta".into(),
    };
    let shown = format!("{frame:?}");
    assert!(!shown.contains("secret-delta"), "{shown}");
    assert!(shown.contains("PartDelta"), "{shown}");
}
