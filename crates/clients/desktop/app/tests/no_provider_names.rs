//! The whole-app tests of the desktop side's host code name no provider: a
//! provider's work lives in its plugin. The app's own files are checked by
//! `host_code_names_no_provider.rs`, beside it.

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/clients/desktop/app/tests/common/hosts.rs",
    "crates/clients/desktop/app/tests/common/steps.rs",
    "crates/clients/desktop/app/tests/hosts_log.rs",
    "crates/clients/desktop/app/tests/hosts_vm.rs",
    "crates/clients/desktop/app/tests/hosts_watch.rs",
    "crates/clients/desktop/app/tests/pull_request_form.rs",
    "crates/clients/desktop/app/tests/pull_request_vm.rs",
    "crates/clients/desktop/app/tests/record_clone.rs",
    "crates/clients/desktop/app/tests/settings_clone.rs",
];

#[test]
fn the_host_code_names_no_provider() {
    helmsmith_test_support::no_provider_named_in(FILES);
}
