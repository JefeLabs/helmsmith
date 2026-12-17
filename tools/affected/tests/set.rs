//! The affected check's set: which crates a change selects, and when it asks
//! for the full check instead. The fixture is a made-up Cargo workspace:
//! `shop-model`; `shop-service` on it; `shop-app` on `shop-service`;
//! `shop-cli`, which nothing depends on; and `shop-fake`, a binary that
//! `shop-app`'s tests run, joined to it by an extra edge.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use affected::{
    crates_missing_an_edge, read_config, verdict, workspace_from_metadata, Change, Config,
    FullReason, LayoutRule, Verdict, Workspace,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn fixture(name: &str) -> String {
    let path = Path::new(FIXTURES).join(name);
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading the fixture {name}: {e}"))
}

fn shop() -> Workspace {
    workspace_from_metadata(&fixture("metadata.json"), Path::new("/path/to/shop"))
        .unwrap_or_else(|e| panic!("reading the shop's metadata: {e}"))
}

fn config(text: &str) -> Config {
    read_config(text).unwrap_or_else(|e| panic!("reading the config: {e}"))
}

fn shop_config() -> Config {
    config(
        r#"
extra-edges = [
    ["shop-app", "shop-app"],
    ["shop-cli", "shop-cli"],
    ["shop-fake", "shop-app"],
]
"#,
    )
}

fn file(path: &str) -> Change {
    Change {
        path: PathBuf::from(path),
        before: None,
        after: None,
    }
}

fn texts(path: &str, before: String, after: String) -> Change {
    Change {
        path: PathBuf::from(path),
        before: Some(before),
        after: Some(after),
    }
}

fn set<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.into_iter().map(String::from).collect()
}

fn shop_verdict(changes: &[Change], rule: LayoutRule) -> Verdict {
    verdict(&shop(), &shop_config(), changes, rule)
}

#[test]
fn a_change_in_a_crate_selects_it_and_every_crate_above_it() {
    assert_eq!(
        shop_verdict(&[file("crates/shop-model/src/lib.rs")], LayoutRule::Full),
        Verdict::Crates(set(["shop-model", "shop-service", "shop-app"]))
    );
}

#[test]
fn an_extra_edge_selects_the_crate_whose_tests_run_the_binary() {
    let changes = [file("tools/shop-fake/src/main.rs")];
    assert_eq!(
        shop_verdict(&changes, LayoutRule::Full),
        Verdict::Crates(set(["shop-fake", "shop-app"]))
    );
    // Without the edge, Cargo alone sees no crate above it.
    assert_eq!(
        verdict(&shop(), &config(""), &changes, LayoutRule::Full),
        Verdict::Crates(set(["shop-fake"]))
    );
}

#[test]
fn a_lock_change_is_a_full_check_under_the_literal_rule() {
    let lock = texts(
        "Cargo.lock",
        fixture("Cargo.lock.before"),
        fixture("Cargo.lock.after"),
    );
    assert_eq!(
        shop_verdict(&[lock], LayoutRule::Full),
        Verdict::Full(FullReason::Lock)
    );
}

#[test]
fn a_build_script_toolchain_or_cargo_config_change_is_a_full_check() {
    let cases = [
        (
            "crates/shop-model/build.rs",
            FullReason::BuildScript(PathBuf::from("crates/shop-model/build.rs")),
        ),
        ("rust-toolchain.toml", FullReason::Toolchain),
        (".cargo/config.toml", FullReason::CargoConfig),
    ];
    for (path, reason) in cases {
        assert_eq!(
            shop_verdict(&[file(path)], LayoutRule::Affected),
            Verdict::Full(reason),
            "{path}"
        );
    }
}

