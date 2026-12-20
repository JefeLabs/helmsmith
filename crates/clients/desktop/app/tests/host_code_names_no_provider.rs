//! The desktop side's host code names no provider: a provider's work lives in its plugin.
//! The daemon side's files are checked by `crates/server/tests/no_provider_names.rs`, and
//! the whole-app tests' by `crates/clients/desktop/app/tests/no_provider_names.rs`.

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/client/src/api/hosts.rs",
    "crates/clients/desktop/model/src/words.rs",
    "crates/features/repositories/model/src/hosts_vm.rs",
    "crates/features/repositories/desktop/src/link/hosts.rs",
    "crates/features/repositories/model/src/pull_request_vm.rs",
    "crates/features/repositories/desktop/src/views/hosts_watch.rs",
    "crates/features/repositories/desktop/src/views/pull_request_form.rs",
    "crates/features/repositories/desktop/src/views/record_clone.rs",
];

/// How many lines the named files must hold together, at least: they held
/// 1,760 when it was set.
const LINE_FLOOR: usize = 900;

/// The lines of `files` (from the repository's folder), together. A file
/// that is not there fails, and so does a total that is not more than
/// `floor`: the guard never passes on less than it was written for.
fn lines_read(files: &[&str], floor: usize) -> usize {
    let root = helmsmith_test_support::repo_root();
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
    lines_read(FILES, LINE_FLOOR);
    helmsmith_test_support::no_provider_named_in(FILES);
}
