//! The desktop side's host code names no provider: a provider's work lives in its plugin.
//! The daemon side's files are checked by `crates/server/tests/no_provider_names.rs`.

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/client/src/api/hosts.rs",
    "crates/app/src/desktop_model/words.rs",
    "crates/app/src/hosts_vm.rs",
    "crates/app/src/link/hosts.rs",
    "crates/app/src/pull_request_vm.rs",
    "crates/app/src/views/hosts_watch.rs",
    "crates/app/src/views/pull_request_form.rs",
    "crates/app/src/views/record_pane/clone.rs",
    "crates/app/tests/common/hosts.rs",
    "crates/app/tests/common/steps.rs",
    "crates/app/tests/hosts_log.rs",
    "crates/app/tests/hosts_vm.rs",
    "crates/app/tests/hosts_watch.rs",
    "crates/app/tests/pull_request_form.rs",
    "crates/app/tests/pull_request_vm.rs",
    "crates/app/tests/record_clone.rs",
    "crates/app/tests/settings_clone.rs",
];

#[test]
fn the_host_code_names_no_provider() {
    helmsmith_test_support::no_provider_named_in(FILES);
}
