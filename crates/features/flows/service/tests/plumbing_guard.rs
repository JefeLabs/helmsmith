//! Every git command the flows' service runs is built in one module, which
//! keeps hooks, filters and attributes off and git inside META's folder,
//! and nothing is pushed but by the delivery of a pull request.

use std::path::{Path, PathBuf};

/// Every `.rs` file under `dir`, found by listing, sorted, with its text.
fn rust_files_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
        for entry in entries {
            let path = entry.unwrap_or_else(|e| panic!("{e}")).path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
                found.push((path, text));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn every_git_command_is_built_in_the_plumbing_module() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = rust_files_under(&src);
    assert!(files.len() >= 7, "found only {files:?}");
    // Outside plumbing.rs, only these of the kernel's git functions: each runs isolated with hooks off.
    const KERNEL_GIT: [&str; 12] = [
        "branch_tip",
        "changes_since",
        "commit_identity",
        "copy_settled",
        "exit_status_text",
        "has_gitlinks",
        "is_commit_id",
        "is_merged_into",
        "publication",
        "push_commit",
        "stderr_of",
        "unpublished_not_own",
    ];
    for (path, text) in &files {
        let plumbing = path.ends_with("plumbing.rs");
        for needle in [
            "Command::new",
            "process::Command",
            "git_command(",
            "isolated_command_with",
            "git::run(",
        ] {
            assert!(
                plumbing || !text.contains(needle),
                "{} names {needle}",
                path.display()
            );
        }
        if !plumbing {
            // Every `git::<lowercase name>(`; a type path such as `git::Changes::Paths(` is not a call.
            for (at, _) in text.match_indices("git::") {
                let name: String = text[at + 5..]
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '_' || c.is_ascii_digit())
                    .collect();
                let called = text[at + 5 + name.len()..].starts_with('(');
                assert!(
                    name.is_empty() || !called || KERNEL_GIT.contains(&name.as_str()),
                    "{} calls git::{name}",
                    path.display()
                );
            }
        }
    }
    // A push is made in one place: the delivery both pull requests share.
    for (path, text) in &files {
        let deliver = path.ends_with("src/deliver.rs");
        assert_eq!(
            text.contains("push_commit"),
            deliver,
            "{} and push_commit",
            path.display()
        );
    }
    let plumbing = files
        .iter()
        .find(|(p, _)| p.ends_with("plumbing.rs"))
        .unwrap();
    for needle in [
        "core.attributesFile=/dev/null",
        "GIT_ATTR_NOSYSTEM",
        "GIT_TERMINAL_PROMPT",
        "GIT_CEILING_DIRECTORIES",
        "HooksOff::read_strictly",
        "--refmap=",
        "+refs/heads/*:refs/remotes/origin/*",
        "core.splitIndex=false",
        "--no-deref",
    ] {
        assert!(plumbing.1.contains(needle), "{needle}");
    }
}
