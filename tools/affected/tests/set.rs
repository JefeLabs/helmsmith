//! The affected check's set: which crates a change selects, and when it asks
//! for the full check instead. The fixture is a made-up Cargo workspace:
//! `shop-model`; `shop-service` on it; `shop-app` on `shop-service`;
//! `shop-cli`, which nothing depends on; and `shop-fake`, a binary that
//! `shop-app`'s tests run, joined to it by an extra edge. The later tests
//! read this repository's own config and a saved copy of its metadata.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use affected::{
    crates_missing_an_edge, read_config, verdict, workspace_from_metadata, Change, Config,
    CrateInfo, FullReason, LayoutRule, TestTarget, Verdict, Workspace,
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

[readers]
"design/**/*.json" = ["shop-model"]

[ignore]
paths = ["**/*.md"]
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

/// A crate of a Cargo workspace made up in a test.
fn krate(name: &str, dir: &str, deps: &[&str]) -> CrateInfo {
    CrateInfo {
        name: name.to_owned(),
        dir: PathBuf::from(dir),
        deps: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        feature_deps: Vec::new(),
    }
}

/// This repository, as `repo-metadata.json` saved it.
fn repo() -> Workspace {
    workspace_from_metadata(&fixture("repo-metadata.json"), Path::new("/path/to/repo"))
        .unwrap_or_else(|e| {
            panic!(
                "reading repo-metadata.json (regenerate it as the comment on \
                 this_repository_s_config_names_every_crate_with_no_dependents says): {e}"
            )
        })
}

fn repo_config() -> Config {
    let toml = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/affected.toml"))
        .unwrap_or_else(|e| panic!("reading affected.toml: {e}"));
    config(&toml)
}

fn repo_verdict(path: &str) -> Verdict {
    verdict(&repo(), &repo_config(), &[file(path)], LayoutRule::Full)
}

