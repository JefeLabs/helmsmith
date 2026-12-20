//! A daemon knows nothing of a Workspace: no line of the daemon's or the core's
//! source names one (the design's D49). "Cargo workspace" is Cargo's.

use std::path::{Path, PathBuf};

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

#[test]
fn the_daemon_and_the_core_never_name_a_workspace() {
    let root = helmsmith_test_support::repo_root();
    let mut files = Vec::new();
    files_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    files_under(&root.join("crates/protocol/src"), &mut files);
    files_under(&root.join("crates/contracts/providers/src"), &mut files);
    files_under(&root.join("crates/kernel/src"), &mut files);
    files_under(
        &root.join("crates/features/isolation/service/src"),
        &mut files,
    );
    files_under(&root.join("crates/features/limits/service/src"), &mut files);
    files_under(
        &root.join("crates/features/plugins/service/src"),
        &mut files,
    );
    files_under(
        &root.join("crates/features/programs/service/src"),
        &mut files,
    );
    files_under(
        &root.join("crates/features/repositories/service/src"),
        &mut files,
    );
    files_under(
        &root.join("crates/features/secrets/service/src"),
        &mut files,
    );
    files_under(&root.join("crates/providers/agent/agy/src"), &mut files);
    files_under(&root.join("crates/providers/agent/claude/src"), &mut files);
    files_under(&root.join("crates/providers/agent/run/src"), &mut files);
    files_under(
        &root.join("crates/providers/isolation/docker-sandboxes/src"),
        &mut files,
    );
    files_under(
        &root.join("crates/providers/isolation/strands-box/src"),
        &mut files,
    );
    assert!(!files.is_empty(), "no source file was found");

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
