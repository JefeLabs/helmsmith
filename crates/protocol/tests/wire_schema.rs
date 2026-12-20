use std::fs;
use std::path::{Path, PathBuf};

use helmsmith_protocol::agent::{Agent, ChatMessage, Isolation};
use helmsmith_protocol::daemon::{DaemonVersion, ErrorBody, Health};
use helmsmith_protocol::event::Event;
use sha2::{Digest as _, Sha256};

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

#[test]
fn wire_schema_hash_matches_checked_in_schema() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema_bytes = fs::read(manifest.join("wire-schema.json")).unwrap();
    let digest = Sha256::digest(&schema_bytes);
    let expected: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(helmsmith_protocol::WIRE_SCHEMA_HASH, expected);
    assert_eq!(helmsmith_protocol::WIRE_SCHEMA_HASH.len(), 16);

    let v = DaemonVersion::this_build();
    assert_eq!(
        v.schema_hash.as_deref(),
        Some(helmsmith_protocol::WIRE_SCHEMA_HASH)
    );
    assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));
}

#[test]
fn golden_wire_fixtures_deserialize_into_core_types() {
    let golden_text = fs::read_to_string(
        repo_root().join("crates/daemons/runtime/tests/fixtures/wire_golden.json"),
    )
    .unwrap();
    let doc: serde_json::Value = serde_json::from_str(&golden_text).unwrap();

    let agents: Vec<Agent> = serde_json::from_value(doc["agents"].clone()).unwrap();
    assert_eq!(agents.len(), 8);
    let containers: Vec<&Agent> = agents
        .iter()
        .filter(|a| a.isolation == Isolation::Container)
        .collect();
    assert_eq!(containers.len(), 1);
    assert!(agents
        .iter()
        .filter(|a| a.isolation != Isolation::Container)
        .all(|a| a.isolation == Isolation::Worktree));
    let delivery = containers[0].delivery.as_ref().unwrap();
    assert!(delivery.commit.len() == 40 && delivery.commit.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(agents
        .iter()
        .filter(|a| a.isolation != Isolation::Container)
        .all(|a| a.delivery.is_none()));
    for agent in doc["agents"].as_array().unwrap() {
        assert!(
            agent.get("isolation").is_some()
                && agent.get("delivery").is_some()
                && agent.get("sandbox").is_some(),
            "{agent}"
        );
    }
    // Exactly one golden agent is sandboxed, and its sandbox reads back.
    let sandboxed: Vec<&Agent> = agents.iter().filter(|a| a.sandbox.is_some()).collect();
    assert_eq!(sandboxed.len(), 1);
    assert_eq!(
        sandboxed[0].sandbox,
        Some(helmsmith_protocol::sandbox::AgentSandbox {
            provider: helmsmith_protocol::sandbox::SandboxKind::StrandsBox,
            policy: Some(helmsmith_protocol::sandbox::BoxPolicy::Scoped),
        })
    );

    let messages: Vec<ChatMessage> = serde_json::from_value(doc["messages"].clone()).unwrap();
    assert_eq!(messages.len(), 3);

    let events: Vec<Event> = serde_json::from_value(doc["events"].clone()).unwrap();
    assert_eq!(events.len(), 4);

    let err: ErrorBody = serde_json::from_value(doc["error"].clone()).unwrap();
    assert_eq!(err.error, "not_found");

    let health: Health = serde_json::from_value(doc["health"].clone()).unwrap();
    assert_eq!(
        health.schema_hash.as_deref(),
        Some(helmsmith_protocol::WIRE_SCHEMA_HASH)
    );
}