/// The crates a change to `path` selects in this repository.
fn repo_selects(path: &str) -> BTreeSet<String> {
    match repo_verdict(path) {
        Verdict::Crates(crates) => crates,
        other => panic!("{path} selects no crates: {other:?}"),
    }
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
    // Its config is not the tool: a move edits it. It selects the tool's
    // crate, whose tests read it.
    assert_eq!(
        repo_verdict("tools/affected/affected.toml"),
        Verdict::Crates(set(["affected"]))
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
fn an_ignored_file_outside_every_crate_selects_nothing() {
    assert_eq!(
        shop_verdict(&[file("docs/guide.md")], LayoutRule::Full),
        Verdict::Nothing
    );
}

#[test]
fn an_unknown_file_outside_every_crate_is_a_full_check() {
    // The tool cannot tell what reads it, so it checks everything.
    for path in ["clippy.toml", "scripts/release.sh", "design/tokens/a.css"] {
        assert_eq!(
            shop_verdict(&[file(path)], LayoutRule::Full),
            Verdict::Full(FullReason::UnknownFile(PathBuf::from(path))),
            "{path}"
        );
    }
}

#[test]
fn a_file_a_crate_reads_from_outside_its_folder_selects_that_crate() {
    assert_eq!(
        shop_verdict(&[file("design/tokens/colors.json")], LayoutRule::Full),
        Verdict::Crates(set(["shop-model", "shop-service", "shop-app"]))
    );
}

#[test]
fn a_cycle_of_dependencies_selects_each_crate_once_and_ends() {
    let ws = Workspace {
        crates: vec![
            krate("a", "crates/a", &["b"]),
            krate("b", "crates/b", &["a"]),
            krate("c", "crates/c", &["a"]),
        ],
    };
    for path in ["crates/a/src/lib.rs", "crates/b/src/lib.rs"] {
        assert_eq!(
            verdict(&ws, &config(""), &[file(path)], LayoutRule::Full),
            Verdict::Crates(set(["a", "b", "c"])),
            "{path}"
        );
    }
}

#[test]
fn a_crate_that_depends_on_itself_still_selects_the_crates_above_it() {
    // As the server and the app do, for their own test features.
    let ws = Workspace {
        crates: vec![
            krate("server", "crates/server", &["server"]),
            krate("daemon", "crates/daemon", &["server"]),
        ],
    };
    assert_eq!(
        verdict(
            &ws,
            &config(""),
            &[file("crates/server/src/lib.rs")],
            LayoutRule::Full
        ),
        Verdict::Crates(set(["server", "daemon"]))
    );
    // And it still counts as having no dependents.
    assert_eq!(
        crates_missing_an_edge(&ws, &config("")),
        vec!["daemon".to_string()]
    );
}

#[test]
fn a_file_belongs_to_the_innermost_crate_whose_folder_holds_it() {
    let ws = Workspace {
        crates: vec![
            krate("outer", "crates/outer", &[]),
            krate("inner", "crates/outer/inner", &[]),
            krate("outer2", "crates/outer2", &[]),
        ],
    };
    let cases = [
        ("crates/outer/inner/src/lib.rs", "inner"),
        ("crates/outer/src/lib.rs", "outer"),
        ("crates/outer/innerish/a.rs", "outer"),
        ("crates/outer2/src/lib.rs", "outer2"),
    ];
    for (path, owner) in cases {
        assert_eq!(
            verdict(&ws, &config(""), &[file(path)], LayoutRule::Full),
            Verdict::Crates(set([owner])),
            "{path}"
        );
    }
}

/// `repo-metadata.json` is this repository's `cargo metadata --no-deps
/// --format-version 1`, cut to what the check reads, with the repository's
/// folder written `/path/to/repo` (no one's home folder goes into the
/// repository). A change to the crates' layout or their features
/// regenerates it, from the repository's root:
///
/// ```text
/// cargo metadata --no-deps --format-version 1 | jq --arg root "$PWD" '{workspace_root, packages: [.packages[] | {name, manifest_path, features, dependencies: [.dependencies[] | select(.path) | {name, rename, kind, features, uses_default_features, path}]}]} | walk(if type == "string" and startswith($root) then "/path/to/repo" + ltrimstr($root) else . end)' > tools/affected/tests/fixtures/repo-metadata.json
/// ```
#[test]
fn this_repository_s_config_names_every_crate_with_no_dependents() {
    let missing = crates_missing_an_edge(&repo(), &repo_config());
    assert!(
        missing.is_empty(),
        "crates nothing depends on, missing from affected.toml's extra edges: {missing:?}"
    );
}

#[test]
fn every_name_in_this_repository_s_config_is_a_crate() {
    let ws = repo();
    let config = repo_config();
    let crates: BTreeSet<&str> = ws.crates.iter().map(|k| k.name.as_str()).collect();
    let mut named: Vec<&str> = Vec::new();
    for (used, user) in &config.extra_edges {
        named.extend([used.as_str(), user.as_str()]);
    }
    for (_, readers) in &config.readers {
        named.extend(readers.iter().map(String::as_str));
    }
    named.extend(config.always.iter().map(|target| target.package.as_str()));
    // A path dependency outside the Cargo workspace would own no file.
    for krate in &ws.crates {
        named.extend(krate.deps.iter().map(String::as_str));
    }
    let unknown: BTreeSet<&str> = named
        .into_iter()
        .filter(|name| !crates.contains(name))
        .collect();
    assert!(
        unknown.is_empty(),
        "affected.toml or the metadata names no crate of the Cargo workspace: {unknown:?}"
    );
}

#[test]
fn this_repository_runs_every_always_test() {
    let target = |package: &str, test: &str, filters: &[&str]| TestTarget {
        package: package.to_owned(),
        test: Some(test.to_owned()),
        filters: filters.iter().map(|name| (*name).to_owned()).collect(),
    };
    assert_eq!(
        repo_config().always,
        vec![
            target("smithagents-core", "wire_schema", &[]),
            target("smithagents-test-support", "no_climbs", &[]),
            target("smithagents-server", "vocabulary", &[]),
            // Only its scanner: the rest of the file starts daemons.
            target(
                "smithagentsd",
                "daemon_process",
                &["every_cleared_environment_keeps_the_four_switches"]
            ),
            target(
                "smithagents-app",
                "notifier",
                &["no_notifier_is_the_default_and_the_platform_one_is_built_in_one_place"]
            ),
            target("smithagents-app", "vocabulary", &[]),
        ]
    );
}

#[test]
fn each_always_filter_names_a_test_in_its_file() {
    let root = repo_root_on_disk();
    let ws = repo();
    for target in repo_config().always {
        let Some(krate) = ws.crates.iter().find(|k| k.name == target.package) else {
            panic!("{} is not a crate", target.package);
        };
        let Some(test) = &target.test else {
            continue;
        };
        let file = root
            .join(&krate.dir)
            .join("tests")
            .join(format!("{test}.rs"));
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("{} --test {test}: {e}", target.package));
        for filter in &target.filters {
            assert!(
                text.contains(&format!("fn {filter}(")),
                "{} --test {test} has no test named {filter}",
                target.package
            );
        }
    }
}

#[test]
fn an_always_entry_reads_its_filters() {
    let config = config(
        r#"
[[always]]
package = "shop-app"
test = "scan"
filters = ["one_scanner", "another"]
"#,
    );
    assert_eq!(
        config.always,
        vec![TestTarget {
            package: "shop-app".to_owned(),
            test: Some("scan".to_owned()),
            filters: vec!["one_scanner".to_owned(), "another".to_owned()],
        }]
    );
}

/// The repository's root on disk: the first folder above this crate's that
/// holds `Cargo.lock` and a Cargo workspace manifest.
fn repo_root_on_disk() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.join("Cargo.lock").is_file()
                && std::fs::read_to_string(dir.join("Cargo.toml"))
                    .is_ok_and(|text| text.contains("[workspace]"))
        })
        .map(Path::to_path_buf)
        .unwrap_or_else(|| panic!("no Cargo workspace root above the affected crate"))
}

