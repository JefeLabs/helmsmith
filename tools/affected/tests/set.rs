//! The affected check's set: which crates a change selects, and when it asks
//! for the full check instead. The fixture is a made-up Cargo workspace:
//! `shop-model`; `shop-service` on it; `shop-app` on `shop-service`;
//! `shop-cli`, which nothing depends on; and `shop-fake`, a binary that
//! `shop-app`'s tests run, joined to it by an extra edge. The later tests
//! read this repository's own config and a saved copy of its metadata.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use affected::{
    crates_missing_an_edge, every_crate, plan_commands, read_config, verdict,
    workspace_from_metadata, Change, Config, CrateInfo, FullReason, LayoutRule, Step, TestTarget,
    Verdict, Workspace,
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

/// The tests of this file that read the repository, not only the config.
const REPOSITORY_SCANS: [&str; 3] = [
    "each_always_filter_names_a_test_in_its_file",
    "each_reader_in_this_repository_s_config_is_selected_by_a_file_it_reads",
    "every_read_from_outside_a_crate_selects_the_crate_that_reads_it",
];

#[test]
fn a_change_in_another_crate_runs_the_read_guard() {
    // Nothing the theme builds into selects this crate: the guard runs
    // because it is always run.
    let verdict = repo_verdict("crates/clients/desktop/theme/src/lib.rs");
    let Verdict::Crates(selected) = &verdict else {
        panic!("crates/clients/desktop/theme/src/lib.rs selects no crates: {verdict:?}");
    };
    assert!(!selected.contains("affected"), "{selected:?}");
    let guard = TestTarget {
        package: "affected".to_owned(),
        test: Some("set".to_owned()),
        filters: REPOSITORY_SCANS.map(String::from).to_vec(),
    };
    assert!(planned_always(&verdict).contains(&guard));
}

/// The always-run targets the plan after `verdict` runs from its build.
fn planned_always(verdict: &Verdict) -> Vec<TestTarget> {
    plan_commands(verdict, &repo_config())
        .into_iter()
        .find_map(|step| match step {
            Step::Tests(selection) => Some(selection.always),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the plan after {verdict:?} runs no tests"))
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
            // Only the check's tests that read the repository.
            target("affected", "set", &REPOSITORY_SCANS),
            target("helmsmith-kernel", "home_entries", &[]),
            target("helmsmith-protocol", "wire_schema", &[]),
            target("helmsmith-test-support", "no_climbs", &[]),
            // Only its colour scan, which walks the whole repository.
            target("themegen", "repo", &["repo_has_no_literal_colors"]),
            // Only its scanner: the rest of the file starts daemons.
            target(
                "helmsmith-runtime",
                "daemon_process",
                &["every_cleared_environment_keeps_the_four_switches"]
            ),
            target("helmsmith-runtime", "vocabulary", &[]),
            target("helmsmith-runtime", "no_old_name", &[]),
            target(
                "helmsmith-desktop",
                "notifier",
                &["no_notifier_is_the_default_and_the_platform_one_is_built_in_one_place"]
            ),
            target("helmsmith-desktop-app", "vocabulary", &[]),
            target(
                "helmsmith-desktop-app",
                "smoke",
                &["the_client_layer_reaches_no_desktop_only_crate"]
            ),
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
                is_a_test(&text, filter),
                "{} --test {test} has no test named {filter}",
                target.package
            );
        }
    }
}

/// Each test executable the config makes run alone is an integration test
/// of its package: a wrong name would fail every run, so it is caught here
/// without a build. The SSH runtime's remote scripts are among them: their
/// copied-daemon timeout test fails beside other test executables.
#[test]
fn each_solo_entry_names_a_test_file_of_its_package() {
    let root = repo_root_on_disk();
    let ws = repo();
    let solo = repo_config().solo;
    assert!(
        solo.iter().any(
            |entry| entry.package == "helmsmith-runtime-ssh" && entry.test == "remote_scripts"
        ),
        "{solo:?}"
    );
    for entry in solo {
        let Some(krate) = ws.crates.iter().find(|k| k.name == entry.package) else {
            panic!("{} is not a crate", entry.package);
        };
        let file = root
            .join(&krate.dir)
            .join("tests")
            .join(format!("{}.rs", entry.test));
        assert!(
            file.is_file(),
            "{} --test {}: no {}",
            entry.package,
            entry.test,
            file.display()
        );
    }
}

