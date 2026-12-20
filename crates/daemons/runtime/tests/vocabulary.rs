//! A daemon knows nothing of a Workspace: no line of the daemon's or the core's
//! source names one (the design's D49). "Cargo workspace" is Cargo's.

use std::path::{Path, PathBuf};

/// The daemon's side, by pattern from the repository's folder: `*` stands for
/// any one folder's name and `**` for any number of folders, so a crate added
/// under one of them is read without a change here.
const PATTERNS: [&str; 6] = [
    "crates/kernel/src",
    "crates/protocol/src",
    "crates/contracts/*/src",
    "crates/features/*/service/src",
    "crates/providers/**/src",
    "crates/daemons/runtime/src",
];

/// Every file under `dir`, at any depth, in a stable order.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The folders directly in `dir`, in a stable order.
fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("a folder in {} cannot be read: {e}", dir.display()))
                .path()
        })
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders
}

/// The folders under `dir` that `segments` name, into `out`. A folder that
/// `**` reaches and the rest matches is not searched further down.
fn matching(dir: &Path, segments: &[&str], out: &mut Vec<PathBuf>) {
    match segments.split_first() {
        None => {
            if dir.is_dir() {
                out.push(dir.to_path_buf());
            }
        }
        Some((&"**", rest)) => {
            let before = out.len();
            matching(dir, rest, out);
            if out.len() == before && dir.is_dir() {
                for folder in folders_in(dir) {
                    matching(&folder, segments, out);
                }
            }
        }
        Some((&"*", rest)) => {
            if dir.is_dir() {
                for folder in folders_in(dir) {
                    matching(&folder, rest, out);
                }
            }
        }
        Some((name, rest)) => matching(&dir.join(name), rest, out),
    }
}

/// The folders `pattern` names under `root`.
fn folders(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let segments: Vec<&str> = pattern.split('/').collect();
    let mut out = Vec::new();
    matching(root, &segments, &mut out);
    out
}

#[test]
fn every_feature_service_is_read() {
    let root = helmsmith_test_support::repo_root();
    let features = root.join("crates/features");
    let mut services: Vec<PathBuf> = std::fs::read_dir(&features)
        .unwrap_or_else(|e| panic!("the features' folder cannot be read: {e}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("a feature's folder cannot be read: {e}"))
                .path()
        })
        .filter(|feature| feature.join("service/Cargo.toml").is_file())
        .map(|feature| feature.join("service/src"))
        .collect();
    services.sort();
    assert!(!services.is_empty(), "no feature service was found");
    assert_eq!(folders(root, "crates/features/*/service/src"), services);
}

#[test]
fn a_pattern_finds_folders_at_any_depth_and_none_that_are_not_there() {
    let tmp = tempfile::tempdir().unwrap();
    for folder in [
        "p/a/x/src",
        "p/b/src",
        "p/b/src/inner/src",
        "p/c/y/z/src",
        "q/r",
    ] {
        std::fs::create_dir_all(tmp.path().join(folder)).unwrap();
    }
    let found = |pattern: &str| -> Vec<String> {
        folders(tmp.path(), pattern)
            .iter()
            .map(|folder| {
                folder
                    .strip_prefix(tmp.path())
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect()
    };
    assert_eq!(found("p/**/src"), ["p/a/x/src", "p/b/src", "p/c/y/z/src"]);
    assert_eq!(found("p/*/src"), ["p/b/src"]);
    assert_eq!(found("q/r"), ["q/r"]);
    assert!(found("q/*/src").is_empty());
    assert!(found("nowhere/src").is_empty());
}

/// How many files the test must read, at least: the six patterns found 310
/// when it was set.
const FLOOR: usize = 200;

/// Every file under the folders each of `patterns` names from `root`. Each
/// pattern must find one, and together they must find more than `floor`: a
/// folder that moved, or a pattern that found too little, fails here
/// instead of leaving the test with less to read.
fn files_of(root: &Path, patterns: &[&str], floor: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for pattern in patterns {
        let mut under = Vec::new();
        for folder in folders(root, pattern) {
            files_under(&folder, &mut under);
        }
        assert!(!under.is_empty(), "no file was found under {pattern}");
        files.extend(under);
    }
    assert!(
        files.len() > floor,
        "the vocabulary test read {} files, not more than {floor}",
        files.len()
    );
    files
}

#[test]
#[should_panic(expected = "no file was found under p/*/src")]
fn a_pattern_that_finds_no_file_fails_the_test() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("p/a/src")).unwrap();
    files_of(tmp.path(), &["p/*/src"], 0);
}

#[test]
#[should_panic(expected = "the vocabulary test read 1 files, not more than 200")]
fn fewer_files_than_the_floor_fail_the_test() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("p/a/src")).unwrap();
    std::fs::write(tmp.path().join("p/a/src/lib.rs"), "").unwrap();
    files_of(tmp.path(), &["p/*/src"], FLOOR);
}

#[test]
fn the_daemon_and_the_core_never_name_a_workspace() {
    let root = helmsmith_test_support::repo_root();
    let files = files_of(root, &PATTERNS, FLOOR);

    let mut found = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("{} is not UTF-8 text: {e}", file.display()));
        let shown = file
            .strip_prefix(root)
            .unwrap_or(file)
            .display()
            .to_string();
        for (index, line) in text.lines().enumerate() {
            let lower = line.to_lowercase().replace("cargo workspace", "");
            if lower.contains("workspace") {
                found.push(format!("{shown}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "these lines name a Workspace:\n{}",
        found.join("\n")
    );
}