/// Every `.rs` file under `dir`, into `found`.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// `base` joined to `literal`, with `.` and `..` resolved; `None` when it
/// climbs above the repository's root.
fn resolved(base: &Path, literal: &str) -> Option<PathBuf> {
    let mut parts: Vec<&str> = base.iter().filter_map(|part| part.to_str()).collect();
    for part in literal.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.iter().collect())
}

/// The string literal right after each `needle` in `flat`.
fn literals_after<'a>(flat: &'a str, needle: &str) -> Vec<&'a str> {
    flat.match_indices(needle)
        .filter_map(|(at, _)| {
            let rest = &flat[at + needle.len()..];
            rest.split_once('"').map(|(literal, _)| literal)
        })
        .collect()
}

/// The paths a source file reads by a literal, from the repository's root:
/// `include_str!` and `include_bytes!` from the file's folder,
/// `env!("CARGO_MANIFEST_DIR")` joined to a literal from its crate's folder,
/// and `repo_root()` or `repository()` joined to a literal from the root.
fn literal_reads(text: &str, file_dir: &Path, crate_dir: &Path) -> Vec<PathBuf> {
    // White space taken out, so a call split over lines reads as one. The
    // needles are built in pieces so this file does not match itself.
    let flat: String = text.split_whitespace().collect();
    let quote = "\"";
    let manifest = concat!("env!(\"CARGO_MANIFEST", "_DIR\")");
    let mut reads = Vec::new();
    for macro_name in ["include_str", "include_bytes"] {
        for literal in literals_after(&flat, &format!("{macro_name}!({quote}")) {
            reads.extend(resolved(file_dir, literal));
        }
    }
    for needle in [
        format!("{manifest},{quote}"),
        format!("{manifest}).join({quote}"),
    ] {
        for literal in literals_after(&flat, &needle) {
            reads.extend(resolved(crate_dir, literal));
        }
    }
    for function in ["repo_root", "repository"] {
        for literal in literals_after(&flat, &format!("{function}().join({quote}")) {
            reads.extend(resolved(Path::new(""), literal));
        }
    }
    reads
}

/// Every file a crate's code includes or reads by a literal path outside
/// its own folder must select that crate when it changes: through Cargo's
/// dependencies, an extra edge or a reader. A read nothing selects is a
/// test that the affected check would skip.
#[test]
fn every_read_from_outside_a_crate_selects_the_crate_that_reads_it() {
    let root = repo_root_on_disk();
    let ws = repo();
    let config = repo_config();
    let mut checked = 0;
    let mut missed = BTreeSet::new();
    for krate in &ws.crates {
        let mut files = Vec::new();
        rust_files(&root.join(&krate.dir), &mut files);
        for file in files {
            let relative = file
                .strip_prefix(&root)
                .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            // A crate inside this one's folder reads for itself.
            let owner = ws
                .crates
                .iter()
                .filter(|k| relative.starts_with(&k.dir))
                .max_by_key(|k| k.dir.components().count());
            if owner.map(|k| &k.name) != Some(&krate.name) {
                continue;
            }
            let text = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("{}: {e}", relative.display()));
            let file_dir = relative.parent().unwrap_or(Path::new(""));
            for target in literal_reads(&text, file_dir, &krate.dir) {
                // Sample text in a test, not a read: nothing is there.
                if target.starts_with(&krate.dir) || !root.join(&target).exists() {
                    continue;
                }
                checked += 1;
                let change = Change {
                    path: target.clone(),
                    before: None,
                    after: None,
                };
                let selected = match verdict(&ws, &config, &[change], LayoutRule::Full) {
                    Verdict::Full(_) => true,
                    Verdict::Crates(crates) => crates.contains(&krate.name),
                    Verdict::Nothing => false,
                };
                if !selected {
                    missed.insert(format!("{} reads {}", krate.name, target.display()));
                }
            }
        }
    }
    assert!(
        checked > 10,
        "only {checked} reads from outside a crate were found"
    );
    assert!(
        missed.is_empty(),
        "a change to these files would not select the crate that reads them; \
         add a reader to affected.toml: {missed:#?}"
    );
}