/// Whether `text` has `fn <name>(` with `#[test]` or `#[tokio::test…]` on
/// the line right above it: not a helper, nor a test another attribute
/// (such as a `cfg`) stands between. An `#[ignore]` anywhere in the
/// attributes and comments above it makes it no test: it would not run.
fn is_a_test(text: &str, name: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.iter().enumerate().skip(1).any(|(at, line)| {
        let declares = line
            .strip_prefix("async ")
            .unwrap_or(line)
            .starts_with(&format!("fn {name}("));
        let above = lines[at - 1];
        let ignored = lines[..at]
            .iter()
            .rev()
            .take_while(|l| l.starts_with("#[") || l.starts_with("//"))
            .any(|l| l.starts_with("#[ignore"));
        declares && !ignored && (above == "#[test]" || above.starts_with("#[tokio::test"))
    })
}

#[test]
fn an_always_filter_must_name_a_test_not_a_helper() {
    let text = "#[test]\nfn scans() {}\n\nfn helper() {}\n\n#[test]\n#[cfg(unix)]\nfn gated() {}\n\n#[tokio::test(flavor = \"multi_thread\")]\nasync fn waits() {}\n";
    assert!(is_a_test(text, "scans"));
    assert!(is_a_test(text, "waits"));
    assert!(!is_a_test(text, "helper"));
    assert!(!is_a_test(text, "gated"));
    assert!(!is_a_test(text, "scan"));
}

#[test]
fn an_always_filter_may_not_name_an_ignored_test() {
    // It would run no test and pass.
    let text = "#[ignore]\n#[test]\nfn skipped() {}\n\n#[ignore = \"slow\"]\n// The slow one.\n#[tokio::test]\nasync fn slow() {}\n\n#[test]\nfn runs() {}\n";
    assert!(!is_a_test(text, "skipped"));
    assert!(!is_a_test(text, "slow"));
    assert!(is_a_test(text, "runs"));
}

#[test]
fn a_change_to_an_ignored_file_still_runs_the_colour_scan() {
    // The scan reads `web/**`, which the config ignores: `always` runs it
    // whatever changed, even when nothing is selected.
    let verdict = repo_verdict("web/src/main.ts");
    assert_eq!(verdict, Verdict::Nothing);
    let scan = TestTarget {
        package: "themegen".to_owned(),
        test: Some("repo".to_owned()),
        filters: vec!["repo_has_no_literal_colors".to_owned()],
    };
    assert!(planned_always(&verdict).contains(&scan));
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

fn is_ident(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || *c == '_')
}

/// Where the raw string starting at `chars[at]` (an `r` or `br`) ends, with
/// its text; `None` when `at` starts no raw string.
fn raw_string(chars: &[char], at: usize) -> Option<(usize, String)> {
    let r = if chars[at] == 'b' { at + 1 } else { at };
    if chars.get(r) != Some(&'r') || (at > 0 && is_ident(chars.get(at - 1))) {
        return None;
    }
    let hashes = chars[r + 1..].iter().take_while(|c| **c == '#').count();
    let open = r + 1 + hashes;
    if chars.get(open) != Some(&'"') {
        return None;
    }
    let close: Vec<char> = std::iter::once('"')
        .chain(std::iter::repeat_n('#', hashes))
        .collect();
    let end = (open + 1..=chars.len().saturating_sub(close.len()))
        .find(|at| chars[*at..].starts_with(&close))
        .unwrap_or(chars.len());
    Some((end + close.len(), chars[open + 1..end].iter().collect()))
}

