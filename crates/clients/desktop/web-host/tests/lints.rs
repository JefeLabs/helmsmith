//! The crates with a lints table of their own, each named with its reason: this one, which
//! copies the Cargo workspace's lints but for `unsafe_code`, which it denies instead of
//! forbidding, and allows in one function; and the chat adapters, which add one. Each still
//! carries every lint of the workspace. Every other crate inherits them.

use std::fs;
use std::path::{Path, PathBuf};

use helmsmith_test_support::repo_root;
use toml::{Table, Value};

/// This crate's folder, from the repository's.
const OWN: &str = "crates/clients/desktop/web-host";

/// The crates allowed a lints table of their own, by their folders, and why.
const OWN_TABLES: [(&str, &str); 2] = [
    (
        OWN,
        "it allows `unsafe_code` in the one function that embeds a web view",
    ),
    (
        "crates/contracts/chat-adapters",
        "it denies `wildcard_enum_match_arm`, so a new kind of chat event is never matched by `_`",
    ),
];

/// What the source is searched for, in two pieces each so this file holds
/// neither.
const ALLOWS: &str = concat!("allow(", "unsafe_code)");
const BLOCK: &str = concat!("unsafe", " {");

fn read_toml(path: &str) -> Table {
    let text = fs::read_to_string(repo_root().join(path))
        .unwrap_or_else(|e| panic!("{path} cannot be read: {e}"));
    text.parse()
        .unwrap_or_else(|e| panic!("{path} is not TOML: {e}"))
}

/// The Cargo workspace's crates, as the root manifest lists them.
fn members(root: &Table) -> Vec<String> {
    root["workspace"]["members"]
        .as_array()
        .unwrap_or_else(|| panic!("the members are a list"))
        .iter()
        .filter_map(|member| member.as_str().map(str::to_owned))
        .collect()
}

fn without(table: &Value, key: &str) -> Table {
    let mut table = table
        .as_table()
        .unwrap_or_else(|| panic!("the lints are a table"))
        .clone();
    table.remove(key);
    table
}

/// Every `.rs` file under `dir`, at any depth.
fn rust_files_in(dir: &Path, into: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => panic!("a folder of the crate cannot be read: {e}"),
    };
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("a folder of the crate cannot be read: {e}"))
            .path();
        if path.is_dir() {
            rust_files_in(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

/// Each `.rs` file below `folders` of this crate: its path from the crate's
/// folder, and its text.
fn rust_files(folders: &[&str]) -> Vec<(String, String)> {
    let own = repo_root().join(OWN);
    let mut paths = Vec::new();
    for folder in folders {
        rust_files_in(&own.join(folder), &mut paths);
    }
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let name = path.strip_prefix(&own).unwrap_or(&path);
            let name = name.to_string_lossy().into_owned();
            let text =
                fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name} cannot be read: {e}"));
            (name, text)
        })
        .collect()
}

/// Where each block that turns the checks off starts: the file and the
/// line's index.
fn unsafe_blocks(files: &[(String, String)]) -> Vec<(&str, usize)> {
    files
        .iter()
        .flat_map(|(name, text)| {
            text.lines()
                .enumerate()
                .filter(|(_, line)| line.contains(BLOCK))
                .map(move |(index, _)| (name.as_str(), index))
        })
        .collect()
}

/// The first line of the comment that ends right above line `index`.
fn comment_above(text: &str, index: usize) -> &str {
    let lines: Vec<&str> = text.lines().take(index).map(str::trim_start).collect();
    let comment = lines
        .iter()
        .rev()
        .take_while(|line| line.starts_with("//"))
        .last();
    comment.copied().unwrap_or("")
}

#[test]
fn the_crate_copies_the_workspace_lints_but_unsafe_code() {
    let root = read_toml("Cargo.toml");
    let own = read_toml(&format!("{OWN}/Cargo.toml"));
    let (workspace, lints) = (&root["workspace"]["lints"], &own["lints"]);
    assert!(
        lints.get("workspace").is_none(),
        "web-host must not inherit"
    );
    assert_eq!(lints["clippy"], workspace["clippy"]);
    assert_eq!(lints["rust"]["unsafe_code"].as_str(), Some("deny"));
    assert_eq!(
        without(&lints["rust"], "unsafe_code"),
        without(&workspace["rust"], "unsafe_code")
    );
}

#[test]
fn only_the_crates_named_leave_the_workspace_lints() {
    let members = members(&read_toml("Cargo.toml"));
    for (named, why) in OWN_TABLES {
        assert!(!why.is_empty());
        assert!(
            members.iter().any(|member| member == named),
            "{named} is a member"
        );
    }
    let named = |member: &String| OWN_TABLES.iter().any(|(own, _)| own == member);
    for member in members.iter().filter(|member| !named(member)) {
        let own = read_toml(&format!("{member}/Cargo.toml"));
        let inherits = own.get("lints").and_then(|lints| lints.get("workspace"));
        assert_eq!(inherits.and_then(Value::as_bool), Some(true), "{member}");
    }
}

#[test]
fn each_crate_with_its_own_table_carries_every_workspace_lint() {
    let root = read_toml("Cargo.toml");
    let workspace = root["workspace"]["lints"]
        .as_table()
        .unwrap_or_else(|| panic!("the workspace's lints are a table"));
    for (member, _) in OWN_TABLES {
        let manifest = read_toml(&format!("{member}/Cargo.toml"));
        let lints = &manifest["lints"];
        assert!(
            lints.get("workspace").is_none(),
            "{member} must not inherit"
        );
        for (group, entries) in workspace {
            let entries = entries
                .as_table()
                .unwrap_or_else(|| panic!("the workspace's {group} lints are a table"));
            for (lint, level) in entries {
                let own = lints.get(group).and_then(|own| own.get(lint));
                // Only this crate's `unsafe_code` differs, as the test above checks.
                if member == OWN && lint == "unsafe_code" {
                    assert!(own.is_some(), "{member} names {group}.{lint}");
                    continue;
                }
                assert_eq!(own, Some(level), "{member}: {group}.{lint}");
            }
        }
    }
}

#[test]
fn one_function_allows_unsafe_code() {
    let files = rust_files(&["src", "examples", "tests"]);
    let allows: Vec<&str> = files
        .iter()
        .flat_map(|(name, text)| text.matches(ALLOWS).map(move |_| name.as_str()))
        .collect();
    assert_eq!(allows, ["src/embed.rs"]);
    let blocks = unsafe_blocks(&files);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    let (name, index) = blocks[0];
    assert_eq!(name, "src/embed.rs");
    let text = files
        .iter()
        .find_map(|(file, text)| (file == name).then_some(text.as_str()));
    let comment = comment_above(text.unwrap_or(""), index);
    assert!(comment.starts_with("// SAFETY:"), "{comment}");
}