#[test]
fn a_change_to_the_check_tool_itself_is_a_full_check() {
    assert_eq!(
        shop_verdict(&[file("tools/affected/src/set.rs")], LayoutRule::Affected),
        Verdict::Full(FullReason::CheckTool)
    );
    // Its config is not the tool: a move edits it, and the tool's own tests
    // read it.
    assert_eq!(
        shop_verdict(
            &[file("tools/affected/affected.toml")],
            LayoutRule::Affected
        ),
        Verdict::Nothing
    );
}

#[test]
fn a_move_is_a_layout_change_when_the_rule_allows_it() {
    // `shop-service` moved from `services/` to `crates/`, and its lock entry
    // gained a dependency the lock already held.
    let changes = [
        texts(
            "Cargo.toml",
            fixture("Cargo.toml.before"),
            fixture("Cargo.toml.after"),
        ),
        texts(
            "Cargo.lock",
            fixture("Cargo.lock.before"),
            fixture("Cargo.lock.after"),
        ),
    ];
    assert_eq!(
        shop_verdict(&changes, LayoutRule::Affected),
        Verdict::Crates(set(["shop-service", "shop-app"]))
    );
    // Each file alone says the same.
    for one in changes.chunks(1) {
        assert_eq!(
            shop_verdict(one, LayoutRule::Affected),
            Verdict::Crates(set(["shop-service", "shop-app"])),
            "{}",
            one[0].path.display()
        );
    }
    assert_eq!(
        shop_verdict(&changes, LayoutRule::Full),
        Verdict::Full(FullReason::WorkspaceManifest)
    );
}

#[test]
fn a_registry_package_change_in_the_lock_is_never_a_layout_change() {
    let before = fixture("Cargo.lock.before");
    let after = before.replace("version = \"1.0.200\"", "version = \"1.0.201\"");
    assert_ne!(before, after, "the fixture holds serde 1.0.200");
    assert_eq!(
        shop_verdict(&[texts("Cargo.lock", before, after)], LayoutRule::Affected),
        Verdict::Full(FullReason::Lock)
    );
}

#[test]
fn a_crate_with_no_dependents_missing_from_the_extra_edges_is_named() {
    let config_without_cli = config(
        r#"
extra-edges = [
    ["shop-app", "shop-app"],
    ["shop-fake", "shop-app"],
]
"#,
    );
    assert_eq!(
        crates_missing_an_edge(&shop(), &config_without_cli),
        vec!["shop-cli".to_string()]
    );
}

#[test]
fn a_file_outside_every_crate_selects_nothing() {
    assert_eq!(
        shop_verdict(&[file("docs/guide.md")], LayoutRule::Full),
        Verdict::Nothing
    );
}

/// `repo-metadata.json` is this repository's `cargo metadata --no-deps
/// --format-version 1`, cut to what the check reads, with the repository's
/// folder written `/path/to/repo` (no one's home folder goes into the
/// repository). A change to the crates' layout regenerates it, from the
/// repository's root:
///
/// ```text
/// cargo metadata --no-deps --format-version 1 | jq --arg root "$PWD" '{workspace_root, packages: [.packages[] | {name, manifest_path, dependencies: [.dependencies[] | select(.path) | {name, kind, path}]}]} | walk(if type == "string" and startswith($root) then "/path/to/repo" + ltrimstr($root) else . end)' > tools/affected/tests/fixtures/repo-metadata.json
/// ```
#[test]
fn this_repository_s_config_names_every_crate_with_no_dependents() {
    let ws = workspace_from_metadata(&fixture("repo-metadata.json"), Path::new("/path/to/repo"))
        .unwrap_or_else(|e| {
            panic!("reading repo-metadata.json (regenerate it as this test's comment says): {e}")
        });
    let toml = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/affected.toml"))
        .unwrap_or_else(|e| panic!("reading affected.toml: {e}"));
    let missing = crates_missing_an_edge(&ws, &config(&toml));
    assert!(
        missing.is_empty(),
        "crates nothing depends on, missing from affected.toml's extra edges: {missing:?}"
    );
}