/// Every string literal of Rust source `text`, comments skipped: plain, byte
/// and raw strings, escapes left as written.
fn string_literals(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let next_at = |from: usize, needle: &[char]| {
        (from..chars.len())
            .find(|at| chars[*at..].starts_with(needle))
            .unwrap_or(chars.len())
    };
    let mut literals = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let next = chars.get(at + 1);
        match chars[at] {
            '/' if next == Some(&'/') => at = next_at(at, &['\n']),
            '/' if next == Some(&'*') => at = next_at(at + 2, &['*', '/']) + 2,
            // A character literal, or a lifetime.
            '\'' if next == Some(&'\\') => at = next_at(at + 2, &['\'']) + 1,
            '\'' if chars.get(at + 2) == Some(&'\'') => at += 3,
            'r' | 'b' if raw_string(&chars, at).is_some() => {
                let (end, literal) = raw_string(&chars, at).unwrap_or_default();
                literals.push(literal);
                at = end;
            }
            '"' => {
                let mut literal = String::new();
                at += 1;
                while at < chars.len() && chars[at] != '"' {
                    if chars[at] == '\\' {
                        literal.push('\\');
                        at += 1;
                    }
                    literal.extend(chars.get(at));
                    at += 1;
                }
                literals.push(literal);
                at += 1;
            }
            _ => at += 1,
        }
    }
    literals
}

/// The git-ignored folders a build fills, from the repository's root. Each
/// counts as there whether a build has made it or not, and nothing in one
/// ever does: a clean checkout and a built one find the same reads.
const BUILT_FOLDERS: [&str; 1] = ["web/dist"];

/// Whether `target`, from the repository's root, is there to be read: a
/// [`BUILT_FOLDERS`] folder always, a path inside one never, any other path
/// when something is on disk at it.
fn is_there(root: &Path, target: &Path) -> bool {
    match BUILT_FOLDERS
        .iter()
        .map(Path::new)
        .find(|built| target.starts_with(built))
    {
        Some(built) => target == built,
        None => root.join(target).exists(),
    }
}

/// The paths outside `crate_dir` that the string literals of a source file
/// name, from the repository's root: each literal joined to the root, to
/// the crate's folder and to the file's folder, kept where it is there
/// ([`is_there`]). A folder is checked as itself, so the reader that covers
/// it must match the folder (`<folder>/**`).
fn literal_reads(
    text: &str,
    root: &Path,
    file_dir: &Path,
    crate_dir: &Path,
) -> Vec<(String, PathBuf)> {
    let mut reads = Vec::new();
    for literal in string_literals(text) {
        if literal.is_empty() || literal.starts_with('/') || literal.contains('\n') {
            continue;
        }
        for base in [Path::new(""), crate_dir, file_dir] {
            let Some(target) = resolved(base, &literal) else {
                continue;
            };
            let first = target.components().next();
            let skipped = first.is_none_or(|first| {
                ["target", ".git", "node_modules"]
                    .contains(&first.as_os_str().to_str().unwrap_or(""))
            });
            if skipped || target.starts_with(crate_dir) || !is_there(root, &target) {
                continue;
            }
            reads.push((literal.clone(), target));
        }
    }
    reads.sort();
    reads.dedup();
    reads
}

/// A built folder is a read whether a build has filled it or not, and what a
/// build puts in it never is: a clean checkout and a built one read the same.
#[test]
fn a_built_folder_reads_the_same_whether_or_not_it_was_built() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let root = tmp.path();
    let crate_dir = Path::new("crates/app");
    std::fs::create_dir_all(root.join(crate_dir).join("src"))
        .unwrap_or_else(|e| panic!("a crate folder: {e}"));
    std::fs::create_dir_all(root.join("web")).unwrap_or_else(|e| panic!("a folder: {e}"));
    let text = r#"const DIST: &str = "web/dist"; const PAGE: &str = "web/dist/document.html";"#;
    let reads = || literal_reads(text, root, &crate_dir.join("src"), crate_dir);
    let named = vec![("web/dist".to_string(), PathBuf::from("web/dist"))];

    assert_eq!(reads(), named, "a clean checkout, no web/dist");
    std::fs::create_dir_all(root.join("web/dist")).unwrap_or_else(|e| panic!("a folder: {e}"));
    std::fs::write(root.join("web/dist/document.html"), "<html></html>")
        .unwrap_or_else(|e| panic!("a page: {e}"));
    assert_eq!(reads(), named, "after a build of the pages");
}

