//! Crate-graph smoke test for the native UI stack.
//!
//! Building and opening a window is not a test (it needs a desktop session).
//! Instead this checks, from `cargo metadata` alone, that the workspace
//! resolves exactly one GPUI core (`gpui-pre`, the snapshot `gpui-kit`
//! pins), that the `helmsmith-desktop-app` package has the `helmsmith`
//! binary target, and that the client layer stays usable from an app that
//! is not this one.

use std::collections::{BTreeSet, HashMap};
use std::process::Command;

use serde_json::Value;

fn metadata() -> Value {
    let workspace_manifest = helmsmith_test_support::repo_root().join("Cargo.toml");
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--manifest-path",
        ])
        .arg(&workspace_manifest)
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata emits JSON")
}

fn packages(meta: &Value) -> &[Value] {
    meta["packages"].as_array().expect("packages array")
}

#[test]
fn graph_resolves_a_single_gpui_core() {
    let meta = metadata();
    let versions: Vec<&str> = packages(&meta)
        .iter()
        .filter(|p| p["name"] == "gpui-pre")
        .map(|p| p["version"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(
        versions.len(),
        1,
        "expected exactly one gpui-pre in the graph, found {versions:?}"
    );
}

/// `gpui-fast` (an alternative GPUI engine) shows up in `Cargo.lock` and in
/// `cargo metadata` as an optional dependency of `gpui-kit`, but is built only
/// when `gpui-kit`'s `gpui-fast` feature is on. Keep it off: one engine.
#[test]
fn gpui_kit_stays_on_the_upstream_engine() {
    let meta = metadata();
    let kit_id = packages(&meta)
        .iter()
        .find(|p| p["name"] == "gpui-kit")
        .and_then(|p| p["id"].as_str())
        .expect("gpui-kit is in the graph");
    let node = meta["resolve"]["nodes"]
        .as_array()
        .expect("resolve nodes")
        .iter()
        .find(|n| n["id"] == kit_id)
        .expect("gpui-kit has a resolve node");
    let features: Vec<&str> = node["features"]
        .as_array()
        .expect("features array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !features.contains(&"gpui-fast"),
        "gpui-kit's gpui-fast feature is on: {features:?}"
    );
}

#[test]
fn the_app_binary_target_is_helmsmith() {
    let meta = metadata();
    let host = packages(&meta)
        .iter()
        .find(|p| p["name"] == "helmsmith-desktop-app")
        .expect("helmsmith-desktop-app package is a workspace member");
    let has_bin = host["targets"]
        .as_array()
        .expect("targets array")
        .iter()
        .any(|t| {
            t["name"] == "helmsmith"
                && t["kind"]
                    .as_array()
                    .is_some_and(|k| k.iter().any(|k| k == "bin"))
        });
    assert!(
        has_bin,
        "helmsmith-desktop-app has no binary target named helmsmith"
    );
}

/// Whether the client layer may never depend on `name`, at any depth: a
/// GPUI crate, the daemon's kernel, the desktop's screen capture or a
/// window crate.
fn refused_in_the_client_layer(name: &str) -> bool {
    name.contains("gpui")
        || name == "helmsmith-kernel"
        || name == "helmsmith-capture"
        || name.starts_with("helmsmith-window")
}

/// The names of every package `from` (a package's name) reaches over
/// normal dependencies, at any depth, in the resolved graph of `meta`:
/// never over a dev or a build dependency.
fn normal_tree(meta: &Value, from: &str) -> BTreeSet<String> {
    let names: HashMap<&str, &str> = packages(meta)
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, p["name"].as_str()?)))
        .collect();
    let nodes: HashMap<&str, &Value> = meta["resolve"]["nodes"]
        .as_array()
        .unwrap_or_else(|| panic!("cargo metadata has no resolved graph"))
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let start = packages(meta)
        .iter()
        .find(|p| p["name"] == from && p["source"].is_null())
        .and_then(|p| p["id"].as_str())
        .unwrap_or_else(|| panic!("{from} is not a package of the workspace"));
    let mut seen = BTreeSet::from([start]);
    let mut next = vec![start];
    while let Some(id) = next.pop() {
        let deps = nodes[id]["deps"]
            .as_array()
            .unwrap_or_else(|| panic!("{} has no deps in the graph", names[id]));
        for dep in deps {
            let normal = dep["dep_kinds"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k["kind"].is_null()));
            let Some(dep_id) = dep["pkg"].as_str() else {
                continue;
            };
            if normal && seen.insert(dep_id) {
                next.push(dep_id);
            }
        }
    }
    seen.remove(start);
    seen.iter().map(|id| names[id].to_owned()).collect()
}

/// The client layer (the client, the desktop model and every feature's
/// model) depends on no GPUI crate, kernel, screen capture or window
/// crate, so a Tauri app's Rust side can use it.
#[test]
fn the_client_layer_reaches_no_desktop_only_crate() {
    let meta = metadata();
    let layer: Vec<&str> = packages(&meta)
        .iter()
        .filter(|p| p["source"].is_null())
        .filter_map(|p| p["name"].as_str())
        .filter(|name| *name == "helmsmith-client" || name.ends_with("-model"))
        .collect();
    // When this was written the layer was the client, the desktop model and
    // twelve features' models.
    assert!(
        layer.contains(&"helmsmith-client")
            && layer.contains(&"helmsmith-desktop-model")
            && layer.len() >= 14,
        "the client layer was not found: {layer:?}"
    );
    let mut found = Vec::new();
    for package in &layer {
        for name in normal_tree(&meta, package) {
            if refused_in_the_client_layer(&name) {
                found.push(format!("{package} -> {name}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the client layer reaches a desktop-only crate:\n{}",
        found.join("\n")
    );
    // The same walk from the shell, which draws with GPUI, finds it, and
    // not the shell's test helpers, a dev-dependency.
    let shell = normal_tree(&meta, "helmsmith-desktop");
    assert!(
        shell.contains("gpui-kit") && !shell.contains("helmsmith-test-support"),
        "the walk from the shell does not reach gpui-kit over normal edges only"
    );
}

/// The chat adapters are for web clients and a Tauri app: the client and the
/// desktop never depend on them, at any depth. The daemon's agents service,
/// which serves them, does.
#[test]
fn the_desktop_and_the_client_never_reach_the_chat_adapters() {
    let meta = metadata();
    for package in [
        "helmsmith-client",
        "helmsmith-desktop-model",
        "helmsmith-desktop",
        "helmsmith-desktop-app",
    ] {
        assert!(
            !normal_tree(&meta, package).contains("helmsmith-chat-adapters"),
            "{package} reaches helmsmith-chat-adapters"
        );
    }
    assert!(
        normal_tree(&meta, "helmsmith-agents-service").contains("helmsmith-chat-adapters"),
        "the walk from the agents service does not find the adapters it uses"
    );
}
