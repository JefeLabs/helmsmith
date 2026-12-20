//! The daemon's host code names no provider: a provider's work lives in its plugin.
//! The desktop side's files are checked by `crates/clients/desktop/app/tests/host_code_names_no_provider.rs`.

use std::path::Path;

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/contracts/plugin-protocol/src/hosts.rs",
    "crates/protocol/src/hosts.rs",
    "crates/features/repositories/service/src/lib.rs",
    "crates/features/plugins/service/src/hosts.rs",
    "crates/features/repositories/service/src/routes/hosts.rs",
    "crates/daemons/runtime/tests/common/hosts.rs",
    "crates/daemons/runtime/tests/host_plugins.rs",
    "crates/daemons/runtime/tests/repo_hosts.rs",
    "crates/daemons/runtime/tests/agent_pull_request.rs",
    "crates/contracts/plugin-protocol/tests/hosts.rs",
    "crates/kernel/src/git/credential.rs",
    "crates/features/repositories/service/tests/git_credential.rs",
    "crates/features/repositories/service/src/git_clone.rs",
    "crates/features/repositories/service/src/git_clone_tests.rs",
    "crates/features/repositories/service/src/clone.rs",
    "crates/features/repositories/service/src/compare.rs",
    "crates/daemons/runtime/tests/clone_hosts.rs",
    "crates/daemons/runtime/tests/clone.rs",
    "crates/daemons/runtime/tests/common/clone.rs",
    "crates/daemons/runtime/tests/clone_folders.rs",
    "crates/daemons/runtime/tests/held_hosts.rs",
];

/// How many lines the named files must hold together, at least: they held
/// 11,484 when it was set.
const LINE_FLOOR: usize = 5_000;

/// The lines of `files`, read from `root`, together. A file that is not there
/// fails, and so does a total that is not more than `floor`: the guard never
/// passes on less than it was written for.
fn lines_read(root: &Path, files: &[&str], floor: usize) -> usize {
    let mut lines = 0;
    for file in files {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("{file} is not there to be read: {e}"));
        lines += text.lines().count();
    }
    assert!(
        lines > floor,
        "the named files hold {lines} lines, not more than {floor}"
    );
    lines
}

#[test]
fn the_host_code_names_no_provider() {
    lines_read(helmsmith_test_support::repo_root(), FILES, LINE_FLOOR);
    helmsmith_test_support::no_provider_named_in(FILES);
}

#[test]
#[should_panic(expected = "gone.rs is not there to be read")]
fn a_named_file_that_is_not_there_fails_the_guard() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("here.rs"), "fn here() {}\n").unwrap();
    lines_read(tmp.path(), &["here.rs", "gone.rs"], 0);
}

#[test]
#[should_panic(expected = "the named files hold 1 lines, not more than 5000")]
fn fewer_lines_than_the_floor_fail_the_guard() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("here.rs"), "fn here() {}\n").unwrap();
    lines_read(tmp.path(), &["here.rs"], LINE_FLOOR);
}