/// String literals that name a path outside their crate but are not reads,
/// as `(file, literal, why)`: only that file's literal is let off, so the
/// same text in another file is checked. Each is reviewed.
const NOT_READS: [(&str, &str, &str); 17] = [
    (
        "crates/clients/desktop/app/src/main.rs",
        "web",
        "the built pages a person's debug run serves, from where it is run; no test runs it",
    ),
    (
        "crates/clients/desktop/app/src/pages.rs",
        "web",
        "a bundle's folder of built pages, and a test's scratch copy of it",
    ),
    (
        "crates/clients/desktop/app/src/pages.rs",
        "web/dist",
        "a test's scratch folder, named as the repository's built pages",
    ),
    (
        "crates/clients/desktop/web-host/examples/bare/live.rs",
        "web",
        "the built page a person's run of the throughput test serves; no test runs it",
    ),
    (
        "crates/clients/desktop/web-host/examples/bare/window.rs",
        "web",
        "the built pages a person's run of the window serves; no test runs it",
    ),
    (
        "crates/clients/desktop/app/tests/agent_tools.rs",
        "README.md",
        "a file name in an agent-tools test's sample folder",
    ),
    (
        "crates/protocol/src/feedback.rs",
        "platform",
        "a JSON key of a feedback report",
    ),
    (
        "crates/features/feedback/service/src/repo.rs",
        "README.md",
        "a file of the feedback tests' scratch repositories",
    ),
    (
        "crates/daemons/runtime/tests/feedback_repo.rs",
        "README.md",
        "a file of the feedback tests' scratch repositories",
    ),
    (
        "crates/daemons/runtime/tests/common/feedback.rs",
        "platform",
        "a JSON key of a feedback report",
    ),
    (
        "crates/daemons/runtime/tests/feedback_api.rs",
        "platform",
        "a JSON key of a feedback report",
    ),
    (
        "crates/daemons/runtime/tests/copy_settings.rs",
        "web",
        "a repository's name in a copy test's scratch folder",
    ),
    (
        "crates/daemons/runtime/tests/daemon_process.rs",
        "tools/affected/tests/run_end_to_end.rs",
        "named by the cleared-environment scan, which every check runs (always)",
    ),
    (
        "crates/contracts/plugin-protocol/src/manifest.rs",
        "apps",
        "a plugin id near a reserved one, in a manifest test",
    ),
    (
        "tools/contractgen/src/lib.rs",
        "crates/daemons/runtime",
        "a package folder in the new-member test's scratch workspace",
    ),
    (
        "tools/themegen/src/lint.rs",
        "apps",
        "a folder the colour scan skips",
    ),
    (
        "tools/themegen/src/lint.rs",
        "platform",
        "a folder the colour scan skips",
    ),
];

