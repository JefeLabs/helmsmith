//! The daemon's host code names no provider: a provider's work lives in its plugin.
//! The desktop side's files are checked by `crates/app/tests/no_provider_names.rs`.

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

#[test]
fn the_host_code_names_no_provider() {
    helmsmith_test_support::no_provider_named_in(FILES);
}