#[test]
fn each_reader_in_this_repository_s_config_is_selected_by_a_file_it_reads() {
    // One file each reader's pattern matches.
    let samples = [
        ("design/tokens/**", "design/tokens/themes/dark.json"),
        ("design/generated/**", "design/generated/theme.css"),
        ("docs/*.md", "docs/workspaces.md"),
        ("docs/plugins.md", "docs/plugins.md"),
        (
            "crates/server/src/plugins/embedded/*.toml",
            "crates/server/src/plugins/embedded/agy.toml",
        ),
        (
            "crates/server/tests/bin/**",
            "crates/server/tests/bin/fake-claude",
        ),
        (
            "crates/server/tests/fixtures/**",
            "crates/server/tests/fixtures/ui_stream_golden.sse",
        ),
        (
            "crates/plugin-host/src/commands.rs",
            "crates/plugin-host/src/commands.rs",
        ),
        ("plugins/*/plugin.toml", "plugins/github/plugin.toml"),
        ("plugins/**/*.svg", "plugins/github/icons/issues.svg"),
    ];
    let config = repo_config();
    let patterns: BTreeSet<&str> = config.readers.iter().map(|(p, _)| p.as_str()).collect();
    let sampled: BTreeSet<&str> = samples.iter().map(|(pattern, _)| *pattern).collect();
    assert_eq!(patterns, sampled, "each reader has one sample file here");
    for (pattern, readers) in &config.readers {
        let Some((_, sample)) = samples.iter().find(|(p, _)| p == pattern) else {
            panic!("no sample for {pattern}");
        };
        let selected = repo_selects(sample);
        for reader in readers {
            assert!(
                selected.contains(reader),
                "{sample} does not select {reader}: {selected:?}"
            );
        }
    }
    // The reads Cargo cannot see, each named.
    assert!(repo_selects("docs/plugins.md").contains("smithagents-plugin-protocol"));
    assert!(
        repo_selects("crates/server/src/plugins/embedded/codex.toml")
            .contains("smithagents-plugin-protocol")
    );
    assert!(repo_selects("plugins/workbrokr/plugin.toml").contains("smithagents-plugins-tool"));
}

#[test]
fn this_repository_s_unknown_files_are_a_full_check_and_ignored_ones_select_nothing() {
    for path in ["clippy.toml", "scripts/x.sh", "Makefile"] {
        assert_eq!(
            repo_verdict(path),
            Verdict::Full(FullReason::UnknownFile(PathBuf::from(path))),
            "{path}"
        );
    }
    for path in [
        ".github/workflows/ci.yml",
        ".superpowers/notes.txt",
        ".changeset/a.md",
        "apps/web/index.ts",
        "platform/x/y.ts",
        "web/src/main.ts",
        "package.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        "biome.json",
        "tsconfig.base.json",
        "README.md",
        "docs/superpowers/plans/a-plan.md",
    ] {
        assert_eq!(repo_verdict(path), Verdict::Nothing, "{path}");
    }
}

#[test]
fn the_wasm_plugins_select_the_tool_that_packs_them() {
    for plugin in ["fixture-wasm", "fixture-wasm-fs", "github-wasm"] {
        let path = format!("plugins/{plugin}/src/lib.rs");
        assert!(
            repo_selects(&path).contains("smithagents-plugins-tool"),
            "{path}"
        );
    }
}

#[test]
fn a_manifest_selects_the_crates_it_turns_a_feature_on_for() {
    // `wasm-guest = ["smithagents-plugin-sdk/wasm-guest"]`: plugin-protocol's
    // manifest changes how plugin-sdk builds.
    assert!(repo_selects("crates/plugin-protocol/Cargo.toml").contains("smithagents-plugin-sdk"));
    assert!(!repo_selects("crates/plugin-protocol/src/lib.rs").contains("smithagents-plugin-sdk"));
    // `features = ["schema"]` on a dependency does too.
    assert!(repo_selects("tools/contractgen/Cargo.toml").contains("smithagents-core"));
}