/// Every path outside its own folder that a crate's code names in a string
/// literal (an `include_str!`, a join, a constant) must select that crate
/// when it changes: through Cargo's dependencies, an extra edge or a reader.
/// A read nothing selects is a test that the affected check would skip.
/// The file of a test executable every check runs whole (an `always` entry
/// with no filters) may name any path: no change can skip it. An entry with
/// filters runs only some of its file's tests, so its file is checked.
#[test]
fn every_read_from_outside_a_crate_selects_the_crate_that_reads_it() {
    let root = repo_root_on_disk();
    let ws = repo();
    let config = repo_config();
    let mut checked = 0;
    let mut missed = BTreeSet::new();
    let mut allowed_used = BTreeSet::new();
    let always_whole: Vec<PathBuf> = config
        .always
        .iter()
        .filter(|target| target.filters.is_empty())
        .filter_map(|target| {
            let krate = ws.crates.iter().find(|k| k.name == target.package)?;
            let test = target.test.as_ref()?;
            Some(krate.dir.join("tests").join(format!("{test}.rs")))
        })
        .collect();
    assert!(
        always_whole
            .iter()
            .any(|file| file.ends_with("runtime/tests/no_old_name.rs")),
        "the old-name guard runs whole on every check: {always_whole:?}"
    );
    // The check's own tests name paths as samples of a change, not reads.
    for krate in ws.crates.iter().filter(|k| k.name != "affected") {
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
            if owner.map(|k| &k.name) != Some(&krate.name)
                || always_whole.iter().any(|whole| whole == relative)
            {
                continue;
            }
            let text = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("{}: {e}", relative.display()));
            let file_dir = relative.parent().unwrap_or(Path::new(""));
            for (literal, target) in literal_reads(&text, &root, file_dir, &krate.dir) {
                if let Some(allowed) = NOT_READS
                    .iter()
                    .find(|(file, text, _)| Path::new(file) == relative && *text == literal)
                {
                    allowed_used.insert((allowed.0, allowed.1));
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
                    missed.insert(format!(
                        "{} reads {} ({literal:?} in {})",
                        krate.name,
                        target.display(),
                        relative.display()
                    ));
                }
            }
        }
    }
    assert!(
        checked > 10,
        "only {checked} reads from outside a crate were found"
    );
    let stale: Vec<(&str, &str)> = NOT_READS
        .iter()
        .map(|(file, literal, _)| (*file, *literal))
        .filter(|entry| !allowed_used.contains(entry))
        .collect();
    assert!(
        stale.is_empty(),
        "NOT_READS entries no source holds: {stale:?}"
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
        ("design/tokens/**", "design/tokens/themes/smith-dark.json"),
        ("design/generated/**", "design/generated/theme.css"),
        ("docs/*.md", "docs/workspaces.md"),
        ("docs/plugins.md", "docs/plugins.md"),
        (
            "crates/features/plugins/service/src/embedded/*.toml",
            "crates/features/plugins/service/src/embedded/agy.toml",
        ),
        (
            "crates/daemons/runtime/tests/bin/**",
            "crates/daemons/runtime/tests/bin/fake-claude",
        ),
        (
            "crates/daemons/runtime/tests/fixtures/**",
            "crates/daemons/runtime/tests/fixtures/ui_stream_golden.sse",
        ),
        (
            "crates/providers/context/host/src/commands.rs",
            "crates/providers/context/host/src/commands.rs",
        ),
        (
            "platform/harness/flow-spec/schema/**",
            "platform/harness/flow-spec/schema/flow-spec.schema.json",
        ),
        ("plugins/*/plugin.toml", "plugins/github/plugin.toml"),
        ("plugins/**/*.svg", "plugins/github/icons/issues.svg"),
        ("web/src/generated/chat.ts", "web/src/generated/chat.ts"),
        ("web/src/document/csp.ts", "web/src/document/csp.ts"),
        (
            "web/src/document/fixtures/**",
            "web/src/document/fixtures/contents.json",
        ),
        (
            "web/src/flow/fixtures/**",
            "web/src/flow/fixtures/messages.json",
        ),
        ("web/src/generated/wire.ts", "web/src/generated/wire.ts"),
        (
            "crates/daemons/runtime/src/api/**",
            "crates/daemons/runtime/src/api/mod.rs",
        ),
        (
            "crates/features/plugins/service/src/routes/**",
            "crates/features/plugins/service/src/routes/actions.rs",
        ),
        (
            "crates/features/agents/service/src/routes/**",
            "crates/features/agents/service/src/routes/agents.rs",
        ),
        (
            "crates/features/isolation/service/src/routes/**",
            "crates/features/isolation/service/src/routes/container_image.rs",
        ),
        (
            "crates/features/live/service/src/routes/**",
            "crates/features/live/service/src/routes/live.rs",
        ),
        (
            "crates/features/monitors/service/src/routes/**",
            "crates/features/monitors/service/src/routes/monitors.rs",
        ),
        (
            "crates/features/repositories/service/src/routes/**",
            "crates/features/repositories/service/src/routes/hosts.rs",
        ),
        (
            "crates/features/intents/service/src/routes/**",
            "crates/features/intents/service/src/routes/intents.rs",
        ),
        (
            "crates/features/operations/service/src/routes/**",
            "crates/features/operations/service/src/routes/operations.rs",
        ),
        (
            "crates/features/feedback/service/src/routes/**",
            "crates/features/feedback/service/src/routes/feedback.rs",
        ),
        (
            "crates/features/flows/service/src/routes/**",
            "crates/features/flows/service/src/routes/flows.rs",
        ),
        (
            "crates/features/skill-packs/service/src/routes.rs",
            "crates/features/skill-packs/service/src/routes.rs",
        ),
        (
            "crates/features/artifacts/service/src/routes.rs",
            "crates/features/artifacts/service/src/routes.rs",
        ),
        (
            "crates/features/routines/service/src/routes.rs",
            "crates/features/routines/service/src/routes.rs",
        ),
        ("crates/client/src/api/**", "crates/client/src/api/mod.rs"),
        ("crates/**/*.rs", "crates/daemons/runtime/src/lib.rs"),
        ("crates/**/Cargo.toml", "crates/daemons/runtime/Cargo.toml"),
        ("plugins/**/*.rs", "plugins/github/src/lib.rs"),
        ("plugins/**/Cargo.toml", "plugins/github/Cargo.toml"),
        ("tools/**/*.rs", "tools/plugins/src/lib.rs"),
        ("tools/**/Cargo.toml", "tools/plugins/Cargo.toml"),
    ];
    // No plugin ships an icon yet; the pattern waits for the first.
    let not_yet = ["plugins/github/icons/issues.svg"];
    let root = repo_root_on_disk();
    for (pattern, sample) in &samples {
        assert_eq!(
            root.join(sample).is_file(),
            !not_yet.contains(sample),
            "the sample for {pattern}, {sample}, must exist (or, if it now does, leave not_yet)"
        );
    }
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
    assert!(repo_selects("docs/plugins.md").contains("helmsmith-plugin-protocol"));
    assert!(
        repo_selects("crates/features/plugins/service/src/embedded/codex.toml")
            .contains("helmsmith-plugin-protocol")
    );
    assert!(repo_selects("plugins/workbrokr/plugin.toml").contains("helmsmith-plugins-tool"));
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
            repo_selects(&path).contains("helmsmith-plugins-tool"),
            "{path}"
        );
    }
}

