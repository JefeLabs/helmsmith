//! The daemon's host code names no provider: a provider's work lives in its plugin.
//! The desktop side's files are checked by `crates/clients/desktop/app/tests/host_code_names_no_provider.rs`.

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/contracts/plugin-protocol/src/hosts.rs",
    "crates/protocol/src/hosts.rs",
    "crates/server/src/hosts.rs",
    "crates/server/src/plugins/hosts.rs",
    "crates/server/src/api/hosts.rs",
    "crates/server/tests/common/hosts.rs",
    "crates/server/tests/host_plugins.rs",
    "crates/server/tests/repo_hosts.rs",
    "crates/server/tests/agent_pull_request.rs",
    "crates/contracts/plugin-protocol/tests/hosts.rs",
    "crates/kernel/src/git/credential.rs",
    "crates/server/tests/git_credential.rs",
    "crates/server/src/hosts/git_clone.rs",
    "crates/server/src/hosts/git_clone_tests.rs",
    "crates/server/src/hosts/clone.rs",
    "crates/server/src/hosts/compare.rs",
    "crates/server/tests/clone_hosts.rs",
    "crates/server/tests/clone.rs",
    "crates/server/tests/common/clone.rs",
    "crates/server/tests/clone_folders.rs",
    "crates/server/tests/held_hosts.rs",
];

#[test]
fn the_host_code_names_no_provider() {
    helmsmith_test_support::no_provider_named_in(FILES);
}