#[test]
fn a_manifest_selects_the_crates_it_turns_a_feature_on_for() {
    // `wasm-guest = ["helmsmith-plugin-sdk/wasm-guest"]`: plugin-protocol's
    // manifest changes how plugin-sdk builds.
    assert!(repo_selects("crates/contracts/plugin-protocol/Cargo.toml")
        .contains("helmsmith-plugin-sdk"));
    assert!(!repo_selects("crates/contracts/plugin-protocol/src/lib.rs")
        .contains("helmsmith-plugin-sdk"));
    // `features = ["schema"]` on a dependency does too.
    assert!(repo_selects("tools/contractgen/Cargo.toml").contains("helmsmith-protocol"));
}

#[test]
fn the_design_tokens_select_the_theme_generator() {
    // The full check runs `themegen check`; an affected run does not, so a
    // token change must select themegen, whose own test checks that the
    // generated files are current. It is selected through helmsmith-theme
    // today; the reader names it too, so it stays selected if that
    // dependency goes.
    let config = repo_config();
    let readers = config
        .readers
        .iter()
        .find(|(pattern, _)| pattern == "design/tokens/**")
        .map(|(_, readers)| readers.clone())
        .unwrap_or_default();
    assert!(
        readers.iter().any(|reader| reader == "themegen"),
        "{readers:?}"
    );
    let selected = repo_selects("design/tokens/themes/smith-dark.json");
    for reader in ["themegen", "helmsmith-protocol", "helmsmith-theme"] {
        assert!(selected.contains(reader), "{reader}: {selected:?}");
    }
}

#[test]
fn a_run_of_every_crate_selects_every_package_in_the_metadata() {
    let ws = repo();
    let all: BTreeSet<String> = ws.crates.iter().map(|krate| krate.name.clone()).collect();
    assert!(all.len() > 20, "{all:?}");
    assert_eq!(every_crate(&ws), Verdict::Crates(all));
    assert_eq!(
        every_crate(&shop()),
        Verdict::Crates(set([
            "shop-app",
            "shop-cli",
            "shop-fake",
            "shop-model",
            "shop-service"
        ]))
    );
    assert_eq!(
        every_crate(&Workspace { crates: Vec::new() }),
        Verdict::Nothing
    );
}
